//! Package → immutable [`SceneAssets`].
//!
//! Everything a backend uploads once per station: `IDX16` mesh chunks for the
//! floors, the per-floor context (railway tracks), the circulation (parametric
//! in v1.2, baked GLB in v1.0 / v1.1), the prop batches, plus the CPU-side
//! pick index and label sources. Built once on a background queue, then shared
//! behind an `Arc` by the [`Scene`](crate::scene::Scene) state machine.

use std::collections::HashMap;
use std::ops::Range;

use knz_core::package::levels::{GroupIdx, LevelIdx};
use knz_core::package::poi::PoiIdx;
use knz_core::package::LoadedPackage;

use crate::circulation::{synthesize, CirculationSpec};
use crate::error::SceneError;
use crate::glb::{decode_glb, Banding, DecodeOptions, DecodedGlb, FeatureTable, FloorRef, PickSoup};
use crate::labels::{tier_of, LabelKind, LabelSource, SlabMask};
use crate::math::{vec3, Aabb, Vec3};
use crate::mesh::{Layer, MeshChunk, MeshStats, LEVEL_EPS, NO_FEATURE};
use crate::palette::Palette;
use crate::pick::PickIndex;
use crate::props::{PropCatalog, PropInstances, CATALOG_VERSION};

#[derive(Debug, Clone, Copy)]
pub struct SceneOptions {
    pub palette: Palette,
    /// Build the CPU pick index (skip for render-only tools).
    pub pick_index: bool,
    /// Decode GLBs on several threads. Ignored on `wasm32`.
    pub parallel: bool,
}

impl Default for SceneOptions {
    fn default() -> Self {
        Self { palette: Palette::STA_NAVI, pick_index: true, parallel: true }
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
    /// Where the floor GLB's opaque geometry is solid in plan: what hides
    /// the labels of the storeys below while this one is on show.
    pub slab: SlabMask,
}

/// The plan footprint of a floor's opaque triangles. Glass does not hide a label.
fn slab_mask(chunks: &[MeshChunk]) -> SlabMask {
    let mut bounds = Aabb::EMPTY;
    chunks.iter().for_each(|c| bounds.union(&c.bounds));
    let mut mask = SlabMask::new(&bounds);
    for chunk in chunks {
        let world: Vec<Vec3> = (0..chunk.vertices.len()).map(|i| chunk.world_position(i)).collect();
        for group in chunk.groups.iter().filter(|g| g.layer == Layer::Opaque) {
            let indices = chunk.indices.get(group.start as usize..(group.start + group.count) as usize).unwrap_or(&[]);
            for t in indices.chunks_exact(3) {
                if let (Some(&a), Some(&b), Some(&c)) = (world.get(usize::from(t[0])), world.get(usize::from(t[1])), world.get(usize::from(t[2]))) {
                    mask.add_triangle(a, b, c);
                }
            }
        }
    }
    mask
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
    /// Banded circulation chunks, as a range of `meshes`.
    pub circulation: Range<u32>,
    pub circulation_features: FeatureTable,
    pub circulation_source: CirculationSource,
    pub prop_catalog: Option<PropCatalog>,
    pub props: PropInstances,
    pub pick: PickIndex,
    pub labels: Vec<LabelSource>,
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

/// Runs `job(0..count)`, on a small thread pool when `parallel` is set.
fn run_jobs<T: Send>(count: usize, parallel: bool, job: impl Fn(usize) -> T + Sync) -> Vec<T> {
    #[cfg(not(target_arch = "wasm32"))]
    if parallel && count > 1 {
        let workers = std::thread::available_parallelism().map_or(1, usize::from).min(count).min(8);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let mut slots: Vec<Option<T>> = (0..count).map(|_| None).collect();
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers)
                .map(|_| {
                    scope.spawn(|| {
                        let mut done = Vec::new();
                        loop {
                            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if i >= count {
                                break done;
                            }
                            done.push((i, job(i)));
                        }
                    })
                })
                .collect();
            for handle in handles {
                for (i, value) in handle.join().expect("decode worker panicked") {
                    slots[i] = Some(value);
                }
            }
        });
        return slots.into_iter().map(|s| s.expect("every job ran")).collect();
    }
    let _ = parallel;
    (0..count).map(job).collect()
}

