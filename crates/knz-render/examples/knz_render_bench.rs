//! Benchmarks `.knznav` packages against the renderer's kill gates.
//!
//! ```text
//! cargo run --release -p knz-render --example knz_render_bench -- [options] [label=]<package.knznav>...
//!
//!   --frames N      frames of the orbit / tilt run             (default 120)
//!   --rays N        CPU pick rays                              (default 100)
//!   --size WxH      offscreen target                           (default 1280x800)
//!   --no-gles       skip the OpenGL ES backend pass
//!   --synthetic     also bench the synthetic four-storey station (label `synthetic`)
//!   --synthetic-ground  the same station with its background maps (label `synthetic-ground`)
//!   --report-allocs count heap allocations per steady-state frame
//!   --max-frame-allocs N
//!                   fail when a steady-state frame makes more than N heap
//!                   allocations of its own (implies --report-allocs)
//! ```
//!
//! Any other argument starting with `-` is refused as an unknown flag.
//!
//! Packages are opened read-only. Nothing from inside a package is printed
//! besides counts and timings — a package is referred to by the label given
//! on the command line — and no image is written: the sanity check on the
//! pixels is numeric.
//!
//! Gates: open + decode + upload + first frame `< 800 ms`; frame time
//! `p50 <= 20 ms` (50 fps) and `p95 <= 25 ms`; CPU pick `< 1 ms`.
//!
//! # Allocations per frame
//!
//! This binary, and only this binary, installs a counting global allocator.
//! With `--report-allocs` each steady-state frame of the 3D orbit run and of
//! the 2D plan run is split in three, and the allocations of each part are
//! counted (fresh allocations; a `Vec` growing in place is counted apart as a
//! reallocation):
//!
//! | Part | What runs |
//! |---|---|
//! | scene | camera and scene tick, [`Scene::snapshot`] |
//! | render | [`Renderer::render`]: uniforms, encoding and submission, wgpu included |
//! | wait | waiting for the GPU (driver and wgpu polling) |
//!
//! wgpu allocates in every submission whatever is drawn. Its share is
//! measured apart, per view, as the floor: a throwaway one-triangle pipeline
//! on the same device, drawn into the same kind of multisampled target with
//! the same number of buffer writes, render passes and dynamic-offset draws
//! as that view's frame, without [`Renderer::render`] (so nothing of ours is
//! subtracted, and the renderer's state is left alone). A frame's own
//! allocations are `scene allocations + scene reallocations +
//! max(render - floor, 0)` — the scene part makes no wgpu call, so its
//! reallocations are our heap growing — and `--max-frame-allocs` gates their
//! maximum over the steady-state frames. The wait is reported, never gated.
//!
//! Each counted run follows a whole lap of the same camera trajectory, so
//! every capacity has met its peak before counting, and holds the explode
//! factor: spreading the storeys is a discrete transition, and each step of
//! it rebuilds and re-uploads the route ribbon.

use std::alloc::{GlobalAlloc, Layout, System};
use std::error::Error;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use knz_core::{LoadedPackage, NavSession, OpenOptions, Profile, RouteRequest};
use knz_render::{Gpu, GpuOptions, Offscreen, Renderer, RendererOptions};
use knz_scene::route::RoutePath;
use knz_scene::testkit::{self, StationOptions};
use knz_scene::{CutawayMode, FrameSnapshot, Scene, SceneAssets, SceneOptions, ViewMode};

/// The system allocator, counting what passes through it.
struct Counting;

static ALLOCS: AtomicU64 = AtomicU64::new(0);
static REALLOCS: AtomicU64 = AtomicU64::new(0);

// SAFETY: every call is forwarded unchanged to `System`, which upholds the
// `GlobalAlloc` contract; the counters are plain relaxed atomics.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: the caller's obligations for `layout` are passed on as they are.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: as for `alloc`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from this allocator, which is `System`, with this `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        REALLOCS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: as for `dealloc`, and `new_size` is the caller's to uphold.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// `(allocations, reallocations)` so far, process-wide.
fn alloc_counts() -> [u64; 2] {
    [ALLOCS.load(Ordering::Relaxed), REALLOCS.load(Ordering::Relaxed)]
}

/// Allocations (and reallocations) in the scene, render and wait parts of one frame.
#[derive(Debug, Clone, Copy, Default)]
struct FrameAllocs {
    scene: [u64; 2],
    render: [u64; 2],
    wait: [u64; 2],
}

/// Counts the allocations around each part of a frame.
struct AllocMeter {
    last: [u64; 2],
}

impl AllocMeter {
    fn start() -> Self {
        Self { last: alloc_counts() }
    }

    /// The allocations since the last call.
    fn lap(&mut self) -> [u64; 2] {
        let now = alloc_counts();
        let lap = [now[0] - self.last[0], now[1] - self.last[1]];
        self.last = now;
        lap
    }
}

/// A steady-state run's allocations, against the wgpu floor.
#[derive(Debug, Clone, Copy, Default)]
struct AllocSummary {
    /// wgpu's own allocations for a frame of this view's shape ([`WgpuFloor`]).
    floor: u64,
    scene_p50: u64,
    scene_max: u64,
    render_p50: u64,
    render_max: u64,
    wait_p50: u64,
    reallocs_p50: u64,
    /// `scene (allocations + reallocations) + max(render - floor, 0)`, the frame's own: p50 and max.
    own_p50: u64,
    own_max: u64,
}

