//! `knz_plan_bench` — how long and how much memory the 2D IMDF plan costs.
//!
//! ```text
//! cargo run --release -p knz-scene --example knz_plan_bench -- [LABEL=]PATH...
//! ```
//!
//! For each package: the busiest level (most plan triangles) built alone,
//! as a 2D-first open would build it (scan, projection, triangulation,
//! outlines), then every storey at once, as `SceneAssets` builds them. Times
//! are medians; the heap figure is the peak allocation above what was live
//! before the build, from a counting allocator. Packages are reported under
//! the label given (`pkg-1`, … by default): never a path, an id or a name.
//! With no package it measures the synthetic station.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use knz_core::package::{LoadedPackage, OpenOptions};
use knz_scene::assets::FloorAsset;
use knz_scene::glb::FeatureTable;
use knz_scene::labels::SlabMask;
use knz_scene::math::Aabb;
use knz_scene::plan::{build_level_plan, FloorPlan, PlanSet};

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            let live = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            PEAK.fetch_max(live, Ordering::Relaxed);
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const ROUNDS: usize = 7;

/// Median wall time of `ROUNDS` runs of `work`, in ms, its peak heap above
/// the live heap before it, in bytes, and its last result.
fn measure<T>(mut work: impl FnMut() -> T) -> (f64, usize, T) {
    let mut times = Vec::with_capacity(ROUNDS);
    let mut peak = 0;
    let mut last = None;
    for _ in 0..ROUNDS {
        drop(last.take());
        let before = LIVE.load(Ordering::Relaxed);
        PEAK.store(before, Ordering::Relaxed);
        let t = Instant::now();
        let out = work();
        times.push(t.elapsed().as_secs_f64() * 1e3);
        peak = peak.max(PEAK.load(Ordering::Relaxed) - before);
        last = Some(out);
    }
    times.sort_by(f64::total_cmp);
    (times[ROUNDS / 2], peak, last.expect("ran"))
}

/// The storeys `SceneAssets` would make: one per floor group with a mesh.
fn storeys(pkg: &LoadedPackage) -> Vec<FloorAsset> {
    let levels = pkg.levels();
    levels
        .groups()
        .iter()
        .enumerate()
        .filter(|(_, g)| !g.glb_path.is_empty())
        .map(|(i, g)| FloorAsset {
            group: i as u16,
            level: g.canonical_level,
            levels: g.members.clone(),
            short_name: String::new(),
            building_id: levels.get(g.canonical_level).building_id.clone(),
            ordinal: levels.get(g.canonical_level).ordinal,
            y: 0.0,
            meshes: 0..0,
            context: Vec::new(),
            features: FeatureTable::default(),
            bounds: Aabb::EMPTY,
            slab_bounds: Aabb::EMPTY,
            slab: SlabMask::default(),
            slab_hull: knz_scene::labels::SlabHull::EMPTY,
        })
        .collect()
}

fn mib(bytes: usize) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

fn describe(plan: &FloorPlan) -> String {
    format!(
        "{} units, {} fill vertices, {} fill triangles, {} outline segments ({} triangles), {:.2} MiB on the GPU",
        plan.units.len(),
        plan.vertices.len(),
        plan.indices.len() / 3,
        plan.segments.len(),
        plan.segments.len() * 2,
        mib(plan.gpu_bytes())
    )
}

fn bench(label: &str, pkg: &LoadedPackage) {
    let size = pkg.size();
    println!("## {label} ({:.1} MiB package, {} levels)", mib(size as usize), pkg.levels().len());
    let ids: Vec<String> = pkg.levels().all().iter().map(|l| l.level_id.clone()).collect();
    // The busiest level: the one whose plan has the most triangles.
    let mut busiest = None;
    for id in &ids {
        let plan = build_level_plan(pkg, id).expect("plan");
        if busiest.as_ref().is_none_or(|(_, t)| plan.triangle_count() > *t) {
            busiest = Some((id.clone(), plan.triangle_count()));
        }
    }
    let Some((busiest, _)) = busiest else {
        println!("no levels");
        return;
    };
    let (ms, peak, plan) = measure(|| build_level_plan(pkg, &busiest).expect("plan"));
    println!("busiest level alone: {ms:.1} ms, peak heap +{:.1} MiB; {}", mib(peak), describe(&plan));
    // What inflating the GeoJSON alone costs, one file at a time as the scan reads them.
    let files: Vec<&str> = pkg.archive().entries().iter().map(|e| e.name.as_str()).filter(|n| n.starts_with("imdf/") && n.ends_with(".geojson")).collect();
    let (inflate_ms, inflate_peak, inflated) = measure(|| files.iter().map(|f| pkg.read_text_entry(f).expect("inflates").len()).sum::<usize>());
    println!("  of which inflating the {} GeoJSON files ({:.1} MiB): {inflate_ms:.1} ms, peak heap +{:.1} MiB", files.len(), mib(inflated), mib(inflate_peak));

    let floors = storeys(pkg);
    let (ms, peak, set) = measure(|| PlanSet::from_package(pkg, &floors).expect("plans"));
    let drawn = set.floors.iter().filter(|p| !p.is_empty()).count();
    let gpu: usize = set.floors.iter().chain([&set.shell]).map(FloorPlan::gpu_bytes).sum();
    let triangles: usize = set.floors.iter().chain([&set.shell]).map(FloorPlan::triangle_count).sum();
    println!(
        "all {} storeys ({drawn} drawn): {ms:.1} ms, peak heap +{:.1} MiB; {triangles} triangles, {:.2} MiB on the GPU; shell: {}",
        floors.len(),
        mib(peak),
        mib(gpu),
        describe(&set.shell)
    );
    println!();
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        let pkg = knz_scene::testkit::open_station(&knz_scene::testkit::StationOptions::v1_2());
        bench("synthetic", &pkg);
        return;
    }
    for (k, arg) in args.iter().enumerate() {
        let (label, path) = match arg.split_once('=') {
            Some((label, path)) => (label.to_owned(), path),
            None => (format!("pkg-{}", k + 1), arg.as_str()),
        };
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{label}: cannot read: {}", e.kind()));
        let pkg = LoadedPackage::from_vec(bytes, &OpenOptions::default()).unwrap_or_else(|e| panic!("{label}: cannot open: {e}"));
        bench(&label, &pkg);
    }
}