enum Job<'a> {
    Floor(&'a str),
    Context(&'a str),
    Circulation(&'a str),
}

impl SceneAssets {
    /// Decodes a package's 3D content. Missing meshes degrade to warnings;
    /// malformed ones are errors.
    pub fn from_package(pkg: &LoadedPackage, options: &SceneOptions) -> Result<Self, SceneError> {
        let levels = pkg.levels();
        let manifest = pkg.manifest();
        let datum = manifest.anchor.elev_m;
        let palette = &options.palette;
        let mut warnings = Vec::new();

        // Storeys with a mesh, bottom-up.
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
                ordinal: levels.get(g.canonical_level).ordinal,
                y: (g.z_m - datum) as f32,
                meshes: 0..0,
                context: Vec::new(),
                features: FeatureTable::default(),
                bounds: Aabb::EMPTY,
                slab: SlabMask::default(),
            })
            .collect();
        floors.sort_by(|a, b| a.y.total_cmp(&b.y));
        let glb_paths: Vec<&str> = floors.iter().map(|f| levels.groups()[f.group as usize].glb_path.as_str()).collect();

        let mut floor_refs: Vec<FloorRef> = Vec::new();
        for f in &floors {
            if !floor_refs.iter().any(|r| (r.y - f.y).abs() <= LEVEL_EPS) {
                floor_refs.push(FloorRef { ordinal: f.ordinal, y: f.y });
            }
        }

        let mut jobs: Vec<Job<'_>> = glb_paths.iter().map(|p| Job::Floor(p)).collect();
        if let Some(path) = manifest.entries.context_glb.as_deref() {
            jobs.push(Job::Context(path));
        }
        // v1.2 readers fall back to the baked GLB only when there is no parametric spec.
        let spec_path = manifest.entries.circulation_spec.as_deref();
        match (spec_path, manifest.entries.circulation_glb.as_deref()) {
            (Some(_), _) => jobs.extend(manifest.entries.circulation_fallback_glb.as_deref().map(Job::Circulation)),
            (None, Some(path)) => jobs.push(Job::Circulation(path)),
            (None, None) => {}
        }

        let decoded: Vec<Result<Option<DecodedGlb>, SceneError>> = run_jobs(jobs.len(), options.parallel, |i| {
            let (path, decode) = match &jobs[i] {
                Job::Floor(path) => (*path, DecodeOptions { banding: Banding::None, collect_pick: options.pick_index, palette }),
                Job::Context(path) => (*path, DecodeOptions { banding: Banding::None, collect_pick: false, palette }),
                Job::Circulation(path) => (*path, DecodeOptions { banding: Banding::Circulation { floors: &floor_refs }, collect_pick: false, palette }),
            };
            match pkg.glb(path) {
                Ok(slice) => decode_glb(path, &slice.bytes[..slice.declared_len as usize], &decode).map(Some),
                // knz-core already reports the missing or compressed mesh as a package warning.
                Err(_) => Ok(None),
            }
        });

        let mut meshes: Vec<MeshChunk> = Vec::new();
        let mut pick_soups: Vec<Vec<PickSoup>> = vec![Vec::new(); floors.len()];
        let mut circulation_chunks: Vec<MeshChunk> = Vec::new();
        let mut circulation_features = FeatureTable::default();
        let mut circulation_source = CirculationSource::None;
        let mut context_parts = Vec::new();
        for (i, (job, result)) in jobs.iter().zip(decoded).enumerate() {
            let Some(glb) = result? else {
                let (Job::Floor(path) | Job::Context(path) | Job::Circulation(path)) = job;
                warnings.push(format!("mesh not available: {path}"));
                continue;
            };
            match job {
                Job::Floor(_) => {
                    let floor = &mut floors[i];
                    let start = meshes.len() as u32;
                    for part in glb.parts {
                        for chunk in part.chunks {
                            floor.bounds.union(&chunk.bounds);
                            meshes.push(chunk);
                        }
                    }
                    floor.meshes = start..meshes.len() as u32;
                    floor.features = glb.features;
                    pick_soups[i] = glb.pick;
                }
                Job::Context(_) => context_parts = glb.parts,
                Job::Circulation(_) => {
                    circulation_chunks.extend(glb.parts.into_iter().flat_map(|p| p.chunks));
                    circulation_features = glb.features;
                    circulation_source = CirculationSource::LegacyGlb;
                }
            }
        }

        // Slab footprints, from the floor GLBs alone: tracks and trains are not storeys.
        let slabs = run_jobs(floors.len(), options.parallel, |i| slab_mask(&meshes[floors[i].meshes.start as usize..floors[i].meshes.end as usize]));
        floors.iter_mut().zip(slabs).for_each(|(floor, slab)| floor.slab = slab);

        // Context nodes carry the ordinal of the floor whose tracks they are.
        for part in context_parts {
            let mut bounds = Aabb::EMPTY;
            part.chunks.iter().for_each(|c| bounds.union(&c.bounds));
            if bounds.is_empty() || floors.is_empty() {
                continue;
            }
            let by_ordinal = part.tag.floor_ordinal.and_then(|o| floors.iter().position(|f| f.ordinal == o));
            let target = by_ordinal.unwrap_or_else(|| {
                warnings.push("context node has no matching floor ordinal; attached by elevation".to_owned());
                floors.iter().rposition(|f| f.y <= bounds.center().y + 1.0).unwrap_or(0)
            });
            for chunk in part.chunks {
                floors[target].context.push(meshes.len() as u32);
                floors[target].bounds.union(&chunk.bounds);
                meshes.push(chunk);
            }
        }

        if let Some(path) = spec_path {
            let spec = CirculationSpec::parse(path, &pkg.read_text_entry(path)?)?;
            let synth = synthesize(&spec, &floor_refs, palette);
            if synth.delegated_to_fallback > 0 && manifest.entries.circulation_fallback_glb.is_none() {
                warnings.push(format!("{} irregular stair(s) have no circulation_fallback_glb", synth.delegated_to_fallback));
            }
            // The spec's features keep their ids; the fallback GLB's (decoded above) follow them.
            let mut features = synth.features;
            let dropped = append_fallback_features(&mut features, std::mem::take(&mut circulation_features), &mut circulation_chunks);
            if dropped > 0 {
                warnings.push(format!("{dropped} circulation_fallback_glb feature(s) exceed the feature id range"));
            }
            circulation_chunks.splice(0..0, synth.chunks);
            circulation_features = features;
            circulation_source = CirculationSource::ParametricSpec;
        }
        let circulation = meshes.len() as u32..(meshes.len() + circulation_chunks.len()) as u32;
        meshes.extend(circulation_chunks);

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

        let mut bounds = Aabb::EMPTY;
        meshes.iter().for_each(|m| bounds.union(&m.bounds));

        // Label sources: POIs on storeys that have a mesh, and one tag per storey.
        let floor_of_level = |level: LevelIdx| floors.iter().position(|f| f.group == levels.get(level).group);
        let mut labels: Vec<LabelSource> = pkg
            .pois()
            .all()
            .iter()
            .enumerate()
            .filter(|(_, poi)| !poi.hidden)
            .filter_map(|(i, poi)| {
                let floor = floor_of_level(poi.level)?;
                Some(LabelSource {
                    kind: LabelKind::Poi(i as u32),
                    position: Vec3::from_enu(poi.xyz),
                    floor,
                    tier: tier_of(poi.category),
                    priority: poi.priority,
                })
            })
            .collect();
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
            }
        }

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
            circulation,
            circulation_features,
            circulation_source,
            prop_catalog,
            props,
            pick: if options.pick_index { PickIndex::build(pick_soups) } else { PickIndex::default() },
            labels,
            poi_ids,
            unit_pois,
            poi_units,
            bounds,
            palette: options.palette,
            warnings,
        })
    }

    pub fn mesh_stats(&self) -> MeshStats {
        MeshStats::of(&self.meshes)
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floor(ids: &[&str]) -> FloorAsset {
        FloorAsset {
            group: 0,
            level: 0,
            levels: Vec::new(),
            short_name: String::new(),
            ordinal: 0,
            y: 0.0,
            meshes: 0..0,
            context: Vec::new(),
            features: FeatureTable { ids: ids.iter().map(|&id| id.into()).collect(), kinds: vec![Default::default(); ids.len()] },
            bounds: Aabb::EMPTY,
            slab: SlabMask::default(),
        }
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
}
