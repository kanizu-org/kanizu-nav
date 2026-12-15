//! Package → immutable [`SceneAssets`].
//!
//! Everything a backend uploads once per station: `IDX16` mesh chunks for the
//! floors, the per-floor context (railway tracks), the circulation (parametric
//! in v1.2, baked GLB in v1.0 / v1.1), the prop batches, plus the CPU-side
//! pick index and label sources. Built once on a background queue, then shared
//! behind an `Arc` by the [`Scene`](crate::scene::Scene) state machine.

use std::collections::HashMap;
use std::ops::{ControlFlow, Range};

use knz_core::package::levels::{GroupIdx, LevelIdx};
use knz_core::package::poi::PoiIdx;
use knz_core::package::LoadedPackage;

use crate::buildings::{build_station_buildings, ExtrudedBuildings, HostBuildingMeta};
use crate::circulation::{synthesize, CirculationSpec};
use crate::connector_views::ConnectorViews;
use crate::error::SceneError;
use crate::glb::{decode_glb, Banding, DecodeOptions, DecodedGlb, FeatureTable, FloorRef, MeshPart};
use crate::label_text::{capped_em_width, FULL_LABEL_MAX_CELLS};
use crate::labels::{tier_of, LabelKind, LabelSource, SlabHull, SlabMask, TIER_CONTEXT, TIER_CONTEXT_OVER_STATION};
use crate::math::{vec3, Aabb, Vec3};
use crate::mesh::{Layer, MeshChunk, MeshStats, LEVEL_EPS, NO_FEATURE};
use crate::outdoor_props::{OutdoorPropCatalog, OutdoorProps};
use crate::palette::Palette;
use crate::pick::{PickIndex, PickPart, PlanPick2d};
use crate::plan::{build_storey_plan, FloorPlan, PlanSet, PlanStore};
use crate::props::{PropCatalog, PropInstances, CATALOG_VERSION};

#[derive(Debug, Clone, Copy)]
pub struct SceneOptions {
    pub palette: Palette,
    /// Build the CPU pick index (skip for render-only tools).
    pub pick_index: bool,
    /// Decode GLBs on several threads. Ignored on `wasm32`.
    pub parallel: bool,
    /// Keep every chunk's vertices and indices. Without them (see
    /// [`MeshChunk::release_geometry`]) the assets hold what drawing,
    /// picking and labels need, a fraction of the size, and a backend
    /// uploads the geometry from [`SceneAssets::decode_geometry`].
    pub keep_geometry: bool,
    /// Build the 2D plan of every storey from the package's IMDF
    /// ([`SceneAssets::plans`]). On the parallel path it is built on a
    /// thread of its own while the GLBs decode.
    pub plans: bool,
}

impl Default for SceneOptions {
    fn default() -> Self {
        Self { palette: Palette::STA_NAVI, pick_index: true, parallel: true, keep_geometry: true, plans: true }
    }
}

/// One renderable storey: every IMDF level that shares a floor GLB.
#[derive(Debug, Clone)]
pub struct FloorAsset {
    pub group: GroupIdx,
    /// The level whose name stands for the storey.
    pub level: LevelIdx,
    /// Every member level, canonical first.
    pub levels: Vec<LevelIdx>,
    pub short_name: String,
    /// Every building its member levels declare (`floors[].building_id`),
    /// sorted: what tells sibling wings from stacked storeys in multi-building hubs.
    pub buildings: Vec<String>,
    pub ordinal: i32,
    /// World `y` of the slab in metres (explode factor 1).
    pub y: f32,
    /// Chunks of the floor GLB, as a range of [`SceneAssets::meshes`].
    pub meshes: Range<u32>,
    /// Context chunks (tracks) attached to this floor.
    pub context: Vec<u32>,
    /// Feature metadata of the floor GLB.
    pub features: FeatureTable,
    pub bounds: Aabb,
    /// [`bounds`](Self::bounds) without the railway context: the storey's own
    /// slab, what framing a single floor fits. Empty until known.
    pub slab_bounds: Aabb,
    /// Where the floor GLB's opaque geometry is solid in plan: what hides
    /// the labels of the storeys below while this one is on show.
    pub slab: SlabMask,
    /// Compact 8-point convex/oriented perimeter hull of this storey's slab in
    /// world `(x, z)` for zoom-sliding 3D floor tags (Arena 6).
    pub slab_hull: SlabHull,
}

impl FloorAsset {
    /// The storey's own footprint, tracks left out: [`slab_bounds`](Self::slab_bounds)
    /// once known, else [`bounds`](Self::bounds).
    pub fn slab_bounds(&self) -> Aabb {
        if self.slab_bounds.is_empty() {
            self.bounds
        } else {
            self.slab_bounds
        }
    }
}

/// The plan footprint of a floor's opaque triangles. Glass does not hide a label.
fn slab_mask(chunks: &[MeshChunk]) -> SlabMask {
    let mut bounds = Aabb::EMPTY;
    chunks.iter().for_each(|c| bounds.union(&c.bounds));
    let mut mask = SlabMask::new(&bounds);
    for chunk in chunks {
        let len = chunk.vertices.len();
        for group in chunk.groups.iter().filter(|g| g.layer == Layer::Opaque) {
            let indices = chunk.indices.get(group.start as usize..(group.start + group.count) as usize).unwrap_or(&[]);
            for t in indices.chunks_exact(3) {
                let (i0, i1, i2) = (usize::from(t[0]), usize::from(t[1]), usize::from(t[2]));
                if i0 < len && i1 < len && i2 < len {
                    mask.add_triangle(chunk.world_position(i0), chunk.world_position(i1), chunk.world_position(i2));
                }
            }
        }
    }
    mask
}