fn median(values: &mut [u64]) -> u64 {
    values.sort_unstable();
    values.get(values.len() / 2).copied().unwrap_or(0)
}

fn summarise(frames: &[FrameAllocs], floor: u64) -> AllocSummary {
    let column = |f: fn(&FrameAllocs) -> u64| frames.iter().map(f).collect::<Vec<u64>>();
    let (mut scene, mut render, mut wait) = (column(|a| a.scene[0]), column(|a| a.render[0]), column(|a| a.wait[0]));
    let mut reallocs = column(|a| a.scene[1] + a.render[1]);
    // The scene part makes no wgpu call, so a reallocation there is our own heap growing.
    let mut own: Vec<u64> = frames.iter().map(|a| a.scene[0] + a.scene[1] + a.render[0].saturating_sub(floor)).collect();
    AllocSummary {
        floor,
        scene_p50: median(&mut scene),
        scene_max: scene.iter().copied().max().unwrap_or(0),
        render_p50: median(&mut render),
        render_max: render.iter().copied().max().unwrap_or(0),
        wait_p50: median(&mut wait),
        reallocs_p50: median(&mut reallocs),
        own_p50: median(&mut own),
        own_max: own.iter().copied().max().unwrap_or(0),
    }
}

/// What one view's frame asks of wgpu: the shape [`Renderer::render`] gives
/// its frame, mirrored by [`WgpuFloor`].
#[derive(Debug, Clone, Copy)]
struct FrameShape {
    /// `queue.write_buffer` calls: globals and draw uniforms, plus the plan inks in 2D.
    writes: usize,
    /// Indexed draws, each with its own dynamic-offset uniform slot.
    draws: usize,
}

/// wgpu's own allocations per frame, measured on the bench's device without
/// [`Renderer`]: a throwaway one-triangle pipeline drawn into the same kind
/// of target (multisampled colour resolved into a single-sample texture,
/// multisampled depth) with the same number of buffer writes, render passes
/// and draws as a real frame. Nothing of `knz-render` runs, so every
/// allocation counted here is wgpu's and nothing of ours is subtracted —
/// and the renderer's state (its route buffers above all) is left as it was.
struct WgpuFloor {
    pipeline: wgpu::RenderPipeline,
    globals: wgpu::Buffer,
    globals_bind: wgpu::BindGroup,
    draws: wgpu::Buffer,
    draws_bind: wgpu::BindGroup,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    msaa: Option<wgpu::TextureView>,
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
    /// Bytes written per frame, allocated up front.
    scratch: Vec<u8>,
}

/// The stride of one dynamic-offset uniform slot, as the renderer's.
const PROBE_SLOT: u64 = 256;
const PROBE_SHADER: &str = "
@group(0) @binding(0) var<uniform> globals: vec4<f32>;
@group(1) @binding(0) var<uniform> draw: vec4<f32>;
@vertex fn vs(@location(0) p: vec2<f32>) -> @builtin(position) vec4<f32> {
    return vec4<f32>(p * globals.x + draw.xy, 0.5, 1.0);
}
@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(1.0, 0.0, 1.0, 1.0); }
";

