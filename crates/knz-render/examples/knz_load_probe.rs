//! Measures what opening a package costs in memory and time, the way a map
//! opens one: package, scene decode (`knz_map_new`), then device, pipelines
//! decode and upload (the first attach).
//!
//! ```text
//! cargo run --release -p knz-render --example knz_load_probe -- [--memory] [--no-gpu] [label=]<package.knznav>
//!
//!   --memory   the browser's way: the archive held outside the measured heap
//!              (as a page holds it in a JavaScript array) and read through an
//!              `ArchiveSource`, each entry copied in as it is read; decoded on
//!              one thread
//!   --no-gpu   stop after the scene decode
//!   --keep     then also time the way before the scene let go of its
//!              geometry: kept from `knz_map_new`, uploaded whole at attach
//! ```
//!
//! Heap figures come from a counting global allocator: live bytes and the
//! high-water mark, both relative to the moment before the package is
//! opened. Resident memory is read from `/proc/self/status` (Linux), before
//! and after `malloc_trim(0)` (glibc), which hands back what the allocator
//! keeps but no longer uses. Nothing from inside a package is printed besides
//! counts, sizes and timings.

use std::alloc::{GlobalAlloc, Layout, System};
use std::error::Error;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use knz_core::package::{ArchiveSource, Verify};
use knz_core::{LoadedPackage, OpenOptions};
use knz_render::{Gpu, GpuOptions, MeshUpload, Renderer, RendererOptions};
use knz_scene::{SceneAssets, SceneOptions};

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grew(bytes: usize) {
    let live = LIVE.fetch_add(bytes, Ordering::Relaxed) + bytes;
    PEAK.fetch_max(live, Ordering::Relaxed);
}

// SAFETY: every call is forwarded to the system allocator unchanged; only counters are added.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            grew(layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            grew(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let out = unsafe { System.realloc(ptr, layout, new_size) };
        if !out.is_null() {
            LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
            grew(new_size);
        }
        out
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const MIB: f64 = 1024.0 * 1024.0;

fn mib(bytes: usize) -> f64 {
    bytes as f64 / MIB
}

fn live() -> usize {
    LIVE.load(Ordering::Relaxed)
}

/// Starts a new high-water mark at the current live size.
fn reset_peak() -> usize {
    let now = live();
    PEAK.store(now, Ordering::Relaxed);
    now
}

fn peak() -> usize {
    PEAK.load(Ordering::Relaxed)
}

fn timed<T>(work: impl FnOnce() -> T) -> (T, f64) {
    let start = Instant::now();
    let value = work();
    (value, start.elapsed().as_secs_f64() * 1e3)
}