/// Compact 8-point `(x, z)` hull of a floor's opaque geometry.
fn slab_hull(chunks: &[MeshChunk]) -> SlabHull {
    let mut bounds = Aabb::EMPTY;
    chunks.iter().for_each(|c| bounds.union(&c.bounds));
    let hull = SlabHull::from_points_xz(chunks.iter().flat_map(|chunk| {
        let len = chunk.vertices.len();
        chunk.groups.iter().filter(|g| g.layer == Layer::Opaque).flat_map(move |g| {
            chunk.indices.get(g.start as usize..(g.start + g.count) as usize).unwrap_or(&[]).iter().filter_map(move |&idx| {
                let i = usize::from(idx);
                (i < len).then(|| {
                    let p = chunk.world_position(i);
                    [p.x, p.z]
                })
            })
        })
    }));
    if hull.is_valid() {
        hull
    } else {
        SlabHull::from_aabb(&bounds)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CirculationSource {
    #[default]
    None,
    /// Baked `3d/circulation.glb` (v1.0 / v1.1).
    LegacyGlb,
    /// Synthesised from `3d/circulation_spec.json` (v1.2).
    ParametricSpec,
}

#[derive(Debug, Clone, Default)]
pub struct SceneAssets {
    /// Everything to upload; other fields refer to chunks by index.
    pub meshes: Vec<MeshChunk>,
    /// Bottom-up.
    pub floors: Vec<FloorAsset>,
    /// Context chunks of every floor together, as a range of `meshes`.
    pub context_meshes: Range<u32>,
    /// The background streetscape (`3d/context_ground.glb`), one chunk per
    /// spatial tile, as a range of `meshes`. Drawn at street level, culled
    /// chunk by chunk; never part of a storey's slab, the pick index or
    /// [`bounds`](Self::bounds).
    pub ground_meshes: Range<u32>,
    /// Extruded LOD1 surrounding `neighbor_building` (and lateral `host_wing`)
    /// massing built once from `context/plan.geojson`, spatially chunked, as a
    /// range of `meshes` (Slot A). Never part of a storey's slab, the pick
    /// index, [`bounds`](Self::bounds), or the cutaway PiP.
    pub building_meshes: Range<u32>,
    /// Elevated `host_building` upper tower crowns built from
    /// `context/plan.geojson` as a range of `meshes` immediately following
    /// [`building_meshes`](Self::building_meshes) (Slot B). Never part of a
    /// storey's slab, the pick index, [`bounds`](Self::bounds), or the PiP.
    pub host_building_meshes: Range<u32>,
    /// Per-chunk cutaway metadata parallel to [`host_building_meshes`](Self::host_building_meshes).
    pub host_building_meta: Vec<HostBuildingMeta>,
    /// World bounds of outdoor context (`ground_meshes` ∪ `building_meshes`)
    /// used solely for radial distance haze; never widens station framing.
    pub outdoor_bounds: Aabb,
    /// Banded circulation chunks, as a range of `meshes`.
    pub circulation: Range<u32>,
    pub circulation_features: FeatureTable,
    pub circulation_source: CirculationSource,
    /// True once station circulation 3D geometry is resident (or the package declares none).
    pub circulation_3d_ready: bool,
    /// Parsed `3d/circulation_spec.json` read in Stage 0 so Stage 2 synthesises
    /// without re-reading the archive (and metadata is available immediately).
    pub circulation_spec: Option<CirculationSpec>,
    /// Indexed `3d/connector_views.json` cutaway views (or zero-schema fallback
    /// synthesized from graph geometry when the JSON is absent), built once at load.
    pub connector_views: ConnectorViews,
    pub prop_catalog: Option<PropCatalog>,
    pub props: PropInstances,
    /// Stylized procedural catalog for outdoor streetscape props (`context/props.json`).
    pub outdoor_prop_catalog: Option<OutdoorPropCatalog>,
    /// Outdoor streetscape prop placements; never widens station bounds or picking.
    pub outdoor_props: OutdoorProps,
    pub pick: PickIndex,
    pub labels: Vec<LabelSource>,
    /// Measured em-width cells of each label's name (parallel to [`Self::labels`]),
    /// computed via [`crate::label_text`] for CJK/Latin collision-box sizing.
    pub label_em_widths: Vec<f32>,
    /// Stable id of every POI of the package, indexed by [`PoiIdx`]: what a
    /// tap on a [`LabelKind::Poi`] label resolves to.
    pub poi_ids: Vec<String>,
    /// The POI that stands for a unit polygon, by `(floor, feature)`.
    pub unit_pois: HashMap<(usize, u32), PoiIdx>,
    /// The unit polygon each POI names, as `(floor, feature)` and indexed by
    /// [`PoiIdx`]. `None` for a point POI (a gate, an exit), which has no
    /// polygon of its own, and for a unit that has no mesh.
    pub poi_units: Vec<Option<(usize, u32)>>,
    /// World bounds of all geometry at explode factor 1.
    pub bounds: Aabb,
    pub palette: Palette,
    /// The flat 2D plan of every storey, drawn in place of its massing in
    /// plan view; empty for a storey the package has no IMDF for.
    pub plans: PlanSet,
    /// Recoverable oddities (a missing mesh, an unattached context node).
    pub warnings: Vec<String>,
}

/// Appends the feature table of the fallback GLB to the spec's and renumbers
/// the fallback's vertices to match. Features past what a `u16` id can
/// address lose their id ([`NO_FEATURE`]); returns how many did.
fn append_fallback_features(features: &mut FeatureTable, mut fallback: FeatureTable, chunks: &mut [MeshChunk]) -> usize {
    let offset = features.len();
    let room = usize::from(NO_FEATURE).saturating_sub(offset);
    let dropped = fallback.len().saturating_sub(room);
    for vertex in chunks.iter_mut().flat_map(|c| &mut c.vertices) {
        let feature = &mut vertex.feature[0];
        if *feature != NO_FEATURE {
            *feature = if usize::from(*feature) < room { *feature + offset as u16 } else { NO_FEATURE };
        }
    }
    fallback.kinds.resize(fallback.ids.len(), Default::default());
    features.ids.extend(fallback.ids.into_iter().take(room));
    features.kinds.extend(fallback.kinds.into_iter().take(room));
    dropped
}

/// The unit polygon each of `unit_ids` names, as `(floor, feature)`: the
/// lowest floor that has the id, and the first feature of that floor with it,
/// as [`SceneAssets::find_unit`] answers. One pass over the floors' feature
/// tables, whatever the number of POIs.
fn link_units<'a>(unit_ids: impl Iterator<Item = Option<&'a str>> + Clone, floors: &[FloorAsset]) -> Vec<Option<(usize, u32)>> {
    let mut found: HashMap<&str, Option<(usize, u32)>> = unit_ids.clone().flatten().map(|id| (id, None)).collect();
    for (f, floor) in floors.iter().enumerate() {
        for (feature, id) in floor.features.ids.iter().enumerate() {
            if let Some(slot @ None) = found.get_mut(&**id) {
                *slot = Some((f, feature as u32));
            }
        }
    }
    unit_ids.map(|id| found.get(id?).copied().flatten()).collect()
}

/// Most GLB bytes the parallel path decodes at once. A floor decodes to
/// about two and a half times its GLB, so this holds the meshes in flight to
/// some 30 MiB however many cores there are; a GLB over the budget runs alone.
pub const DECODE_BUDGET_BYTES: usize = 12 << 20;
/// Threads of the parallel path (native only: wasm32 decodes on its one thread).
#[cfg(not(target_arch = "wasm32"))]
const MAX_DECODE_WORKERS: usize = 8;

/// Runs `job(i)` for every job and hands each result to `take` on the
/// calling thread, as soon as it is ready, until `take` breaks. On the
/// parallel path up to [`MAX_DECODE_WORKERS`] threads run jobs, heaviest
/// first, and a job starts only while the `weights` of the jobs whose results
/// `take` has not had yet fit [`DECODE_BUDGET_BYTES`] together (one job
/// always runs).
fn stream_jobs<T: Send>(weights: &[usize], parallel: bool, job: impl Fn(usize) -> T + Sync, mut take: impl FnMut(usize, T) -> ControlFlow<()>) {
    // Heaviest first: the longest job starts at once.
    let mut order: Vec<usize> = (0..weights.len()).collect();
    knz_core::sort::shell_sort_by(&mut order, |&a, &b| weights[b].cmp(&weights[a]).then(a.cmp(&b)));
    #[cfg(not(target_arch = "wasm32"))]
    if parallel && weights.len() > 1 {
        let workers = std::thread::available_parallelism().map_or(1, usize::from).min(weights.len()).min(MAX_DECODE_WORKERS);
        return stream_parallel(&order, weights, workers, DECODE_BUDGET_BYTES, job, take);
    }
    let _ = parallel;
    for i in order {
        if take(i, job(i)).is_break() {
            return;
        }
    }
}

/// The parallel path of [`stream_jobs`], on `workers` threads within `budget`.
///
/// Whatever way the calling thread leaves (every result taken, `take`
/// breaking, a job panicking, `take` panicking), no job starts after it and
/// every worker returns, so a panic reaches the caller instead of leaving the
/// workers waiting for room that never comes. A job already running finishes.
#[cfg(not(target_arch = "wasm32"))]
fn stream_parallel<T: Send>(
    order: &[usize],
    weights: &[usize],
    workers: usize,
    budget: usize,
    job: impl Fn(usize) -> T + Sync,
    mut take: impl FnMut(usize, T) -> ControlFlow<()>,
) {
    use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
    use std::sync::{mpsc, Condvar, Mutex, MutexGuard, PoisonError};

    struct Pool {
        /// Jobs of `order` started.
        started: usize,
        /// Weight of the jobs whose results `take` has not had yet.
        in_flight: usize,
        cancelled: bool,
    }
    let pool = Mutex::new(Pool { started: 0, in_flight: 0, cancelled: false });
    let room = Condvar::new();
    let lock = || pool.lock().unwrap_or_else(PoisonError::into_inner);
    /// Cancels the pool when the calling thread leaves, by any way.
    struct Cancel<'a>(&'a dyn Fn() -> MutexGuard<'a, Pool>, &'a Condvar);
    impl Drop for Cancel<'_> {
        fn drop(&mut self) {
            (self.0)().cancelled = true;
            self.1.notify_all();
        }
    }

    let (done, results) = mpsc::channel();
    let mut panicked = None;
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let (done, lock, room, job) = (done.clone(), &lock, &room, &job);
            scope.spawn(move || loop {
                let i = {
                    let mut s = lock();
                    loop {
                        if s.cancelled {
                            return;
                        }
                        let Some(&i) = order.get(s.started) else { return };
                        // A job over the whole budget runs once nothing else is in flight.
                        if s.in_flight == 0 || s.in_flight + weights[i] <= budget {
                            s.started += 1;
                            s.in_flight += weights[i];
                            break i;
                        }
                        s = room.wait(s).unwrap_or_else(PoisonError::into_inner);
                    }
                };
                // A panic goes to the calling thread, which cancels the rest.
                if done.send((i, catch_unwind(AssertUnwindSafe(|| job(i))))).is_err() {
                    return;
                }
            });
        }
        drop(done);
        let _cancel = Cancel(&lock, &room);
        for (i, result) in results {
            let flow = match result {
                Ok(value) => take(i, value),
                Err(payload) => {
                    panicked = Some(payload);
                    ControlFlow::Break(())
                }
            };
            if flow.is_break() {
                return;
            }
            lock().in_flight -= weights[i];
            room.notify_all();
        }
    });
    if let Some(payload) = panicked {
        resume_unwind(payload);
    }
}