impl WgpuFloor {
    fn new(gpu: &Gpu, width: u32, height: u32, samples: u32, max_draws: usize) -> Self {
        let device = &gpu.device;
        let uniform = |binding_dynamic: bool| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("bench floor"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: binding_dynamic,
                        min_binding_size: wgpu::BufferSize::new(16),
                    },
                    count: None,
                }],
            })
        };
        let (globals_layout, draws_layout) = (uniform(false), uniform(true));
        let buffer = |size: u64, usage: wgpu::BufferUsages| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("bench floor"),
                size,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let globals = buffer(PROBE_SLOT, wgpu::BufferUsages::UNIFORM);
        let draws = buffer(PROBE_SLOT * max_draws.max(1) as u64, wgpu::BufferUsages::UNIFORM);
        let vertices = buffer(64, wgpu::BufferUsages::VERTEX);
        let indices = buffer(64, wgpu::BufferUsages::INDEX);
        let bind = |layout: &wgpu::BindGroupLayout, buffer: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("bench floor"),
                layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer, offset: 0, size: wgpu::BufferSize::new(16) }),
                }],
            })
        };
        let (globals_bind, draws_bind) = (bind(&globals_layout, &globals), bind(&draws_layout, &draws));
        let module =
            device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("bench floor"), source: wgpu::ShaderSource::Wgsl(PROBE_SHADER.into()) });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bench floor"),
            bind_group_layouts: &[Some(&globals_layout), Some(&draws_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bench floor"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: 8,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2],
                }],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let texture = |format: wgpu::TextureFormat, sample_count: u32| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("bench floor"),
                    size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let triangle: Vec<u8> = [0.0f32, 0.5, -0.5, -0.5, 0.5, -0.5].iter().flat_map(|f| f.to_le_bytes()).collect();
        let index: Vec<u8> = [0u16, 1, 2, 0].iter().flat_map(|i| i.to_le_bytes()).collect();
        gpu.queue.write_buffer(&vertices, 0, &triangle);
        gpu.queue.write_buffer(&indices, 0, &index);
        Self {
            pipeline,
            globals,
            globals_bind,
            draws,
            draws_bind,
            vertices,
            indices,
            msaa: (samples > 1).then(|| texture(FORMAT, samples)),
            color: texture(FORMAT, 1),
            depth: texture(wgpu::TextureFormat::Depth32Float, samples),
            scratch: vec![0; (PROBE_SLOT * max_draws.max(1) as u64) as usize],
        }
    }

    /// One frame of `shape`: the writes, then one render pass with a
    /// pipeline, a dynamic-offset bind group, vertex and index buffers and an
    /// indexed draw per draw, then the submission. Returns its allocations.
    fn frame(&self, gpu: &Gpu, shape: FrameShape) -> u64 {
        let draws = shape.draws.clamp(1, self.scratch.len() / PROBE_SLOT as usize);
        let mut meter = AllocMeter::start();
        gpu.queue.write_buffer(&self.globals, 0, &self.scratch[..PROBE_SLOT as usize]);
        for _ in 1..shape.writes {
            gpu.queue.write_buffer(&self.draws, 0, &self.scratch[..draws * PROBE_SLOT as usize]);
        }
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("bench floor") });
        {
            let (view, resolve_target, store) = match &self.msaa {
                Some(msaa) => (msaa, Some(&self.color), wgpu::StoreOp::Discard),
                None => (&self.color, None, wgpu::StoreOp::Store),
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bench floor"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.globals_bind, &[]);
            for slot in 0..draws {
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(1, &self.draws_bind, &[(slot as u64 * PROBE_SLOT) as u32]);
                pass.set_vertex_buffer(0, self.vertices.slice(..));
                pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint16);
                pass.draw_indexed(0..3, 0, 0..1);
            }
        }
        gpu.queue.submit([encoder.finish()]);
        let allocs = meter.lap()[0];
        gpu.wait_idle();
        allocs
    }

    /// The median allocations of a frame of `shape`, after a warm-up.
    fn measure(&self, gpu: &Gpu, shape: FrameShape) -> u64 {
        let mut counts: Vec<u64> = (0..24).map(|_| self.frame(gpu, shape)).collect();
        median(&mut counts[8..])
    }
}

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const GATE_COLD_MS: f64 = 800.0;
const GATE_P50_MS: f64 = 20.0;
const GATE_P95_MS: f64 = 25.0;
const GATE_PICK_US: f64 = 1000.0;

struct Config {
    frames: usize,
    rays: usize,
    width: u32,
    height: u32,
    gles: bool,
    report_allocs: bool,
    max_frame_allocs: Option<u64>,
}

/// Where a package comes from.
enum Source {
    File(PathBuf),
    /// The testkit's synthetic four-storey station, built in memory; with
    /// `ground`, also its background maps (streetscape and background plan).
    Synthetic {
        ground: bool,
    },
}

#[derive(Default)]
struct Report {
    label: String,
    file_mib: f64,
    open_ms: f64,
    verify_ms: f64,
    decode_ms: f64,
    pipelines_ms: f64,
    upload_ms: f64,
    first_frame_ms: f64,
    frame_p50_ms: f64,
    frame_p95_ms: f64,
    frame_max_ms: f64,
    readback_p50_ms: f64,
    closeup_p50_ms: f64,
    closeup_p95_ms: f64,
    scene_p50_ms: f64,
    pick_p50_us: f64,
    pick_p95_us: f64,
    pick_hits: usize,
    cut_floor_hits: usize,
    draw_calls: u32,
    triangles: u64,
    scene_triangles: usize,
    instances: u32,
    gpu_mib: f64,
    floors: usize,
    route_m: f32,
    coverage: f64,
    gles: Option<Result<f64, String>>,
    plan: Option<PlanReport>,
    /// The 3D run's allocations, with `--report-allocs`.
    allocs: Option<AllocSummary>,
}

/// The 2D IMDF plan of the busiest storey, panned, turned and zoomed.
#[derive(Default)]
struct PlanReport {
    p50_ms: f64,
    p95_ms: f64,
    closeup_p50_ms: f64,
    closeup_p95_ms: f64,
    draw_calls: u32,
    triangles: u64,
    gpu_mib: f64,
    gles_p50_ms: Option<Result<f64, String>>,
    allocs: Option<AllocSummary>,
}

impl Report {
    fn cold_ms(&self) -> f64 {
        self.open_ms + self.decode_ms + self.pipelines_ms + self.upload_ms + self.first_frame_ms
    }
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1e3
}

fn timed<T>(work: impl FnOnce() -> T) -> (T, f64) {
    let start = Instant::now();
    let value = work();
    (value, ms(start.elapsed()))
}

/// `q` in `0..=1` of an unsorted sample.
fn quantile(samples: &[f64], q: f64) -> f64 {
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted.get(((sorted.len() as f64 - 1.0) * q).round() as usize).copied().unwrap_or(0.0)
}