/// Resident memory in MiB, where the platform says: anonymous (heap, stacks)
/// and file-backed (the binary, a memory-mapped archive).
fn resident_mib() -> Option<(f64, f64)> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let kib = |key: &str| -> Option<f64> { status.lines().find_map(|l| l.strip_prefix(key))?.trim().trim_end_matches("kB").trim().parse().ok() };
    Some((kib("RssAnon:")? / 1024.0, kib("RssFile:")? / 1024.0))
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn trim() {
    extern "C" {
        fn malloc_trim(pad: usize) -> i32;
    }
    // SAFETY: glibc's `malloc_trim` takes a byte count and touches only the allocator's own state.
    unsafe { malloc_trim(0) };
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn trim() {}

fn rss() -> String {
    let before = resident_mib();
    trim();
    let after = resident_mib();
    match (before, after) {
        (Some((anon, file)), Some((trimmed, _))) => format!("{anon:.1} MiB anonymous ({trimmed:.1} after malloc_trim) + {file:.1} MiB file-backed"),
        _ => "n/a".to_owned(),
    }
}

/// The archive where a browser keeps it: outside the wasm heap, copied in a range at a time.
struct Outside(Arc<[u8]>);

impl ArchiveSource for Outside {
    fn size(&self) -> u64 {
        self.0.len() as u64
    }

    fn read(&self, offset: u64, len: usize) -> std::io::Result<Vec<u8>> {
        Ok(self.0[offset as usize..offset as usize + len].to_vec())
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let (mut memory, mut gpu_pass, mut keep, mut target) = (false, true, false, None);
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--memory" => memory = true,
            "--keep" => keep = true,
            "--no-gpu" => gpu_pass = false,
            _ => target = Some(arg),
        }
    }
    let target = target.ok_or("usage: knz_load_probe [--memory] [--no-gpu] [--keep] [label=]<package.knznav>")?;
    let (label, path) = match target.split_once('=') {
        Some((label, path)) => (label.to_owned(), path.to_owned()),
        None => ("package".to_owned(), target),
    };
    let path = Path::new(&path);
    let file_mib = std::fs::metadata(path)?.len() as f64 / MIB;
    println!("{label}: {file_mib:.1} MiB archive, {}", if memory { "held outside the heap, read through a source, serial" } else { "memory-mapped, parallel" });

    // Warm the page cache, then time both verification modes.
    drop(LoadedPackage::open_mmap(path, &OpenOptions { verify: Verify::None, ..OpenOptions::default() })?);
    // Read before anything is measured: in the browser these bytes are JavaScript's.
    let outside: Option<Arc<[u8]>> = if memory { Some(std::fs::read(path)?.into()) } else { None };
    let open = |verify: Verify| -> Result<(LoadedPackage, f64), Box<dyn Error>> {
        let options = OpenOptions { verify, ..OpenOptions::default() };
        let (package, ms) = if let Some(bytes) = &outside {
            timed(|| LoadedPackage::from_source(Outside(bytes.clone()), &options))
        } else {
            timed(|| LoadedPackage::open_mmap(path, &options))
        };
        Ok((package?, ms))
    };
    let (full, full_ms) = open(Verify::Full)?;
    drop(full);
    println!("  open: {full_ms:.1} ms Verify::Full");

    let base = reset_peak();
    let (package, index_ms) = open(Verify::Index)?;
    let package = Arc::new(package);
    println!("  open: {index_ms:.1} ms Verify::Index, {:.1} MiB live", mib(live() - base));

    // As `knz_map_new` decodes: the geometry is let go of as soon as what the map keeps is derived.
    let options = SceneOptions { parallel: !memory, keep_geometry: false, ..SceneOptions::default() };
    let (assets, decode_ms) = timed(|| SceneAssets::from_package(&package, &options));
    let assets = Arc::new(assets?);
    let stats = assets.mesh_stats();
    println!(
        "  scene decode: {decode_ms:.1} ms; {} floors, {} vertices, {} triangles ({:.1} MiB of geometry, not kept)",
        assets.floors.len(),
        stats.vertices,
        stats.triangles,
        mib(stats.vertex_bytes + stats.index_bytes)
    );
    println!("  after map_new: {:.1} MiB live heap, peak {:.1} MiB; resident {}", mib(live() - base), mib(peak() - base), rss());
    if !gpu_pass {
        return Ok(());
    }

    let before_gpu = live();
    let gpu = Gpu::headless(&GpuOptions::default())?;
    let device_heap = live() - before_gpu;
    // As a map builds a renderer, on every attach that needs one: the
    // pipelines on the calling thread, then the meshes decoded again and
    // uploaded a job at a time (natively on a worker thread of the map's).
    let attach = || -> Result<(Renderer, f64, knz_render::UploadStats, f64), Box<dyn Error>> {
        let (mut renderer, pipelines_ms) = timed(|| Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, RendererOptions::default()));
        let (meshes, meshes_ms) = timed(|| -> Result<MeshUpload, Box<dyn Error>> {
            let meshes = MeshUpload::stream(&gpu, &assets, |sink| {
                assets.decode_geometry(&package, !memory, |first, chunks| {
                    sink(first, &chunks);
                    std::ops::ControlFlow::Continue(())
                })
            })?;
            gpu.wait_idle();
            Ok(meshes)
        });
        let upload = renderer.install(meshes?);
        Ok((renderer, pipelines_ms, upload, meshes_ms))
    };
    let attach_base = reset_peak();
    let (renderer, pipelines_ms, upload, meshes_ms) = attach()?;
    println!(
        "  attach: {pipelines_ms:.1} ms pipelines (the calling thread), {meshes_ms:.1} ms decode + upload ({}), {:.1} MiB on the GPU, adapter {}",
        if memory { "the calling thread: a browser has one" } else { "a worker thread" },
        upload.mib(),
        gpu.describe()
    );
    println!(
        "  after attach: {:.1} MiB live heap (device excluded), attach peak +{:.1} MiB over {:.1}",
        mib(live() - base - device_heap),
        mib(peak() - attach_base),
        mib(attach_base - base - device_heap)
    );
    drop(renderer);
    let (_, pipelines_ms, _, meshes_ms) = attach()?;
    println!("  re-attach (a renderer built again): {pipelines_ms:.1} ms pipelines + {meshes_ms:.1} ms decode + upload");
    drop((assets, package));
    if keep {
        // Before the scene let go of its geometry: decoded once in `knz_map_new`, uploaded whole at the first attach, on the calling thread.
        let base = reset_peak();
        let options = SceneOptions { parallel: !memory, keep_geometry: true, ..SceneOptions::default() };
        let package = Arc::new(open(Verify::Index)?.0);
        let (kept, decode_ms) = timed(|| SceneAssets::from_package(&package, &options));
        let kept = kept?;
        println!("  kept geometry: decode {decode_ms:.1} ms, {:.1} MiB live, peak {:.1} MiB", mib(live() - base), mib(peak() - base));
        let ((), attach_ms) = timed(|| {
            let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, RendererOptions::default());
            renderer.upload(&gpu, &kept);
            gpu.wait_idle();
        });
        println!("  kept geometry: attach (pipelines + upload, the calling thread) {attach_ms:.1} ms, peak {:.1} MiB", mib(peak() - base));
    }
    Ok(())
}