enum Job<'a> {
    Floor(&'a str, GroupIdx),
    Context(&'a str),
    Ground(&'a str),
    Buildings(&'a str),
    /// Synthesised from `spec` (v1.2), plus the meshes of `glb`: the
    /// spec's fallback, or without a spec the baked v1.0 / v1.1 mesh.
    Circulation {
        spec: Option<&'a str>,
        glb: Option<&'a str>,
    },
}

impl Job<'_> {
    /// The GLB (or spec) the job reads, for errors.
    fn path(&self) -> String {
        match *self {
            Self::Floor(path, _) | Self::Context(path) | Self::Ground(path) | Self::Buildings(path) => path,
            Self::Circulation { spec, glb } => glb.or(spec).unwrap_or_default(),
        }
        .to_owned()
    }

    /// Roughly what decoding the job holds at its peak, in GLB bytes.
    fn weight(&self, pkg: &LoadedPackage) -> usize {
        // The entry's size, from the index: nothing is read (or, out of a source, copied).
        let glb = |path: &str| pkg.archive().get(path).map_or(0, |entry| entry.compressed_size as usize);
        match *self {
            Self::Floor(path, _) | Self::Context(path) | Self::Ground(path) | Self::Buildings(path) => glb(path),
            // Synthesis builds about as much as a large floor decodes to.
            Self::Circulation { spec, glb: path } => path.map_or(0, glb) + spec.map_or(0, |_| DECODE_BUDGET_BYTES / 2),
        }
    }
}

/// The storeys with a mesh, bottom-up, still without anything decoded; their
/// elevations; and the jobs that decode the package's meshes. The floors'
/// jobs come first, in the floors' order.
fn plan(pkg: &LoadedPackage) -> (Vec<FloorAsset>, Vec<FloorRef>, Vec<Job<'_>>) {
    let levels = pkg.levels();
    let manifest = pkg.manifest();
    let datum = manifest.anchor.elev_m;
    let mut floors: Vec<FloorAsset> = levels
        .groups()
        .iter()
        .enumerate()
        .filter(|(_, g)| !g.glb_path.is_empty())
        .map(|(i, g)| FloorAsset {
            group: i as GroupIdx,
            level: g.canonical_level,
            levels: g.members.clone(),
            short_name: g.short_name.clone(),
            buildings: levels.buildings_of(g),
            ordinal: levels.get(g.canonical_level).ordinal,
            y: (g.z_m - datum) as f32,
            meshes: 0..0,
            context: Vec::new(),
            features: FeatureTable::default(),
            bounds: Aabb::EMPTY,
            slab_bounds: Aabb::EMPTY,
            slab: SlabMask::default(),
            slab_hull: SlabHull::EMPTY,
        })
        .collect();
    knz_core::sort::insertion_sort_by(&mut floors, |a, b| a.y.total_cmp(&b.y));

    let mut floor_refs: Vec<FloorRef> = Vec::new();
    for f in &floors {
        if !floor_refs.iter().any(|r| (r.y - f.y).abs() <= LEVEL_EPS) {
            floor_refs.push(FloorRef { ordinal: f.ordinal, y: f.y });
        }
    }

    let mut jobs: Vec<Job<'_>> = floors.iter().map(|f| Job::Floor(levels.groups()[f.group as usize].glb_path.as_str(), f.group)).collect();
    if let Some(path) = manifest.entries.context_glb.as_deref() {
        jobs.push(Job::Context(path));
    }
    // v1.2 readers fall back to the baked GLB only when there is no parametric spec.
    let spec = manifest.entries.circulation_spec.as_deref();
    let glb = if spec.is_some() { manifest.entries.circulation_fallback_glb.as_deref() } else { manifest.entries.circulation_glb.as_deref() };
    if spec.is_some() || glb.is_some() {
        jobs.push(Job::Circulation { spec, glb });
    }
    if let Some(path) = manifest.entries.context_ground_glb.as_deref() {
        jobs.push(Job::Ground(path));
    }
    if let Some(path) = pkg.context_plan_path() {
        jobs.push(Job::Buildings(path));
    }
    (floors, floor_refs, jobs)
}

/// What one job decoded to, before it is placed in the assets.
enum Decoded {
    Floor {
        chunks: Vec<MeshChunk>,
        features: FeatureTable,
        pick: Vec<PickPart>,
        slab: SlabMask,
        slab_hull: SlabHull,
    },
    Context(Vec<MeshPart>),
    Ground(Vec<MeshChunk>),
    Buildings(ExtrudedBuildings),
    Circulation(Circulation),
    /// The archive does not serve the job's GLB; knz-core already warned.
    Missing(String),
}

struct Circulation {
    chunks: Vec<MeshChunk>,
    features: FeatureTable,
    source: CirculationSource,
    /// The GLB the job names and the archive does not serve.
    missing: Option<String>,
    /// Irregular stairs the spec leaves to the fallback GLB.
    delegated: usize,
    /// Fallback features past the feature id range.
    dropped: usize,
}

impl Decoded {
    fn release_geometry(&mut self) {
        let chunks: Box<dyn Iterator<Item = &mut MeshChunk>> = match self {
            Self::Floor { chunks, .. } | Self::Ground(chunks) | Self::Circulation(Circulation { chunks, .. }) => Box::new(chunks.iter_mut()),
            Self::Buildings(ext) => Box::new(ext.neighbors.iter_mut().chain(ext.hosts.iter_mut())),
            Self::Context(parts) => Box::new(parts.iter_mut().flat_map(|p| p.chunks.iter_mut())),
            Self::Missing(_) => return,
        };
        chunks.for_each(MeshChunk::release_geometry);
    }
}

/// Decodes one job's meshes. `derive`: also what the assets keep besides the
/// geometry (a floor's slab footprint, and with `pick` its pick triangles).
fn decode_job(pkg: &LoadedPackage, job: &Job<'_>, floor_refs: &[FloorRef], palette: &Palette, derive: bool, pick: bool) -> Result<Decoded, SceneError> {
    let decode = |path: &str, banding, collect_pick| -> Result<Option<DecodedGlb>, SceneError> {
        match pkg.glb(path) {
            Ok(slice) => decode_glb(path, &slice.bytes[..slice.declared_len as usize], &DecodeOptions { banding, collect_pick, palette }).map(Some),
            // knz-core already reports the missing or compressed mesh as a package warning.
            Err(_) => Ok(None),
        }
    };
    match *job {
        Job::Floor(path, group) => {
            let Some(glb) = decode(path, Banding::None, derive && pick)? else { return Ok(Decoded::Missing(path.to_owned())) };
            let authored = crate::bus_stops::authored(&glb.parts);
            let mut chunks: Vec<MeshChunk> = glb.parts.into_iter().flat_map(|p| p.chunks).collect();
            // From the floor GLB alone: tracks and trains are not storeys.
            let slab = if derive { slab_mask(&chunks) } else { SlabMask::default() };
            let hull = if derive { slab_hull(&chunks) } else { SlabHull::EMPTY };
            // Build per-floor PickPart inline so raw PickSoups never accumulate across floors.
            let pick = if derive && pick { glb.pick.into_iter().filter_map(PickPart::build).collect() } else { Vec::new() };
            chunks.extend(crate::bus_stops::build(pkg, group, &authored));
            Ok(Decoded::Floor { chunks, features: glb.features, pick, slab, slab_hull: hull })
        }
        Job::Context(path) => Ok(decode(path, Banding::None, false)?.map_or_else(|| Decoded::Missing(path.to_owned()), |glb| Decoded::Context(glb.parts))),
        Job::Ground(path) => {
            Ok(decode(path, Banding::None, false)?.map_or_else(|| Decoded::Missing(path.to_owned()), |glb| Decoded::Ground(ground_chunks(pkg, glb.parts))))
        }
        Job::Buildings(_) => Ok(Decoded::Buildings(build_station_buildings(pkg))),
        Job::Circulation { spec, glb } => {
            let mut out =
                Circulation { chunks: Vec::new(), features: FeatureTable::default(), source: CirculationSource::None, missing: None, delegated: 0, dropped: 0 };
            if let Some(path) = glb {
                match decode(path, Banding::Circulation { floors: floor_refs }, false)? {
                    Some(glb) => {
                        out.chunks = glb.parts.into_iter().flat_map(|p| p.chunks).collect();
                        out.features = glb.features;
                        out.source = CirculationSource::LegacyGlb;
                    }
                    None => out.missing = Some(path.to_owned()),
                }
            }
            if let Some(path) = spec {
                let spec = CirculationSpec::parse(path, &pkg.read_text_entry(path)?)?;
                let synth = synthesize(&spec, floor_refs, palette);
                out.delegated = synth.delegated_to_fallback;
                // The spec's features keep their ids; the fallback GLB's follow them.
                let mut features = synth.features;
                out.dropped = append_fallback_features(&mut features, std::mem::take(&mut out.features), &mut out.chunks);
                out.chunks.splice(0..0, synth.chunks);
                out.features = features;
                out.source = CirculationSource::ParametricSpec;
            }
            Ok(Decoded::Circulation(out))
        }
    }
}

/// Context parts that are drawn: with geometry, in a station with storeys.
fn drawn_parts(parts: Vec<MeshPart>, floors: &[FloorAsset]) -> impl Iterator<Item = (MeshPart, Aabb)> + '_ {
    parts.into_iter().filter_map(move |part| {
        let mut bounds = Aabb::EMPTY;
        part.chunks.iter().for_each(|c| bounds.union(&c.bounds));
        (!bounds.is_empty() && !floors.is_empty()).then_some((part, bounds))
    })
}

/// The drawn chunks of the background streetscape: every node's, with geometry.
fn ground_chunks(pkg: &LoadedPackage, parts: Vec<MeshPart>) -> Vec<MeshChunk> {
    let mut ground: Vec<_> = parts.into_iter().flat_map(|p| p.chunks).filter(|c| !c.bounds.is_empty() && c.index_count() > 0).collect();
    crate::bus_stops::paint_street(pkg, &mut ground);
    ground
}

/// Result of single-pass Stage 2 decode for one storey's 3D floor GLB.
pub struct Floor3dDecoded {
    pub floor: usize,
    pub chunks: Vec<MeshChunk>,
    pub features: FeatureTable,
    pub(crate) pick: Vec<PickPart>,
    pub slab: SlabMask,
    pub slab_hull: SlabHull,
    pub bounds: Aabb,
}

impl Floor3dDecoded {
    /// Drops CPU vertex/index vectors on every chunk after GPU upload, leaving
    /// only chunk metadata (bounds, groups, model, counts) for `SceneAssets`.
    pub fn release_geometry(&mut self) {
        for chunk in &mut self.chunks {
            chunk.release_geometry();
        }
    }
}

/// Result of single-pass Stage 2 decode for station circulation (parametric spec + optional fallback/legacy GLB).
pub struct Circulation3dDecoded {
    pub chunks: Vec<MeshChunk>,
    pub features: FeatureTable,
    pub source: CirculationSource,
    pub warnings: Vec<String>,
}

impl Circulation3dDecoded {
    pub fn release_geometry(&mut self) {
        for chunk in &mut self.chunks {
            chunk.release_geometry();
        }
    }
}

/// Result of single-pass Stage 2 decode for the context meshes: per-floor
/// railway tracks, extruded LOD1 surrounding buildings, and the background streetscape.
pub struct Context3dDecoded {
    /// `(target_floor_index, chunks, bounds)` per context part.
    pub parts: Vec<(usize, Vec<MeshChunk>, Aabb)>,
    /// Spatially chunked extruded LOD1 `neighbor_building` meshes from `context/plan.geojson`.
    pub buildings: Vec<MeshChunk>,
    /// Elevated `host_building` upper tower crown chunks from `context/plan.geojson`.
    pub host_buildings: Vec<MeshChunk>,
    /// Per-chunk metadata parallel to [`host_buildings`](Self::host_buildings).
    pub host_building_meta: Vec<HostBuildingMeta>,
    /// Chunks of `3d/context_ground.glb`, after every part's and building's.
    pub ground: Vec<MeshChunk>,
    /// Exact extruded roof elevation (`base_y + height_m`) per building label, when matched.
    pub label_roof_y: Vec<Option<f32>>,
    pub warnings: Vec<String>,
}

impl Context3dDecoded {
    pub fn release_geometry(&mut self) {
        for (_, chunks, _) in &mut self.parts {
            for chunk in chunks {
                chunk.release_geometry();
            }
        }
        self.buildings.iter_mut().for_each(MeshChunk::release_geometry);
        self.host_buildings.iter_mut().for_each(MeshChunk::release_geometry);
        self.ground.iter_mut().for_each(MeshChunk::release_geometry);
    }

    /// Every chunk in the order [`SceneAssets::apply_context_3d`] places them,
    /// for one batch upload.
    pub fn chunk_slices(&self) -> Vec<&[MeshChunk]> {
        self.parts
            .iter()
            .map(|(_, chunks, _)| chunks.as_slice())
            .chain([self.buildings.as_slice(), self.host_buildings.as_slice(), self.ground.as_slice()])
            .collect()
    }
}

/// Result of Stage 2 decode for instanced props (indoor and outdoor).
pub struct Props3dDecoded {
    pub catalog: Option<PropCatalog>,
    pub instances: PropInstances,
    pub outdoor_catalog: Option<OutdoorPropCatalog>,
    pub outdoor_props: OutdoorProps,
    pub warnings: Vec<String>,
}

fn load_outdoor_props(pkg: &LoadedPackage, floors: &[FloorAsset], warnings: &mut Vec<String>) -> (OutdoorProps, Option<OutdoorPropCatalog>) {
    let Some(path) = pkg.context_props_path() else {
        return (OutdoorProps::default(), None);
    };
    let street_y = street_floor(floors.iter().map(|f| f.ordinal)).and_then(|i| floors.get(i)).map_or(0.0, |f| f.y);
    let bytes = match pkg.read_text_entry(path) {
        Ok(b) => b,
        Err(error) => {
            warnings.push(format!("{path}: unreadable outdoor props ({error})"));
            return (OutdoorProps::default(), None);
        }
    };
    match OutdoorProps::parse(path, &bytes, street_y) {
        Ok(props) if !props.is_empty() => (props, Some(OutdoorPropCatalog::stylized())),
        Ok(props) => (props, None),
        Err(error) => {
            warnings.push(format!("{path}: invalid outdoor props ({error})"));
            (OutdoorProps::default(), None)
        }
    }
}

fn floor_refs_of(floors: &[FloorAsset]) -> Vec<FloorRef> {
    let mut refs = Vec::new();
    for f in floors {
        if !refs.iter().any(|r: &FloorRef| (r.y - f.y).abs() <= LEVEL_EPS) {
            refs.push(FloorRef { ordinal: f.ordinal, y: f.y });
        }
    }
    refs
}

impl SceneAssets {
    /// Stage 0 zero-GLB open: builds floor metadata, parses `circulation_spec.json`
    /// if present, builds the active storey's multi-level 2D plan + shell via
    /// streaming 64 KiB DEFLATE, seeds `FeatureTable` / `PlanPick2d` / `SlabMask` /
    /// labels / unit links, and places CPU plan buffers in the returned
    /// [`PlanStore`] (keeping only lightweight metadata on `SceneAssets`).
    ///
    /// Reads **zero** `.glb` bytes.
    pub fn stage0_from_package(pkg: &LoadedPackage, initial_floor: Option<usize>, options: &SceneOptions) -> Result<(Self, PlanStore, usize), SceneError> {
        let levels = pkg.levels();
        let manifest = pkg.manifest();
        let mut warnings = Vec::new();
        let (mut floors, _, _) = plan(pkg);
        let active_floor = initial_floor.filter(|&f| f < floors.len()).or_else(|| floors.iter().position(|f| f.ordinal == 0)).unwrap_or(0);

        // Read `3d/circulation_spec.json` in Stage 0 (small JSON, zero GLB reads).
        let (circulation_spec, circulation_source) = match manifest.entries.circulation_spec.as_deref() {
            Some(path) => {
                let spec = CirculationSpec::parse(path, &pkg.read_text_entry(path)?)?;
                (Some(spec), CirculationSource::ParametricSpec)
            }
            None => (None, CirculationSource::None),
        };
        let circulation_3d_ready = manifest.entries.circulation_spec.is_none() && manifest.entries.circulation_glb.is_none();
        let connector_views = ConnectorViews::from_package(pkg, &mut warnings)?;

        let mut plan_metas = vec![FloorPlan::default(); floors.len()];
        let mut shell_meta = FloorPlan::default();
        let mut plan_store = PlanStore::new(floors.len());
        let mut pick = PickIndex::empty(floors.len());

        // Build active storey's multi-level 2D plan + shell in one streaming IMDF pass.
        if options.plans && !floors.is_empty() {
            match build_storey_plan(pkg, &floors[active_floor], true) {
                Ok((active_plan, shell_plan)) => {
                    if !active_plan.is_empty() {
                        floors[active_floor].features = FeatureTable::from_units(&active_plan.units);
                        floors[active_floor].slab = active_plan.slab_mask();
                        floors[active_floor].slab_hull = active_plan.slab_hull;
                        floors[active_floor].bounds.union(&active_plan.bounds);
                        if options.pick_index {
                            if let Some(pick2d) = PlanPick2d::build(&active_plan, floors[active_floor].y) {
                                pick.set_floor_plan2d(active_floor, pick2d);
                            }
                        }
                        plan_metas[active_floor] = active_plan.meta_only();
                        plan_store.floors[active_floor] = Some(active_plan);
                    }
                    if let Some(shell) = shell_plan {
                        if !shell.is_empty() {
                            shell_meta = shell.meta_only();
                            plan_store.shell = Some(shell);
                        }
                    }
                }
                Err(error) => {
                    warnings.push(format!("no 2D plan: {error}"));
                }
            }
        }

        // Seed station and per-floor fallback bounds from the shell footprint
        // (when IMDF is present), else POIs and graph nodes, so `frame_station`
        // and SW-corner floor tags sit at the building perimeter in Stage 0
        // instead of landing on interior concourse POIs.
        let floor_groups: Vec<GroupIdx> = floors.iter().map(|f| f.group).collect();
        let floor_of_level = |level: LevelIdx| {
            let group = levels.get(level).group;
            floor_groups.iter().position(|&g| g == group)
        };
        let mut station_bounds = Aabb::EMPTY;
        if !shell_meta.bounds.is_empty() {
            station_bounds.union(&shell_meta.bounds);
        }
        for floor in &floors {
            if !floor.bounds.is_empty() {
                station_bounds.union(&floor.bounds);
            }
        }
        let all_pois = pkg.pois().all();
        if station_bounds.is_empty() {
            for poi in all_pois {
                let p = Vec3::from_enu(poi.xyz);
                station_bounds.grow(p);
                if let Some(f) = floor_of_level(poi.level) {
                    let y = floors[f].y;
                    floors[f].bounds.grow(vec3(p.x, y, p.z));
                }
            }
            let graph = pkg.graph();
            for n in 0..graph.node_count() as u32 {
                let p = Vec3::from_enu(graph.node_xyz(n));
                station_bounds.grow(p);
                if let Some(f) = floor_of_level(graph.node_level(n)) {
                    let y = floors[f].y;
                    floors[f].bounds.grow(vec3(p.x, y, p.z));
                }
            }
        } else {
            // Extend Y span to cover every storey elevation.
            for floor in &floors {
                station_bounds.min.y = station_bounds.min.y.min(floor.y);
                station_bounds.max.y = station_bounds.max.y.max(floor.y);
            }
        }
        // Give any floor without its own plan/3D bounds the station's horizontal footprint.
        if !station_bounds.is_empty() {
            for floor in &mut floors {
                if floor.bounds.is_empty() {
                    floor.bounds =
                        Aabb { min: vec3(station_bounds.min.x, floor.y, station_bounds.min.z), max: vec3(station_bounds.max.x, floor.y, station_bounds.max.z) };
                }
            }
        }
        // No context is attached in Stage 0: the bounds so far are the storeys' own.
        for floor in &mut floors {
            floor.slab_bounds = floor.bounds;
            if !floor.slab_hull.is_valid() && !floor.bounds.is_empty() {
                floor.slab_hull = SlabHull::from_aabb(&floor.bounds);
            }
        }

        // Label sources: POIs on storeys that have a mesh, and one tag per storey.
        let mut labels: Vec<LabelSource> = Vec::new();
        let mut label_em_widths: Vec<f32> = Vec::new();
        for (i, poi) in all_pois.iter().enumerate().filter(|(_, poi)| !poi.hidden) {
            let Some(floor) = floor_of_level(poi.level) else { continue };
            labels.push(LabelSource {
                kind: LabelKind::Poi(i as u32),
                position: Vec3::from_enu(poi.label_xyz()),
                floor,
                tier: tier_of(poi.category),
                priority: poi.priority,
            });
            let cells = capped_em_width(poi.name.ja(), FULL_LABEL_MAX_CELLS).max(capped_em_width(poi.name.en(), FULL_LABEL_MAX_CELLS));
            label_em_widths.push(cells);
        }
        for (i, floor) in floors.iter().enumerate() {
            if !floor.bounds.is_empty() {
                labels.push(LabelSource {
                    kind: LabelKind::Floor(i),
                    position: vec3(floor.bounds.min.x, floor.y, floor.bounds.max.z),
                    floor: i,
                    tier: 0,
                    priority: 1.0e6,
                });
                label_em_widths.push(capped_em_width(&floor.short_name, FULL_LABEL_MAX_CELLS));
            }
        }
        push_building_labels(pkg, &floors, &mut labels, &mut label_em_widths);

        let mut unit_pois: HashMap<(usize, u32), PoiIdx> = HashMap::new();
        let poi_units = link_units(all_pois.iter().map(|poi| poi.unit_id.as_deref()), &floors);
        for (i, poi) in all_pois.iter().enumerate().filter(|(_, poi)| !poi.hidden) {
            let Some(unit) = poi_units[i] else { continue };
            let holder = unit_pois.entry(unit).or_insert(i as PoiIdx);
            if poi.priority > all_pois[*holder as usize].priority {
                *holder = i as PoiIdx;
            }
        }
        let poi_ids = all_pois.iter().map(|poi| poi.id.clone()).collect();

        let assets = Self {
            meshes: Vec::new(),
            floors,
            context_meshes: 0..0,
            ground_meshes: 0..0,
            building_meshes: 0..0,
            host_building_meshes: 0..0,
            host_building_meta: Vec::new(),
            outdoor_bounds: Aabb::EMPTY,
            circulation: 0..0,
            circulation_features: FeatureTable::default(),
            circulation_source,
            circulation_3d_ready,
            circulation_spec,
            connector_views,
            prop_catalog: None,
            props: PropInstances::default(),
            outdoor_prop_catalog: None,
            outdoor_props: OutdoorProps::default(),
            pick,
            labels,
            label_em_widths,
            poi_ids,
            unit_pois,
            poi_units,
            bounds: station_bounds,
            palette: options.palette,
            plans: PlanSet { floors: plan_metas, shell: shell_meta },
            warnings,
        };
        Ok((assets, plan_store, active_floor))
    }

    /// Re-links POI ↔ unit mappings for storey `floor` after Stage 1 plan units
    /// or Stage 2 GLB features arrive (preserving Stage 0 prefix indices).
    fn relink_floor_units(&mut self, floor: usize, pkg: &LoadedPackage) {
        let Some(floor_asset) = self.floors.get(floor) else { return };
        let all_pois = pkg.pois().all();
        if self.poi_units.len() != all_pois.len() {
            self.poi_units.resize(all_pois.len(), None);
        }
        for (i, poi) in all_pois.iter().enumerate() {
            let Some(unit_id) = poi.unit_id.as_deref() else { continue };
            let prev = self.poi_units[i];
            // Keep existing lower-floor link if already found on a lower storey.
            if let Some((existing_floor, _)) = prev {
                if existing_floor < floor {
                    continue;
                }
            }
            if let Some(feature) = floor_asset.features.find(unit_id) {
                if let Some((old_floor, old_feature)) = prev {
                    if (old_floor, old_feature) != (floor, feature) && self.unit_pois.get(&(old_floor, old_feature)) == Some(&(i as PoiIdx)) {
                        self.unit_pois.remove(&(old_floor, old_feature));
                    }
                }
                self.poi_units[i] = Some((floor, feature));
                if !poi.hidden {
                    let holder = self.unit_pois.entry((floor, feature)).or_insert(i as PoiIdx);
                    if poi.priority > all_pois[*holder as usize].priority {
                        *holder = i as PoiIdx;
                    }
                }
            }
        }
    }

    /// Installs Stage 1 metadata (`PlanMeta`, `PlanPick2d`, `SlabMask`, seeded
    /// unit features) for `floor` once its 2D plan has been built.
    pub fn apply_floor_plan_meta(&mut self, floor: usize, meta: FloorPlan, pick2d: Option<PlanPick2d>, slab: SlabMask, pkg: &LoadedPackage) {
        if floor >= self.floors.len() {
            return;
        }
        if self.plans.floors.len() <= floor {
            self.plans.floors.resize(floor + 1, FloorPlan::default());
        }
        if !meta.is_empty() {
            if self.floors[floor].features.is_empty() && !meta.units.is_empty() {
                self.floors[floor].features = FeatureTable::from_units(&meta.units);
                self.relink_floor_units(floor, pkg);
            }
            if self.floors[floor].meshes.is_empty() {
                self.floors[floor].slab = slab;
                let y = self.floors[floor].y;
                self.floors[floor].bounds = Aabb { min: vec3(meta.bounds.min.x, y, meta.bounds.min.z), max: vec3(meta.bounds.max.x, y, meta.bounds.max.z) };
                self.floors[floor].slab_bounds = self.floors[floor].bounds;
                if meta.slab_hull.is_valid() {
                    self.floors[floor].slab_hull = meta.slab_hull;
                }
            } else {
                self.floors[floor].bounds.union(&meta.bounds);
                self.floors[floor].slab_bounds.union(&meta.bounds);
            }
            self.bounds.union(&self.floors[floor].bounds);
            if let Some(pick) = pick2d {
                self.pick.set_floor_plan2d(floor, pick);
            }
            self.plans.floors[floor] = meta;
            self.refresh_floor_label(floor);
        }
    }

    fn refresh_floor_label(&mut self, floor: usize) {
        let Some(f) = self.floors.get(floor) else { return };
        if f.bounds.is_empty() {
            return;
        }
        let pos = vec3(f.bounds.min.x, f.y, f.bounds.max.z);
        if let Some(lbl) = self.labels.iter_mut().find(|l| l.kind == LabelKind::Floor(floor)) {
            lbl.position = pos;
        }
    }

    /// Single-pass Stage 2 decode for one storey's 3D floor GLB: decodes the GLB
    /// once, preserves `prefix_features` indices via
    /// [`FeatureTable::intern_preserving_prefix`], and builds `SlabMask` and
    /// inline [`PickPart`]s.
    pub fn decode_floor_3d(
        pkg: &LoadedPackage,
        floor: usize,
        group: GroupIdx,
        prefix_features: &FeatureTable,
        palette: &Palette,
        collect_pick: bool,
    ) -> Result<Option<Floor3dDecoded>, SceneError> {
        let path = pkg
            .levels()
            .groups()
            .get(group as usize)
            .ok_or_else(|| SceneError::schema("levels", format!("floor group {group} is not in this package")))?
            .glb_path
            .as_str();
        if path.is_empty() {
            return Ok(None);
        }
        let Ok(slice) = pkg.glb(path) else { return Ok(None) };
        let mut glb = decode_glb(path, &slice.bytes[..slice.declared_len as usize], &DecodeOptions { banding: Banding::None, collect_pick, palette })?;
        let authored = crate::bus_stops::authored(&glb.parts);
        let mut chunks: Vec<MeshChunk> = glb.parts.into_iter().flat_map(|p| p.chunks).collect();
        let features = FeatureTable::intern_preserving_prefix(prefix_features, glb.features, &mut chunks, &mut glb.pick);
        let slab = slab_mask(&chunks);
        let hull = slab_hull(&chunks);
        let pick = if collect_pick { glb.pick.into_iter().filter_map(PickPart::build).collect() } else { Vec::new() };
        let mut bounds = Aabb::EMPTY;
        for c in &chunks {
            bounds.union(&c.bounds);
        }
        chunks.extend(crate::bus_stops::build(pkg, group, &authored));
        Ok(Some(Floor3dDecoded { floor, chunks, features, pick, slab, slab_hull: hull, bounds }))
    }

    /// Single-pass Stage 2 decode for station circulation using the cached Stage 0
    /// `CirculationSpec` (if any) plus fallback/legacy GLB.
    pub fn decode_circulation_3d(
        pkg: &LoadedPackage,
        floors: &[FloorAsset],
        cached_spec: Option<&CirculationSpec>,
        palette: &Palette,
    ) -> Result<Option<Circulation3dDecoded>, SceneError> {
        let manifest = pkg.manifest();
        let spec_path = manifest.entries.circulation_spec.as_deref();
        let glb_path = if spec_path.is_some() { manifest.entries.circulation_fallback_glb.as_deref() } else { manifest.entries.circulation_glb.as_deref() };
        if spec_path.is_none() && glb_path.is_none() {
            return Ok(None);
        }
        let floor_refs = floor_refs_of(floors);
        let mut chunks = Vec::new();
        let mut features = FeatureTable::default();
        let mut source = CirculationSource::None;
        let mut warnings = Vec::new();
        if let Some(path) = glb_path {
            match pkg.glb(path) {
                Ok(slice) => {
                    let glb = decode_glb(
                        path,
                        &slice.bytes[..slice.declared_len as usize],
                        &DecodeOptions { banding: Banding::Circulation { floors: &floor_refs }, collect_pick: false, palette },
                    )?;
                    chunks = glb.parts.into_iter().flat_map(|p| p.chunks).collect();
                    features = glb.features;
                    source = CirculationSource::LegacyGlb;
                }
                Err(_) => warnings.push(format!("mesh not available: {path}")),
            }
        }
        if let Some(path) = spec_path {
            let owned_spec;
            let spec = match cached_spec {
                Some(spec) => spec,
                None => {
                    owned_spec = CirculationSpec::parse(path, &pkg.read_text_entry(path)?)?;
                    &owned_spec
                }
            };
            let synth = synthesize(spec, &floor_refs, palette);
            if synth.delegated_to_fallback > 0 && manifest.entries.circulation_fallback_glb.is_none() {
                warnings.push(format!("{} irregular stair(s) have no circulation_fallback_glb", synth.delegated_to_fallback));
            }
            let mut merged_features = synth.features;
            let dropped = append_fallback_features(&mut merged_features, std::mem::take(&mut features), &mut chunks);
            if dropped > 0 {
                warnings.push(format!("{dropped} circulation_fallback_glb feature(s) exceed the feature id range"));
            }
            chunks.splice(0..0, synth.chunks);
            features = merged_features;
            source = CirculationSource::ParametricSpec;
        }
        Ok(Some(Circulation3dDecoded { chunks, features, source, warnings }))
    }

    /// Single-pass Stage 2 decode for the context meshes: per-floor railway
    /// tracks (`3d/context.glb`), extruded LOD1 surrounding buildings from
    /// `context/plan.geojson`, and the background streetscape
    /// (`3d/context_ground.glb`). `None` when the package has none of them.
    pub fn decode_context_3d(pkg: &LoadedPackage, floors: &[FloorAsset], palette: &Palette) -> Result<Option<Context3dDecoded>, SceneError> {
        let entries = &pkg.manifest().entries;
        if entries.context_glb.is_none() && entries.context_ground_glb.is_none() && pkg.context_plan_path().is_none() {
            return Ok(None);
        }
        let mut warnings = Vec::new();
        let mut decode = |path: &str| -> Result<Option<DecodedGlb>, SceneError> {
            let Ok(slice) = pkg.glb(path) else {
                warnings.push(format!("mesh not available: {path}"));
                return Ok(None);
            };
            decode_glb(path, &slice.bytes[..slice.declared_len as usize], &DecodeOptions { banding: Banding::None, collect_pick: false, palette }).map(Some)
        };
        let tracks = match entries.context_glb.as_deref() {
            Some(path) => decode(path)?,
            None => None,
        };
        let extruded = build_station_buildings(pkg);
        let buildings = extruded.neighbors;
        let host_buildings = extruded.hosts;
        let host_building_meta = extruded.host_meta;
        let label_roof_y = extruded.label_roof_y;
        let ground = match entries.context_ground_glb.as_deref() {
            Some(path) => decode(path)?.map_or_else(Vec::new, |glb| ground_chunks(pkg, glb.parts)),
            None => Vec::new(),
        };
        if entries.context_glb.is_none() && entries.context_ground_glb.is_none() && buildings.is_empty() && host_buildings.is_empty() {
            return Ok(None);
        }
        let mut out = Vec::new();
        for (part, bounds) in tracks.map_or_else(Vec::new, |glb| drawn_parts(glb.parts, floors).collect()) {
            let by_ordinal = part.tag.floor_ordinal.and_then(|o| floors.iter().position(|f| f.ordinal == o));
            let target = by_ordinal.unwrap_or_else(|| {
                warnings.push("context node has no matching floor ordinal; attached by elevation".to_owned());
                floors.iter().rposition(|f| f.y <= bounds.center().y + 1.0).unwrap_or(0)
            });
            out.push((target, part.chunks, bounds));
        }
        Ok(Some(Context3dDecoded { parts: out, buildings, host_buildings, host_building_meta, ground, label_roof_y, warnings }))
    }

    /// Stage 2 decode for instanced props (`instances.json` + `context/props.json`).
    pub fn decode_props_3d(pkg: &LoadedPackage, floors: &[FloorAsset], palette: &Palette) -> Result<Option<Props3dDecoded>, SceneError> {
        let manifest = pkg.manifest();
        let (catalog, instances) = match manifest.entries.prop_instances.as_deref() {
            Some(path) => {
                let Some(version) = manifest.asset_catalog_version.as_deref() else {
                    return Err(SceneError::schema("manifest.json", "asset_catalog_version: required when entries.prop_instances is present"));
                };
                if version != CATALOG_VERSION {
                    return Err(SceneError::UnsupportedCatalog { entry: "manifest.json".to_owned(), version: version.to_owned() });
                }
                let floor_refs = floor_refs_of(floors);
                let instances = PropInstances::parse(path, &pkg.read_text_entry(path)?, &floor_refs, Some(version))?;
                (Some(PropCatalog::stanavi_v1(palette)), instances)
            }
            None => (None, PropInstances::default()),
        };
        let mut warnings = Vec::new();
        let (outdoor_props, outdoor_catalog) = load_outdoor_props(pkg, floors, &mut warnings);
        if catalog.is_none() && outdoor_catalog.is_none() && warnings.is_empty() {
            return Ok(None);
        }
        Ok(Some(Props3dDecoded { catalog, instances, outdoor_catalog, outdoor_props, warnings }))
    }

    /// Recomputes `self.bounds` from 3D meshes when every storey has loaded its
    /// 3D geometry (matching `SceneAssets::from_package` exactly), otherwise
    /// unioning loaded meshes with the remaining storeys' Stage 0/1 bounds.
    fn recompute_bounds(&mut self) {
        let mut bounds = Aabb::EMPTY;
        for (i, m) in self.meshes.iter().enumerate() {
            let idx = i as u32;
            if !m.decoration && !self.ground_meshes.contains(&idx) && !self.building_meshes.contains(&idx) && !self.host_building_meshes.contains(&idx) {
                bounds.union(&m.bounds);
            }
        }
        for f in &self.floors {
            if f.meshes.is_empty() && !f.bounds.is_empty() {
                bounds.union(&f.bounds);
            }
        }
        if !bounds.is_empty() {
            self.bounds = bounds;
        }
    }

    /// Installs a Stage 2 floor's metadata (geometry already uploaded & released)
    /// into `self`, returning the `Range<u32>` in [`Self::meshes`] assigned to it.
    pub fn apply_floor_3d(&mut self, mut decoded: Floor3dDecoded, pkg: &LoadedPackage) -> Range<u32> {
        let floor = decoded.floor;
        decoded.release_geometry();
        let start = self.meshes.len() as u32;
        for chunk in decoded.chunks {
            self.meshes.push(chunk);
        }
        let range = start..self.meshes.len() as u32;
        if let Some(f) = self.floors.get_mut(floor) {
            f.meshes = range.clone();
            f.features = decoded.features;
            f.slab = decoded.slab;
            if decoded.slab_hull.is_valid() {
                f.slab_hull = decoded.slab_hull;
            }
            if !decoded.bounds.is_empty() {
                f.bounds = decoded.bounds;
                f.slab_bounds = decoded.bounds;
            }
        }
        self.recompute_bounds();
        self.pick.set_floor_mesh3d(floor, decoded.pick);
        self.relink_floor_units(floor, pkg);
        self.refresh_floor_label(floor);
        range
    }

    /// Installs Stage 2 circulation metadata into `self`, returning its range in [`Self::meshes`].
    pub fn apply_circulation_3d(&mut self, mut decoded: Circulation3dDecoded) -> Range<u32> {
        decoded.release_geometry();
        self.warnings.extend(decoded.warnings);
        let start = self.meshes.len() as u32;
        for chunk in decoded.chunks {
            self.meshes.push(chunk);
        }
        let range = start..self.meshes.len() as u32;
        self.circulation = range.clone();
        self.circulation_features = decoded.features;
        self.circulation_source = decoded.source;
        self.circulation_3d_ready = true;
        self.recompute_bounds();
        range
    }

    /// Installs Stage 2 context metadata into `self`, returning its range in [`Self::meshes`].
    pub fn apply_context_3d(&mut self, mut decoded: Context3dDecoded) -> Range<u32> {
        decoded.release_geometry();
        self.warnings.extend(decoded.warnings);
        let start = self.meshes.len() as u32;
        for (target, chunks, _) in decoded.parts {
            for chunk in chunks {
                let idx = self.meshes.len() as u32;
                if let Some(floor) = self.floors.get_mut(target) {
                    floor.context.push(idx);
                    floor.bounds.union(&chunk.bounds);
                }
                self.meshes.push(chunk);
            }
        }
        self.context_meshes = start..self.meshes.len() as u32;
        let mut outdoor_bounds = Aabb::EMPTY;
        let buildings_start = self.meshes.len() as u32;
        for chunk in decoded.buildings {
            outdoor_bounds.union(&chunk.bounds);
            self.meshes.push(chunk);
        }
        self.building_meshes = buildings_start..self.meshes.len() as u32;
        let host_start = self.meshes.len() as u32;
        for chunk in decoded.host_buildings {
            self.meshes.push(chunk);
        }
        self.host_building_meshes = host_start..self.meshes.len() as u32;
        self.host_building_meta = decoded.host_building_meta;
        let ground_start = self.meshes.len() as u32;
        for chunk in decoded.ground {
            outdoor_bounds.union(&chunk.bounds);
            self.meshes.push(chunk);
        }
        self.ground_meshes = ground_start..self.meshes.len() as u32;
        self.outdoor_bounds = outdoor_bounds;
        apply_building_label_roofs(&mut self.labels, &decoded.label_roof_y);
        self.recompute_bounds();
        start..self.meshes.len() as u32
    }

    /// Installs Stage 2 instanced props into `self`.
    pub fn apply_props_3d(&mut self, decoded: Props3dDecoded) {
        self.prop_catalog = decoded.catalog;
        self.props = decoded.instances;
        self.outdoor_prop_catalog = decoded.outdoor_catalog;
        self.outdoor_props = decoded.outdoor_props;
        self.warnings.extend(decoded.warnings);
    }

    /// Decodes a package's 3D content. Missing meshes degrade to warnings;
    /// malformed ones are errors.
    pub fn from_package(pkg: &LoadedPackage, options: &SceneOptions) -> Result<Self, SceneError> {
        let levels = pkg.levels();
        let manifest = pkg.manifest();
        let palette = &options.palette;
        let mut warnings = Vec::new();
        let (mut floors, floor_refs, jobs) = plan(pkg);

        let weights: Vec<usize> = jobs.iter().map(|job| job.weight(pkg)).collect();
        let mut decoded: Vec<Option<Decoded>> = jobs.iter().map(|_| None).collect();
        let mut failed = None;
        stream_jobs(
            &weights,
            options.parallel,
            |i| {
                let mut done = decode_job(pkg, &jobs[i], &floor_refs, palette, true, options.pick_index)?;
                if !options.keep_geometry {
                    done.release_geometry();
                }
                Ok(done)
            },
            |i, done| match done {
                Ok(done) => {
                    decoded[i] = Some(done);
                    ControlFlow::Continue(())
                }
                // No other job starts: the package is refused whatever they decode to.
                Err(error) => {
                    failed = Some(error);
                    ControlFlow::Break(())
                }
            },
        );
        if let Some(error) = failed {
            return Err(error);
        }
        // Strict serialization: build 2D plans AFTER 3D GLB decode finishes so
        // plan scans and 3D decode buffers never overlap in peak memory.
        let plans = if options.plans {
            PlanSet::from_package(pkg, &floors).unwrap_or_else(|error| {
                warnings.push(format!("no 2D plan: {error}"));
                PlanSet::default()
            })
        } else {
            PlanSet::default()
        };

        let mut meshes: Vec<MeshChunk> = Vec::new();
        let mut pick_parts: Vec<Vec<PickPart>> = vec![Vec::new(); floors.len()];
        let mut circulation = None;
        let mut context_parts = Vec::new();
        let mut ground = Vec::new();
        let mut buildings = ExtrudedBuildings::default();
        for (i, done) in decoded.into_iter().enumerate() {
            match done.expect("every job ran") {
                Decoded::Missing(path) => warnings.push(format!("mesh not available: {path}")),
                Decoded::Floor { chunks, features, pick, slab, slab_hull } => {
                    let floor = &mut floors[i];
                    let start = meshes.len() as u32;
                    for chunk in chunks {
                        if !chunk.decoration {
                            floor.bounds.union(&chunk.bounds);
                        }
                        meshes.push(chunk);
                    }
                    // The context below widens `bounds` with tracks; the slab keeps the storey's own.
                    floor.slab_bounds = floor.bounds;
                    floor.meshes = start..meshes.len() as u32;
                    floor.features = features;
                    floor.slab = slab;
                    floor.slab_hull = slab_hull;
                    pick_parts[i] = pick;
                }
                Decoded::Context(parts) => context_parts = parts,
                Decoded::Ground(chunks) => ground = chunks,
                Decoded::Buildings(chunks) => buildings = chunks,
                Decoded::Circulation(c) => {
                    if let Some(path) = &c.missing {
                        warnings.push(format!("mesh not available: {path}"));
                    }
                    circulation = Some(c);
                }
            }
        }

        // Context nodes carry the ordinal of the floor whose tracks they are.
        let context_start = meshes.len() as u32;
        let mut context_parts: Vec<(MeshPart, Aabb)> = drawn_parts(context_parts, &floors).collect();
        for (part, bounds) in &mut context_parts {
            let by_ordinal = part.tag.floor_ordinal.and_then(|o| floors.iter().position(|f| f.ordinal == o));
            let target = by_ordinal.unwrap_or_else(|| {
                warnings.push("context node has no matching floor ordinal; attached by elevation".to_owned());
                floors.iter().rposition(|f| f.y <= bounds.center().y + 1.0).unwrap_or(0)
            });
            for chunk in std::mem::take(&mut part.chunks) {
                floors[target].context.push(meshes.len() as u32);
                floors[target].bounds.union(&chunk.bounds);
                meshes.push(chunk);
            }
        }
        let context_meshes = context_start..meshes.len() as u32;

        let (circulation_chunks, circulation_features, circulation_source) = match circulation {
            Some(c) => {
                if c.delegated > 0 && manifest.entries.circulation_fallback_glb.is_none() {
                    warnings.push(format!("{} irregular stair(s) have no circulation_fallback_glb", c.delegated));
                }
                if c.dropped > 0 {
                    warnings.push(format!("{} circulation_fallback_glb feature(s) exceed the feature id range", c.dropped));
                }
                (c.chunks, c.features, c.source)
            }
            None => (Vec::new(), FeatureTable::default(), CirculationSource::None),
        };
        let circulation = meshes.len() as u32..(meshes.len() + circulation_chunks.len()) as u32;
        meshes.extend(circulation_chunks);

        let connector_views = ConnectorViews::from_package(pkg, &mut warnings)?;
        let (props, prop_catalog) = match manifest.entries.prop_instances.as_deref() {
            Some(path) => {
                // The manifest names the app-bundled catalog the placements are drawn from.
                let Some(version) = manifest.asset_catalog_version.as_deref() else {
                    return Err(SceneError::schema("manifest.json", "asset_catalog_version: required when entries.prop_instances is present"));
                };
                if version != CATALOG_VERSION {
                    return Err(SceneError::UnsupportedCatalog { entry: "manifest.json".to_owned(), version: version.to_owned() });
                }
                let props = PropInstances::parse(path, &pkg.read_text_entry(path)?, &floor_refs, Some(version))?;
                (props, Some(PropCatalog::stanavi_v1(palette)))
            }
            None => (PropInstances::default(), None),
        };

        let (outdoor_props, outdoor_prop_catalog) = load_outdoor_props(pkg, &floors, &mut warnings);

        // The streetscape and surrounding/host buildings stay out of station bounds: framing fits the station, not the city around it.
        let mut bounds = Aabb::EMPTY;
        meshes.iter().filter(|m| !m.decoration).for_each(|m| bounds.union(&m.bounds));
        let mut outdoor_bounds = Aabb::EMPTY;
        buildings.neighbors.iter().chain(&ground).for_each(|m| outdoor_bounds.union(&m.bounds));
        let label_roof_y = buildings.label_roof_y;
        let building_meshes = meshes.len() as u32..(meshes.len() + buildings.neighbors.len()) as u32;
        meshes.extend(buildings.neighbors);
        let host_building_meshes = meshes.len() as u32..(meshes.len() + buildings.hosts.len()) as u32;
        meshes.extend(buildings.hosts);
        let host_building_meta = buildings.host_meta;
        let ground_meshes = meshes.len() as u32..(meshes.len() + ground.len()) as u32;
        meshes.extend(ground);

        // Label sources: POIs on storeys that have a mesh, and one tag per storey.
        let floor_of_level = |level: LevelIdx| floors.iter().position(|f| f.group == levels.get(level).group);
        let mut labels: Vec<LabelSource> = Vec::new();
        let mut label_em_widths: Vec<f32> = Vec::new();
        for (i, poi) in pkg.pois().all().iter().enumerate().filter(|(_, poi)| !poi.hidden) {
            let Some(floor) = floor_of_level(poi.level) else { continue };
            labels.push(LabelSource {
                kind: LabelKind::Poi(i as u32),
                position: Vec3::from_enu(poi.label_xyz()),
                floor,
                tier: tier_of(poi.category),
                priority: poi.priority,
            });
            let cells = capped_em_width(poi.name.ja(), FULL_LABEL_MAX_CELLS).max(capped_em_width(poi.name.en(), FULL_LABEL_MAX_CELLS));
            label_em_widths.push(cells);
        }
        for (i, floor) in floors.iter().enumerate() {
            if !floor.bounds.is_empty() {
                // South-west corner of the slab: clear of the massing in the three-quarter view.
                labels.push(LabelSource {
                    kind: LabelKind::Floor(i),
                    position: vec3(floor.bounds.min.x, floor.y, floor.bounds.max.z),
                    floor: i,
                    tier: 0,
                    priority: 1.0e6,
                });
                label_em_widths.push(capped_em_width(&floor.short_name, FULL_LABEL_MAX_CELLS));
            }
        }
        push_building_labels(pkg, &floors, &mut labels, &mut label_em_widths);
        apply_building_label_roofs(&mut labels, &label_roof_y);

        // A tap on a unit resolves to the most prominent visible POI that names it.
        let mut unit_pois: HashMap<(usize, u32), PoiIdx> = HashMap::new();
        let all_pois = pkg.pois().all();
        let poi_units = link_units(all_pois.iter().map(|poi| poi.unit_id.as_deref()), &floors);
        for (i, poi) in all_pois.iter().enumerate().filter(|(_, poi)| !poi.hidden) {
            let Some(unit) = poi_units[i] else { continue };
            let holder = unit_pois.entry(unit).or_insert(i as PoiIdx);
            if poi.priority > all_pois[*holder as usize].priority {
                *holder = i as PoiIdx;
            }
        }
        let poi_ids = all_pois.iter().map(|poi| poi.id.clone()).collect();

        Ok(Self {
            meshes,
            floors,
            context_meshes,
            ground_meshes,
            building_meshes,
            host_building_meshes,
            host_building_meta,
            outdoor_bounds,
            circulation,
            circulation_features,
            circulation_source,
            circulation_3d_ready: true,
            circulation_spec: None,
            connector_views,
            prop_catalog,
            props,
            outdoor_prop_catalog,
            outdoor_props,
            pick: if options.pick_index { PickIndex::from_parts(pick_parts) } else { PickIndex::default() },
            labels,
            label_em_widths,
            poi_ids,
            unit_pois,
            poi_units,
            bounds,
            palette: options.palette,
            plans,
            warnings,
        })
    }

    /// Decodes the package's meshes again and hands them to `sink` a job at
    /// a time — one floor, the context, the circulation — as the index in
    /// [`meshes`](Self::meshes) of the job's first chunk and its chunks,
    /// whole. For assets built without their geometry
    /// ([`SceneOptions::keep_geometry`]), from the package they were built
    /// from. Each job's chunks are dropped once `sink` returns them, and on
    /// the parallel path no more is decoded at once than
    /// [`DECODE_BUDGET_BYTES`] allows, so a backend that uploads as they
    /// come holds about one floor of geometry at a time.
    ///
    /// The chunks are byte for byte the ones the assets were built from. A
    /// package that decodes to other chunk sizes than the assets record is
    /// an error, and nothing more reaches `sink` after it. A `sink` that
    /// breaks stops the decode: no job starts after it, and it returns `Ok`.
    pub fn decode_geometry(&self, pkg: &LoadedPackage, parallel: bool, mut sink: impl FnMut(u32, Vec<MeshChunk>) -> ControlFlow<()>) -> Result<(), SceneError> {
        let (floors, floor_refs, jobs) = plan(pkg);
        let weights: Vec<usize> = jobs.iter().map(|job| job.weight(pkg)).collect();
        let mut failed = None;
        let empty = 0..0;
        let all_buildings = self.building_meshes.start..self.host_building_meshes.end;
        stream_jobs(
            &weights,
            parallel,
            |i| decode_job(pkg, &jobs[i], &floor_refs, &self.palette, false, false),
            |i, done| {
                let (path, range, chunks) = match done {
                    Ok(Decoded::Floor { chunks, .. }) => (jobs[i].path(), self.floors.get(i).map_or(&empty, |f| &f.meshes), chunks),
                    Ok(Decoded::Context(parts)) => {
                        (jobs[i].path(), &self.context_meshes, drawn_parts(parts, &floors).flat_map(|(part, _)| part.chunks).collect())
                    }
                    Ok(Decoded::Circulation(c)) => (jobs[i].path(), &self.circulation, c.chunks),
                    Ok(Decoded::Ground(chunks)) => (jobs[i].path(), &self.ground_meshes, chunks),
                    Ok(Decoded::Buildings(mut ext)) => {
                        ext.neighbors.extend(ext.hosts);
                        (jobs[i].path(), &all_buildings, ext.neighbors)
                    }
                    Ok(Decoded::Missing(path)) => (path, &empty, Vec::new()),
                    Err(error) => {
                        failed = Some(error);
                        return ControlFlow::Break(());
                    }
                };
                let recorded = &self.meshes[range.start as usize..range.end as usize];
                let same = |a: &MeshChunk, b: &MeshChunk| (a.vertex_count(), a.index_count()) == (b.vertex_count(), b.index_count());
                if chunks.len() != recorded.len() || !chunks.iter().zip(recorded).all(|(a, b)| same(a, b)) {
                    failed = Some(SceneError::glb(&path, "decodes to other meshes than when the scene was built"));
                    return ControlFlow::Break(());
                }
                if chunks.is_empty() {
                    return ControlFlow::Continue(());
                }
                sink(range.start, chunks)
            },
        );
        failed.map_or(Ok(()), Err)
    }

    pub fn mesh_stats(&self) -> MeshStats {
        MeshStats::of(&self.meshes)
    }

    /// The street-level storey: ordinal `0`, else the lowest above ground (an
    /// elevated-only station). The background maps sit at its level.
    pub fn street_floor(&self) -> Option<usize> {
        street_floor(self.floors.iter().map(|f| f.ordinal))
    }

    /// Horizontal radial distance-haze extents `(haze_box, haze_outer_half)` for
    /// outdoor context (`context_ground`, rising buildings, railway tracks).
    ///
    /// - `haze_box = [center_x, center_z, inner_hx, inner_hz]`: station indoor
    ///   footprint covered with `haze == 0.0`.
    /// - `haze_outer_half = [outer_hx, outer_hz]`: outdoor ground/building extent
    ///   where haze reaches `1.0`, or `[0.0, 0.0]` when no outdoor context exists.
    pub fn outdoor_haze_extents(&self) -> ([f32; 4], [f32; 2]) {
        if self.outdoor_bounds.is_empty() {
            return ([0.0; 4], [0.0; 2]);
        }
        let mut station = Aabb::EMPTY;
        for f in &self.floors {
            let sb = f.slab_bounds();
            if !sb.is_empty() {
                station.union(&sb);
            }
        }
        if station.is_empty() {
            station = self.bounds;
        }
        if station.is_empty() {
            return ([0.0; 4], [0.0; 2]);
        }
        let mut outer = self.outdoor_bounds;
        outer.union(&station);
        let cx = 0.5 * (outer.min.x + outer.max.x);
        let cz = 0.5 * (outer.min.z + outer.max.z);
        let outer_hx = (0.5 * (outer.max.x - outer.min.x)).max(1.0);
        let outer_hz = (0.5 * (outer.max.z - outer.min.z)).max(1.0);
        let inner_hx = (station.max.x - cx).abs().max((station.min.x - cx).abs()).min((outer_hx - 1.0).max(0.0));
        let inner_hz = (station.max.z - cz).abs().max((station.min.z - cz).abs()).min((outer_hz - 1.0).max(0.0));
        ([cx, cz, inner_hx, inner_hz], [outer_hx, outer_hz])
    }

    /// Index of the storey whose slab is at world `y`.
    pub fn floor_at(&self, y: f32) -> Option<usize> {
        self.floors.iter().position(|f| (f.y - y).abs() <= LEVEL_EPS)
    }

    /// Index of the storey a level renders on.
    pub fn floor_of_level(&self, level: LevelIdx) -> Option<usize> {
        self.floors.iter().position(|f| f.levels.contains(&level))
    }

    /// Finds a unit by its stable id across all floors: `(floor, feature)`.
    pub fn find_unit(&self, unit_id: &str) -> Option<(usize, u32)> {
        self.floors.iter().enumerate().find_map(|(i, f)| f.features.find(unit_id).map(|feature| (i, feature)))
    }

    /// Indexed cutaway connector views (authored `3d/connector_views.json` or graph fallback).
    pub fn connector_views(&self) -> &ConnectorViews {
        &self.connector_views
    }
}

/// Index of the street-level ordinal among `ordinals`: `0`, else the lowest
/// above ground. Basement-only stations have none.
pub fn street_floor(ordinals: impl Iterator<Item = i32> + Clone) -> Option<usize> {
    let lowest_above = ordinals.clone().enumerate().filter(|&(_, o)| o > 0).min_by_key(|&(_, o)| o).map(|(i, _)| i);
    ordinals.clone().position(|o| o == 0).or(lowest_above)
}

/// Maximum em-width cells budgeted for a building name label (building names are not truncated).
const BUILDING_LABEL_MAX_CELLS: f32 = 18.0;
/// Extra em-width cells reserved when a building label carries a logo + gap to its left.
const BUILDING_LOGO_EM_CELLS: f32 = 2.0;

/// One label source per building name of `entries.context_labels`, after the
/// POIs and floor tags: lifted onto the roof (the ground when the height is
/// unknown), and held back to the far overview when it stands over a storey
/// of the station, so it never sits on the floor plan being read.
fn push_building_labels(pkg: &LoadedPackage, floors: &[FloorAsset], labels: &mut Vec<LabelSource>, em_widths: &mut Vec<f32>) {
    for (i, label) in pkg.building_labels().iter().enumerate() {
        let [east, north] = label.xy;
        let position = vec3(east, label.height_m.unwrap_or(0.0), -north);
        let over_station = floors.iter().any(|f| {
            let sb = f.slab_bounds();
            !sb.is_empty() && (sb.min.x..=sb.max.x).contains(&position.x) && (sb.min.z..=sb.max.z).contains(&position.z)
        });
        labels.push(LabelSource {
            kind: LabelKind::Building(i as u32),
            position,
            floor: 0,
            tier: if over_station { TIER_CONTEXT_OVER_STATION } else { TIER_CONTEXT },
            priority: label.priority,
        });
        let logo_cells = if label.logo.is_some() { BUILDING_LOGO_EM_CELLS } else { 0.0 };
        em_widths
            .push(capped_em_width(label.name(true), BUILDING_LABEL_MAX_CELLS).max(capped_em_width(label.name(false), BUILDING_LABEL_MAX_CELLS)) + logo_cells);
    }
}

/// Snaps heighted building label anchors onto their exact extruded roof elevation (`base_y + height_m`).
fn apply_building_label_roofs(labels: &mut [LabelSource], roofs: &[Option<f32>]) {
    if roofs.is_empty() {
        return;
    }
    for label in labels {
        if let LabelKind::Building(idx) = label.kind {
            if let Some(&Some(roof_y)) = roofs.get(idx as usize) {
                label.position.y = roof_y;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    #[test]
    fn the_street_is_ordinal_zero_else_the_lowest_storey_above_ground() {
        let street = |ordinals: &[i32]| street_floor(ordinals.iter().copied());
        assert_eq!(street(&[-1, 0, 1, 2]), Some(1));
        assert_eq!(street(&[3, 2, 1]), Some(2), "elevated only");
        assert_eq!(street(&[-2, -1]), None, "underground only");
        assert_eq!(street(&[]), None);
    }

    fn floor(ids: &[&str]) -> FloorAsset {
        FloorAsset {
            group: 0,
            level: 0,
            levels: Vec::new(),
            short_name: String::new(),
            buildings: Vec::new(),
            ordinal: 0,
            y: 0.0,
            meshes: 0..0,
            context: Vec::new(),
            features: FeatureTable { ids: ids.iter().map(|&id| id.into()).collect(), kinds: vec![Default::default(); ids.len()] },
            bounds: Aabb::EMPTY,
            slab_bounds: Aabb::EMPTY,
            slab: SlabMask::default(),
            slab_hull: SlabHull::EMPTY,
        }
    }

    /// Runs `work` on its own thread: `None` if it has not returned within
    /// ten seconds (it hangs), else how it returned.
    #[cfg(not(target_arch = "wasm32"))]
    fn returns<R: Send + 'static>(work: impl FnOnce() -> R + Send + 'static) -> Option<std::thread::Result<R>> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)));
        });
        rx.recv_timeout(std::time::Duration::from_secs(10)).ok()
    }

    /// `n` jobs of `budget` weight each on four workers: one runs at a time
    /// while the other workers wait for room. Returns how many jobs started.
    #[cfg(not(target_arch = "wasm32"))]
    fn at_the_budget(
        n: usize,
        job: impl Fn(usize) -> usize + Send + Sync + 'static,
        take: impl FnMut(usize, usize) -> ControlFlow<()> + Send + 'static,
    ) -> Option<std::thread::Result<usize>> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        returns(move || {
            let started = AtomicUsize::new(0);
            let weights = vec![100; n];
            let order: Vec<usize> = (0..n).collect();
            stream_parallel(
                &order,
                &weights,
                4,
                100,
                |i| {
                    started.fetch_add(1, Ordering::Relaxed);
                    job(i)
                },
                take,
            );
            started.into_inner()
        })
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn a_panic_in_take_reaches_the_caller_instead_of_hanging_the_workers() {
        let outcome = at_the_budget(8, |i| i, |_, _| panic!("the sink failed"));
        assert!(matches!(outcome, Some(Err(_))), "stream_parallel hung or swallowed the panic: {outcome:?}");
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn a_panicking_job_reaches_the_caller_and_no_other_job_starts() {
        // Job 0 runs first and alone; the others wait for its room.
        let job = |i: usize| if i == 0 { panic!("the decode failed") } else { i };
        assert!(matches!(at_the_budget(8, job, |_, _| ControlFlow::Continue(())), Some(Err(_))));
        // Its sibling: the jobs that did start, against all eight.
        let started = Arc::new(Mutex::new(Vec::new()));
        let seen = started.clone();
        let job = move |i: usize| {
            seen.lock().unwrap().push(i);
            if i == 0 {
                panic!("the decode failed")
            }
            i
        };
        let _ = at_the_budget(8, job, |_, _| ControlFlow::Continue(()));
        assert_eq!(*started.lock().unwrap(), [0]);
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn take_breaking_stops_the_pool() {
        let mut taken = 0;
        let outcome = at_the_budget(
            8,
            |i| i,
            move |_, _| {
                taken += 1;
                if taken == 2 {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            },
        );
        assert_eq!(outcome.map(Result::unwrap), Some(2));
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn a_job_heavier_than_the_whole_budget_still_runs() {
        let outcome = returns(|| {
            let weights = [300, 1, 200, 50];
            let mut order: Vec<usize> = (0..weights.len()).collect();
            knz_core::sort::shell_sort_by(&mut order, |&a, &b| weights[b].cmp(&weights[a]).then(a.cmp(&b)));
            let mut taken = Vec::new();
            stream_parallel(
                &order,
                &weights,
                4,
                100,
                |i| i * 10,
                |i, value| {
                    taken.push((i, value));
                    ControlFlow::Continue(())
                },
            );
            taken.sort_unstable();
            taken
        });
        assert_eq!(outcome.map(Result::unwrap), Some(vec![(0, 0), (1, 10), (2, 20), (3, 30)]));
    }

    #[test]
    fn a_unit_id_on_several_floors_links_to_the_lowest_and_its_first_feature() {
        let floors = [floor(&["a", "dup", "dup"]), floor(&["dup", "b"]), floor(&["b", "c", "c"])];
        let assets = SceneAssets { floors: floors.to_vec(), ..SceneAssets::default() };
        let asked = [Some("dup"), Some("b"), Some("c"), None, Some("missing"), Some("dup"), Some("a")];
        let linked = link_units(asked.iter().copied(), &floors);
        assert_eq!(linked, [Some((0, 1)), Some((1, 1)), Some((2, 1)), None, None, Some((0, 1)), Some((0, 0))]);
        // The same answer as the linear search a tap makes.
        for (id, unit) in asked.iter().zip(&linked) {
            assert_eq!(id.and_then(|id| assets.find_unit(id)), *unit, "{id:?}");
        }
    }

    #[test]
    fn relink_floor_units_removes_stale_upper_floor_unit_poi_entry() {
        let pkg = knz_core::LoadedPackage::from_vec(
            crate::testkit::synthetic_station(&crate::testkit::StationOptions::v1_2()).build(),
            &knz_core::OpenOptions::default(),
        )
        .expect("package");
        let (poi_idx, unit_id) = pkg
            .pois()
            .all()
            .iter()
            .enumerate()
            .find_map(|(i, p)| (!p.hidden).then(|| p.unit_id.as_deref().map(|u| (i as PoiIdx, u.to_owned()))).flatten())
            .expect("visible POI with unit_id");
        let mut assets = SceneAssets { floors: vec![floor(&[]), floor(&[&unit_id])], ..SceneAssets::default() };
        assets.relink_floor_units(1, &pkg);
        assert_eq!(assets.poi_units[poi_idx as usize], Some((1, 0)));
        assert_eq!(assets.unit_pois.get(&(1, 0)), Some(&poi_idx));

        // Now lower floor 0 arrives with the same unit_id: POI moves to floor 0 and stale (1, 0) is removed.
        assets.floors[0] = floor(&[&unit_id]);
        assets.relink_floor_units(0, &pkg);
        assert_eq!(assets.poi_units[poi_idx as usize], Some((0, 0)));
        assert_eq!(assets.unit_pois.get(&(0, 0)), Some(&poi_idx));
        assert!(!assets.unit_pois.contains_key(&(1, 0)), "stale upper-floor unit_pois entry must be removed");
    }
}