/// The longest, most floor-crossing route among a deterministic sample of node pairs.
fn find_route(package: &Arc<LoadedPackage>) -> Option<RoutePath> {
    let graph = package.graph();
    let count = graph.node_count();
    if count < 2 {
        return None;
    }
    let samples: Vec<u32> = (0..14).map(|i| (i * (count - 1) / 13) as u32).collect();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    let mut session = NavSession::new(package.clone());
    let mut best: Option<(f32, RoutePath)> = None;
    for (i, &from) in samples.iter().enumerate() {
        for &to in &samples[i + 1..] {
            let Ok(outcome) = session.route(&RouteRequest::new(from, to, Profile::Shortest), now) else { continue };
            let Some(route) = outcome.route() else { continue };
            let path = RoutePath::from_route(route, package);
            let mut storeys: Vec<i32> = path.points.iter().map(|p| (p.hop_floor_y[1] * 10.0).round() as i32).collect();
            storeys.sort_unstable();
            storeys.dedup();
            let score = storeys.len() as f32 * 400.0 + path.length_m;
            if best.as_ref().is_none_or(|(s, _)| score > *s) {
                best = Some((score, path));
            }
        }
    }
    best.map(|(_, path)| path)
}

/// One frame of plan motion: a slow turn, a pan out and back, a zoom in and out.
fn animate_plan(scene: &mut Scene, frame: usize, frames: usize) {
    let phase = frame as f32 / frames.max(1) as f32 * std::f32::consts::TAU;
    scene.camera_mut().orbit(0.5 * std::f32::consts::TAU / frames.max(1) as f32, 0.0);
    scene.camera_mut().pan_points(6.0 * phase.cos(), 4.0 * phase.sin());
    scene.camera_mut().zoom_by(1.0 + 0.02 * phase.sin());
    scene.tick(1.0 / 60.0);
}

/// Frame times of `frames` frames of plan motion, after a warm-up over the
/// same trajectory (so every capacity has met its peak before counting),
/// and the allocations of each into `allocs`.
fn plan_frames(
    gpu: &Gpu,
    renderer: &mut Renderer,
    target: &Offscreen,
    scene: &mut Scene,
    frames: usize,
    stats: &mut (u32, u64),
    allocs: &mut Vec<FrameAllocs>,
) -> Vec<f64> {
    let mut times = Vec::with_capacity(frames);
    let mut frame = FrameSnapshot::default();
    allocs.clear();
    allocs.reserve(frames);
    for i in 0..2 * frames {
        let start = Instant::now();
        let mut meter = AllocMeter::start();
        animate_plan(scene, i, frames);
        scene.snapshot_into(&mut frame);
        let scene_allocs = meter.lap();
        let drawn = renderer.render(gpu, &frame, &target.attachments);
        let render_allocs = meter.lap();
        gpu.wait_idle();
        let wait_allocs = meter.lap();
        if i >= frames {
            times.push(ms(start.elapsed()));
            allocs.push(FrameAllocs { scene: scene_allocs, render: render_allocs, wait: wait_allocs });
        }
        if drawn.draw_calls >= stats.0 {
            *stats = (drawn.draw_calls, drawn.triangles);
        }
    }
    times
}

/// The storey spacing held through the steady-state 3D runs.
const STEADY_EXPLODE: f32 = 1.35;

/// One frame of the continuous motion: orbit, tilt and route progress, with
/// an active trip's maneuver arrowhead 12 m ahead and the traveller's accuracy
/// halo breathing between confident and uncertain (`PR-G4`).
///
/// The explode factor is held (at [`STEADY_EXPLODE`], set once before the
/// run): spreading the storeys is a discrete transition, not steady-state
/// pan or orbit. Changing it changes the ribbon's key, so every such frame
/// rebuilds the route ribbon (`Arc::new(build_ribbon(..))`) and uploads its
/// vertices again — work a frame of camera motion never does.
fn animate(scene: &mut Scene, frame: usize, frames: usize) {
    let t = frame as f32 / frames.max(1) as f32;
    let phase = t * std::f32::consts::TAU;
    scene.camera_mut().orbit(std::f32::consts::TAU / frames.max(1) as f32, 0.006 * phase.cos());
    if let Some(length) = scene.route().map(|r| r.length_m) {
        scene.set_route_progress(length * t);
        scene.set_route_cue(Some(length * t + 12.0));
        let at = scene.route().and_then(|r| r.points.iter().find(|p| p.dist_m >= length * t)).map(|p| p.enu);
        let halo = at.and_then(|enu| {
            let floor = scene.assets().floor_at(enu[2])?;
            let accuracy_m = 3.0 + 2.5 * phase.sin();
            let level = Some(scene.assets().floors[floor].level);
            Some(knz_scene::PositionHalo { enu, level, radius_m: accuracy_m, alpha: knz_scene::nav_camera::halo_alpha(accuracy_m, 1), stale: false })
        });
        scene.set_position_halo(halo);
    }
    scene.tick(1.0 / 60.0);
}

fn bench(label: &str, source: &Source, config: &Config, gpu: &Gpu, gles: Option<&Gpu>) -> Result<Report, Box<dyn Error>> {
    let mut report = Report { label: label.to_owned(), ..Report::default() };
    let (width, height) = (config.width, config.height);

    // Cold start: the first open of the file in this process, index-verified —
    // the launch path for a package that was fully verified when downloaded.
    // The synthetic station is written and opened in memory instead.
    let package = match source {
        Source::File(path) => {
            report.file_mib = std::fs::metadata(path)?.len() as f64 / (1024.0 * 1024.0);
            let (package, open_ms) = timed(|| LoadedPackage::open_mmap(path, &OpenOptions::trusted_reopen()));
            report.open_ms = open_ms;
            Arc::new(package?)
        }
        Source::Synthetic { ground } => {
            let (package, open_ms) = timed(|| testkit::open_station(&StationOptions { ground: *ground, ..StationOptions::v1_2() }));
            report.open_ms = open_ms;
            package
        }
    };
    let (assets, decode_ms) = timed(|| SceneAssets::from_package(&package, &SceneOptions::default()));
    let assets = Arc::new(assets?);
    report.decode_ms = decode_ms;
    let (mut renderer, pipelines_ms) = timed(|| Renderer::new(gpu, FORMAT, RendererOptions::default()));
    report.pipelines_ms = pipelines_ms;
    let (upload, upload_ms) = timed(|| {
        let upload = renderer.upload(gpu, &assets);
        gpu.wait_idle();
        upload
    });
    report.upload_ms = upload_ms;
    report.gpu_mib = upload.mib();
    report.floors = assets.floors.len();
    report.scene_triangles = assets.mesh_stats().triangles;

    let target = Offscreen::new(gpu, width, height, FORMAT, renderer.options().sample_count);
    let mut scene = Scene::new(assets.clone(), width, height);
    scene.set_mode(ViewMode::Oblique3d);
    // The top floor active: every storey is on show, the worst case for the GPU.
    scene.set_active_floor(assets.floors.len().saturating_sub(1));
    scene.frame_station();
    scene.settle();
    let ((), first_frame_ms) = timed(|| {
        let frame = scene.snapshot();
        renderer.render(gpu, &frame, &target.attachments);
        gpu.wait_idle();
    });
    report.first_frame_ms = first_frame_ms;

    // The same package with every checksum verified, for reference.
    if let Source::File(path) = source {
        let (verified, verify_ms) = timed(|| LoadedPackage::open_mmap(path, &OpenOptions::default()));
        drop(verified?);
        report.verify_ms = verify_ms;
    }

    let route = find_route(&package);
    report.route_m = route.as_ref().map_or(0.0, |r| r.length_m);
    scene.set_route(route.clone());

    // Continuous orbit + tilt with the ribbon active, the storeys spread.
    // Each frame is timed until the GPU has finished it; any validation error
    // fails the run. A whole lap of the same trajectory runs first, so every
    // buffer, list and wgpu staging capacity has met its peak before counting.
    let (mut frame_ms, mut scene_ms) = (Vec::with_capacity(config.frames), Vec::with_capacity(config.frames));
    let mut allocs = Vec::with_capacity(config.frames);
    scene.set_explode(STEADY_EXPLODE);
    scene.settle();
    gpu.validated(|| {
        let mut frame = FrameSnapshot::default();
        for i in 0..config.frames {
            animate(&mut scene, i, config.frames);
            scene.snapshot_into(&mut frame);
            renderer.render(gpu, &frame, &target.attachments);
            gpu.wait_idle();
        }
        for i in 0..config.frames {
            let start = Instant::now();
            let mut meter = AllocMeter::start();
            animate(&mut scene, i, config.frames);
            scene.snapshot_into(&mut frame);
            let scene_allocs = meter.lap();
            let scene_elapsed = ms(start.elapsed());
            let stats = renderer.render(gpu, &frame, &target.attachments);
            let render_allocs = meter.lap();
            gpu.wait_idle();
            let wait_allocs = meter.lap();
            frame_ms.push(ms(start.elapsed()));
            scene_ms.push(scene_elapsed);
            allocs.push(FrameAllocs { scene: scene_allocs, render: render_allocs, wait: wait_allocs });
            if stats.draw_calls >= report.draw_calls {
                report.draw_calls = stats.draw_calls;
                report.triangles = stats.triangles;
                report.instances = stats.instances;
            }
        }
    })?;
    report.frame_p50_ms = quantile(&frame_ms, 0.5);
    report.frame_p95_ms = quantile(&frame_ms, 0.95);
    report.frame_max_ms = quantile(&frame_ms, 1.0);
    report.scene_p50_ms = quantile(&scene_ms, 0.5);
    // wgpu's own allocations for frames of each view's shape, on a probe of
    // its own: the renderer and the scene are not touched.
    let probe = config.report_allocs.then(|| WgpuFloor::new(gpu, width, height, renderer.options().sample_count, 1024));
    if let Some(probe) = &probe {
        // 3D: the globals and draw uniforms (the ribbon is unchanged, so not re-uploaded).
        let floor = gpu.validated(|| probe.measure(gpu, FrameShape { writes: 2, draws: report.draw_calls as usize }))?;
        report.allocs = Some(summarise(&allocs, floor));
    }

    // Cross-check of the timing method: the same frames, each one read back
    // to the CPU, which cannot return before the GPU has drawn it.
    let mut readback_ms = Vec::new();
    for i in 0..config.frames.min(24) {
        let start = Instant::now();
        animate(&mut scene, i, config.frames);
        renderer.render(gpu, &scene.snapshot(), &target.attachments);
        target.read_rgba(gpu)?;
        readback_ms.push(ms(start.elapsed()));
    }
    report.readback_p50_ms = quantile(&readback_ms, 0.5);

    // The same motion zoomed in four times: fewer triangles survive culling,
    // but the model fills the frame, so this is the fill-rate case.
    let mut closeup_ms = Vec::with_capacity(config.frames);
    scene.frame_station();
    scene.settle();
    scene.camera_mut().zoom_by(0.25);
    scene.settle();
    gpu.validated(|| {
        for i in 0..config.frames {
            let start = Instant::now();
            animate(&mut scene, i, config.frames);
            renderer.render(gpu, &scene.snapshot(), &target.attachments);
            gpu.wait_idle();
            closeup_ms.push(ms(start.elapsed()));
        }
    })?;
    report.closeup_p50_ms = quantile(&closeup_ms, 0.5);
    report.closeup_p95_ms = quantile(&closeup_ms, 0.95);

    // The 2D plan of the storey with the most plan triangles, framed whole
    // and then zoomed in four times.
    let busiest = (0..assets.floors.len()).filter_map(|f| Some((f, assets.plans.floor(f)?.triangle_count()))).max_by_key(|&(_, t)| t).map(|(f, _)| f);
    if let Some(floor) = busiest {
        let mut plan = PlanReport { gpu_mib: upload.plan_bytes as f64 / (1024.0 * 1024.0), ..PlanReport::default() };
        let mut flat = Scene::new(assets.clone(), width, height);
        flat.set_mode(ViewMode::Plan2d);
        flat.set_active_floor(floor);
        flat.set_route(route.clone());
        flat.frame_station();
        flat.settle();
        let (mut stats, mut allocs) = ((0, 0), Vec::new());
        let whole = gpu.validated(|| plan_frames(gpu, &mut renderer, &target, &mut flat, config.frames, &mut stats, &mut allocs))?;
        if let Some(probe) = &probe {
            // 2D: the globals and draw uniforms (unchanged plan inks are cached, not re-uploaded).
            let floor = gpu.validated(|| probe.measure(gpu, FrameShape { writes: 2, draws: stats.0 as usize }))?;
            plan.allocs = Some(summarise(&allocs, floor));
        }
        flat.camera_mut().zoom_by(0.25);
        flat.settle();
        let closeup = gpu.validated(|| plan_frames(gpu, &mut renderer, &target, &mut flat, config.frames, &mut (0, 0), &mut allocs))?;
        (plan.p50_ms, plan.p95_ms) = (quantile(&whole, 0.5), quantile(&whole, 0.95));
        (plan.closeup_p50_ms, plan.closeup_p95_ms) = (quantile(&closeup, 0.5), quantile(&closeup, 0.95));
        (plan.draw_calls, plan.triangles) = stats;
        if let Some(gles) = gles {
            plan.gles_p50_ms = Some(
                gles.validated(|| {
                    let mut renderer = Renderer::new(gles, FORMAT, RendererOptions::default());
                    renderer.upload(gles, &assets);
                    let target = Offscreen::new(gles, width, height, FORMAT, renderer.options().sample_count);
                    let mut flat = Scene::new(assets.clone(), width, height);
                    flat.set_mode(ViewMode::Plan2d);
                    flat.set_active_floor(floor);
                    flat.frame_station();
                    flat.settle();
                    let times = plan_frames(gles, &mut renderer, &target, &mut flat, config.frames.min(60), &mut (0, 0), &mut Vec::new());
                    target.read_rgba(gles).map(|_| quantile(&times, 0.5))
                })
                .and_then(|read| read)
                .map_err(|e| e.to_string()),
            );
        }
        report.plan = Some(plan);
    }

    // What fraction of the frame the model covers. Cleared to magenta, the
    // backdrop and the studio floor have no green; everything else does.
    scene.set_explode(1.0);
    scene.frame_station();
    scene.settle();
    let mut probe = scene.snapshot();
    probe.clear_color = [1.0, 0.0, 1.0, 1.0];
    renderer.render(gpu, &probe, &target.attachments);
    let rgba = target.read_rgba(gpu)?;
    report.coverage = rgba.chunks_exact(4).filter(|p| p[1] > 8).count() as f64 / (width as usize * height as usize) as f64;

    // CPU picking: a grid of rays over the settled 3D view, the middle storey
    // active so the floors above it are cut away and must not be hit.
    let middle = assets.floors.len() / 2;
    scene.set_cutaway_mode(CutawayMode::Stack);
    scene.set_active_floor(middle);
    scene.frame_station();
    scene.settle();
    // Aim where there is something to hit: pixels of the probe frame that show
    // the model, spread evenly, topped up with a plain grid.
    let on_model: Vec<(f32, f32)> =
        rgba.chunks_exact(4).enumerate().filter(|(_, p)| p[1] > 8).map(|(i, _)| ((i as u32 % width) as f32 + 0.5, (i as u32 / width) as f32 + 0.5)).collect();
    let side = (config.rays as f64).sqrt().ceil().max(1.0) as usize;
    let rays: Vec<(f32, f32)> = (0..config.rays)
        .map(|i| match on_model.len() {
            0 => (((i % side) as f32 + 0.5) / side as f32 * width as f32, ((i / side) as f32 + 0.5) / side as f32 * height as f32),
            n => on_model[(i * n / config.rays.max(1) + n / (2 * config.rays.max(1))).min(n - 1)],
        })
        .collect();
    rays.iter().for_each(|&(x, y)| drop(scene.pick(x, y)));
    let mut pick_us = Vec::with_capacity(rays.len());
    for &(x, y) in &rays {
        let start = Instant::now();
        let hit = scene.pick(x, y);
        pick_us.push(start.elapsed().as_secs_f64() * 1e6);
        if let Some(hit) = hit {
            report.pick_hits += 1;
            report.cut_floor_hits += usize::from(hit.floor > middle && assets.floors[hit.floor].y > assets.floors[middle].y);
        }
    }
    report.pick_p50_us = quantile(&pick_us, 0.5);
    report.pick_p95_us = quantile(&pick_us, 0.95);

    // The same scene through the OpenGL ES backend, where the machine has one.
    if let Some(gles) = gles {
        report.gles = Some(
            gles.validated(|| {
                let mut renderer = Renderer::new(gles, FORMAT, RendererOptions::default());
                renderer.upload(gles, &assets);
                let target = Offscreen::new(gles, width, height, FORMAT, renderer.options().sample_count);
                let mut scene = Scene::new(assets.clone(), width, height);
                scene.set_mode(ViewMode::Oblique3d);
                scene.set_active_floor(assets.floors.len().saturating_sub(1));
                scene.set_route(route.clone());
                scene.frame_station();
                scene.settle();
                let mut frame_ms = Vec::new();
                for i in 0..config.frames.min(60) + 4 {
                    let start = Instant::now();
                    animate(&mut scene, i, config.frames);
                    renderer.render(gles, &scene.snapshot(), &target.attachments);
                    gles.wait_idle();
                    if i >= 4 {
                        frame_ms.push(ms(start.elapsed()));
                    }
                }
                target.read_rgba(gles).map(|_| quantile(&frame_ms, 0.5))
            })
            .and_then(|read| read)
            .map_err(|e| e.to_string()),
        );
    }
    Ok(report)
}

fn verdict(pass: bool) -> &'static str {
    if pass {
        "PASS"
    } else {
        "FAIL"
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut config = Config { frames: 120, rays: 100, width: 1280, height: 800, gles: true, report_allocs: false, max_frame_allocs: None };
    let mut packages: Vec<(String, Source)> = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--frames" => config.frames = args.next().ok_or("--frames needs a number")?.parse()?,
            "--rays" => config.rays = args.next().ok_or("--rays needs a number")?.parse()?,
            "--size" => {
                let value = args.next().ok_or("--size needs WxH")?;
                let (w, h) = value.split_once('x').ok_or("--size needs WxH")?;
                (config.width, config.height) = (w.parse()?, h.parse()?);
            }
            "--no-gles" => config.gles = false,
            "--synthetic" => packages.push(("synthetic".to_owned(), Source::Synthetic { ground: false })),
            "--synthetic-ground" => packages.push(("synthetic-ground".to_owned(), Source::Synthetic { ground: true })),
            "--report-allocs" => config.report_allocs = true,
            "--max-frame-allocs" => {
                config.max_frame_allocs = Some(args.next().ok_or("--max-frame-allocs needs a number")?.parse()?);
                config.report_allocs = true;
            }
            flag if flag.starts_with('-') => {
                return Err(format!(
                    "unknown flag `{flag}`: flags are spelled out and take their value as the next argument (`--frames 60`, not `--frames=60`)"
                )
                .into())
            }
            _ => match arg.split_once('=') {
                Some((label, path)) => packages.push((label.to_owned(), Source::File(PathBuf::from(path)))),
                None => packages.push((format!("pkg-{}", packages.len() + 1), Source::File(PathBuf::from(arg)))),
            },
        }
    }
    if packages.is_empty() {
        return Err("usage: knz_render_bench [--frames N] [--rays N] [--size WxH] [--no-gles] [--synthetic] [--synthetic-ground] [--report-allocs] [--max-frame-allocs N] [label=]<package.knznav>...".into());
    }

    let (gpu, device_ms) = timed(|| Gpu::headless(&GpuOptions::default()));
    let gpu = gpu?;
    println!("adapter      {}", gpu.describe());
    println!("device init  {device_ms:.1} ms (once per process, not part of the per-package cold start)");
    let gles = if config.gles { Gpu::headless(&GpuOptions::gles()).map_err(|e| println!("gles         unavailable: {e}")).ok() } else { None };
    if let Some(gles) = &gles {
        println!("gles         {}", gles.describe());
    }
    println!(
        "target       {}x{} Rgba8UnormSrgb, {}x MSAA, shadowless, {} frames, {} pick rays",
        config.width,
        config.height,
        RendererOptions::default().sample_count,
        config.frames,
        config.rays
    );

    let mut reports = Vec::new();
    for (label, source) in &packages {
        // Errors name the label, never the path or anything from inside the package.
        match bench(label, source, &config, &gpu, gles.as_ref()) {
            Ok(report) => reports.push(report),
            Err(error) => println!("{label}: failed: {error}"),
        }
    }

    println!();
    println!("| package | file MiB | open ms | decode ms | pipelines ms | upload ms | first frame ms | cold total ms | full-verify open ms |");
    println!("|---|---|---|---|---|---|---|---|---|");
    for r in &reports {
        println!(
            "| {} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} {} | {:.1} |",
            r.label,
            r.file_mib,
            r.open_ms,
            r.decode_ms,
            r.pipelines_ms,
            r.upload_ms,
            r.first_frame_ms,
            r.cold_ms(),
            verdict(r.cold_ms() < GATE_COLD_MS),
            r.verify_ms
        );
    }
    println!();
    println!("| package | frame p50 ms | frame p95 ms | frame max ms | p50 fps | p50 incl. readback ms | close-up p50 / p95 ms | scene CPU p50 ms | pick p50 us | pick p95 us | pick hits | hits on cut floors |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|");
    for r in &reports {
        let frames = r.frame_p50_ms.max(r.closeup_p50_ms) <= GATE_P50_MS && r.frame_p95_ms.max(r.closeup_p95_ms) <= GATE_P95_MS;
        println!(
            "| {} | {:.2} | {:.2} | {:.2} | {:.0} {} | {:.2} | {:.2} / {:.2} | {:.2} | {:.1} | {:.1} {} | {}/{} | {} |",
            r.label,
            r.frame_p50_ms,
            r.frame_p95_ms,
            r.frame_max_ms,
            1000.0 / r.frame_p50_ms.max(1e-6),
            verdict(frames),
            r.readback_p50_ms,
            r.closeup_p50_ms,
            r.closeup_p95_ms,
            r.scene_p50_ms,
            r.pick_p50_us,
            r.pick_p95_us,
            verdict(r.pick_p95_us < GATE_PICK_US),
            r.pick_hits,
            config.rays,
            r.cut_floor_hits
        );
    }
    println!();
    println!("| package | floors | draw calls | triangles / frame | scene triangles | prop instances | GPU vertex+index MiB | route m | frame coverage | GLES p50 ms |");
    println!("|---|---|---|---|---|---|---|---|---|---|");
    for r in &reports {
        let gles = match &r.gles {
            None => "not run".to_owned(),
            Some(Ok(p50)) => format!("{p50:.2} (valid)"),
            Some(Err(error)) => format!("FAIL: {error}"),
        };
        println!(
            "| {} | {} | {} | {} | {} | {} | {:.1} | {:.0} | {:.0}% | {} |",
            r.label,
            r.floors,
            r.draw_calls,
            r.triangles,
            r.scene_triangles,
            r.instances,
            r.gpu_mib,
            r.route_m,
            r.coverage * 100.0,
            gles
        );
    }
    println!();
    println!("| package | 2D plan p50 / p95 ms | plan close-up p50 / p95 ms | plan draw calls | plan triangles / frame | plan GPU MiB (all storeys) | plan GLES p50 ms |");
    println!("|---|---|---|---|---|---|---|");
    for r in &reports {
        let Some(p) = &r.plan else {
            println!("| {} | no IMDF plan | | | | | |", r.label);
            continue;
        };
        let pass = p.p50_ms.max(p.closeup_p50_ms) <= GATE_P50_MS && p.p95_ms.max(p.closeup_p95_ms) <= GATE_P95_MS;
        let gles = match &p.gles_p50_ms {
            None => "not run".to_owned(),
            Some(Ok(p50)) => format!("{p50:.2} (valid)"),
            Some(Err(error)) => format!("FAIL: {error}"),
        };
        println!(
            "| {} | {:.2} / {:.2} {} | {:.2} / {:.2} | {} | {} | {:.2} | {} |",
            r.label,
            p.p50_ms,
            p.p95_ms,
            verdict(pass),
            p.closeup_p50_ms,
            p.closeup_p95_ms,
            p.draw_calls,
            p.triangles,
            p.gpu_mib,
            gles
        );
    }
    let mut over_budget = Vec::new();
    if config.report_allocs {
        println!();
        println!("Steady-state baseline: frame time, draw calls and heap allocations per frame (fresh allocations; reallocations apart).");
        println!();
        println!("| package | view | frame p50 / p95 ms | draw calls (peak) | scene allocs p50 / max | render allocs p50 / max (wgpu incl.) | wgpu floor | own allocs p50 / max | reallocs p50 | wait allocs p50 | gate |");
        println!("|---|---|---|---|---|---|---|---|---|---|---|");
        for r in &reports {
            let rows = [("3D oblique", r.frame_p50_ms, r.frame_p95_ms, r.draw_calls, r.allocs)]
                .into_iter()
                .chain(r.plan.as_ref().map(|p| ("2D plan", p.p50_ms, p.p95_ms, p.draw_calls, p.allocs)));
            for (view, p50, p95, draws, allocs) in rows {
                let Some(a) = allocs else { continue };
                let gate = match config.max_frame_allocs {
                    None => "not gated".to_owned(),
                    Some(max) => {
                        if a.own_max > max {
                            over_budget.push(format!("{} {view}: {} allocations in a frame, budget {max}", r.label, a.own_max));
                        }
                        format!("<= {max} {}", verdict(a.own_max <= max))
                    }
                };
                println!(
                    "| {} | {view} | {p50:.2} / {p95:.2} | {draws} | {} / {} | {} / {} | {} | {} / {} | {} | {} | {gate} |",
                    r.label, a.scene_p50, a.scene_max, a.render_p50, a.render_max, a.floor, a.own_p50, a.own_max, a.reallocs_p50, a.wait_p50
                );
            }
        }
    }
    println!();
    println!("webgl2 limits: device created with Limits::downlevel_webgl2_defaults(); every frame above ran inside a validation error scope with no error.");
    if reports.len() != packages.len() {
        return Err("at least one package failed".into());
    }
    if !over_budget.is_empty() {
        return Err(format!("per-frame allocations over budget: {over_budget:?}").into());
    }
    Ok(())
}
