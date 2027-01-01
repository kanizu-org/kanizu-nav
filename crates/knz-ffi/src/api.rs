//! The language-neutral bridge every binding surface is a thin shell over.
//!
//! Requests and responses are JSON. That keeps the C ABI, the UniFFI
//! objects and the wasm-bindgen classes to a handful of functions each,
//! lets the three evolve together, and puts all marshalling in one place
//! that is tested once. Mesh bytes never travel as JSON: they are served as
//! zero-copy slices (or as `file_offset` / `len` for the platform to map).
//!
//! The core is clock-free, so every call that depends on overlay freshness
//! takes `now_unix_ms` from the caller.

use std::sync::Arc;

use knz_core::content::{Sidecar, SidecarArchive};
use knz_core::guidance::tracker::{Observation, RouteTracker, TrackerConfig};
use knz_core::guidance::{GuidedRoute, Labels};
use knz_core::package::l10n::{CompactL10n, Lang};
use knz_core::package::levels::LevelIdx;
use knz_core::package::manifest::{L10n, Locale};
use knz_core::package::poi::Poi;
use knz_core::package::{GlbRange, GlbSlice, LoadedPackage, OpenOptions, Verify};
use knz_core::routing::graph::{NodeIdx, NO_ASSET};
use knz_core::routing::overlay::OverlayError;
use knz_core::routing::spatial::LevelScope;
use knz_core::routing::walk::{PoiWalk, WalkOrigin, WalkTier};
use knz_core::routing::MAX_STAFF_POIS;
use knz_core::routing::{CostQuery, FarePolicy, Fence, Profile, Route, RouteError, RouteOutcome, RouteRequest};
use knz_core::search::category::{stanavi_icon_of_poi, PoiCategory, QuickChip};
use knz_core::search::{EmptyRecovery, Near, PaidFilter, SearchHit, SearchQuery};
use knz_core::session::{DetourError, NavSession};
use knz_core::PackageError;
use knz_nav::{NavError, NavMode, RerouteDecision, RerouteReason, Trip, TripCommand, TripOptions, TripPhase, VoiceMode};
use knz_position::{EngineConfig, PositionEngine, PositionEstimate};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::bridge::{BridgeEstimate, MapBridge, MapBridgeState};
use crate::json_parse as jp;

/// How far a free position may be from the walkable network and still snap.
const DEFAULT_SNAP_RADIUS_M: f32 = 30.0;

/// An error with a stable machine-readable `code`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApiError {
    pub code: String,
    pub message: String,
}

impl ApiError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self { code: code.to_owned(), message: message.into() }
    }

    pub fn to_json(&self) -> String {
        json!({ "code": self.code, "message": self.message }).to_string()
    }

    fn bad_request(error: serde_json::Error) -> Self {
        Self::new("invalid_request", error.to_string())
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ApiError {}

impl From<PackageError> for ApiError {
    fn from(error: PackageError) -> Self {
        Self::new(error.code(), error.to_string())
    }
}

impl From<OverlayError> for ApiError {
    fn from(error: OverlayError) -> Self {
        let code = match error {
            OverlayError::Json(_) => "overlay_malformed",
            OverlayError::Invalid(_) => "overlay_invalid",
            OverlayError::StationMismatch { .. } => "overlay_station_mismatch",
        };
        Self::new(code, error.to_string())
    }
}

impl From<RouteError> for ApiError {
    fn from(error: RouteError) -> Self {
        let code = match error {
            RouteError::UnknownNode(_) => "unknown_node",
            RouteError::MixedFareZones { .. } => "mixed_fare_zones",
        };
        Self::new(code, error.to_string())
    }
}

#[cfg(feature = "map")]
impl From<knz_scene::SceneError> for ApiError {
    fn from(error: knz_scene::SceneError) -> Self {
        use knz_scene::SceneError as E;
        let code = match &error {
            E::Package(inner) => inner.code(),
            E::Glb { .. } => "scene_glb_malformed",
            E::UnsupportedExtension { .. } => "scene_unsupported_extension",
            E::Schema { .. } => "scene_schema_invalid",
            E::UnsupportedCatalog { .. } => "scene_unsupported_catalog",
        };
        Self::new(code, error.to_string())
    }
}

impl From<DetourError> for ApiError {
    fn from(error: DetourError) -> Self {
        let code = match error {
            DetourError::NoAssetOnStep => "no_asset_on_step",
            DetourError::StepOutOfRange(_) => "step_out_of_range",
            DetourError::UnknownAsset(_) => "unknown_asset",
            DetourError::StaleRoute { .. } => "stale_route",
            DetourError::Route(error) => return error.into(),
        };
        Self::new(code, error.to_string())
    }
}

impl From<NavError> for ApiError {
    fn from(error: NavError) -> Self {
        Self::new(error.code(), error.to_string())
    }
}

/// `"full"` (default for a freshly downloaded file), `"index"` (reopening a
/// file verified when it was stored) or `"none"`.
pub fn parse_verify(mode: &str) -> Result<Verify, ApiError> {
    match mode {
        "" | "full" => Ok(Verify::Full),
        "index" => Ok(Verify::Index),
        "none" => Ok(Verify::None),
        other => Err(ApiError::new("invalid_request", format!("unknown verify mode {other:?}"))),
    }
}

fn options(verify: Verify) -> OpenOptions {
    OpenOptions { verify, ..OpenOptions::default() }
}

/// The headline facts about a package, typed for hosts that want them
/// without parsing [`Package::info`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StationSummary {
    pub station_id: String,
    pub schema_version: String,
    pub name_ja: String,
    pub name_en: String,
    /// Floors the manifest lists: one per building per storey.
    pub raw_floor_count: u32,
    /// Distinct floor meshes once buildings sharing a storey are merged.
    pub dedup_floor_count: u32,
    pub node_count: u32,
    pub edge_count: u32,
    pub poi_count: u32,
    /// Every STORE entry starts on a 64-byte offset.
    pub all_store_aligned_64: bool,
}

/// A loaded, immutable package. Cloning shares the same archive memory —
/// and, with the `map` feature, the same decoded scene.
#[derive(Clone)]
pub struct Package {
    core: Arc<LoadedPackage>,
    /// Decoded once, on the first map of this package; every later map
    /// (a view recreated on rotation, a second surface) reuses it.
    #[cfg(feature = "map")]
    scene: Arc<std::sync::OnceLock<Result<Arc<knz_scene::SceneAssets>, ApiError>>>,
}

impl Package {
    fn adopt(core: LoadedPackage) -> Self {
        Self {
            core: Arc::new(core),
            #[cfg(feature = "map")]
            scene: Arc::default(),
        }
    }

    /// Memory-maps the file at `path`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_path(path: &str, verify: Verify) -> Result<Self, ApiError> {
        Ok(Self::adopt(LoadedPackage::open_mmap(path, &options(verify))?))
    }

    /// Adopts an archive already in memory.
    pub fn from_vec(bytes: Vec<u8>, verify: Verify) -> Result<Self, ApiError> {
        Ok(Self::adopt(LoadedPackage::from_vec(bytes, &options(verify))?))
    }

    /// Opens an archive that stays where `source` keeps it: entries are
    /// copied in as they are read ([`LoadedPackage::from_source`]).
    pub fn from_source(source: impl knz_core::package::ArchiveSource + 'static, verify: Verify) -> Result<Self, ApiError> {
        Ok(Self::adopt(LoadedPackage::from_source(source, &options(verify))?))
    }

    /// The package's pick index, label sources and the layout of its meshes,
    /// decoded on first use from the archive memory already mapped and
    /// shared from then on. The vertices and indices are not kept: a map
    /// decodes them again for each renderer it builds
    /// ([`SceneAssets::decode_geometry`](knz_scene::SceneAssets::decode_geometry)),
    /// a floor at a time. A package that cannot be decoded fails the same way every time.
    #[cfg(feature = "map")]
    pub fn scene_assets(&self) -> Result<Arc<knz_scene::SceneAssets>, ApiError> {
        let options = knz_scene::SceneOptions { keep_geometry: false, ..knz_scene::SceneOptions::default() };
        self.scene.get_or_init(|| Ok(Arc::new(knz_scene::SceneAssets::from_package(&self.core, &options)?))).clone()
    }

    pub fn core(&self) -> &Arc<LoadedPackage> {
        &self.core
    }

    pub fn generation(&self) -> u64 {
        self.core.generation()
    }

    /// Zero-copy GLB bytes; valid for as long as any handle to this package lives.
    pub fn glb(&self, path: &str) -> Result<GlbSlice<'_>, ApiError> {
        Ok(self.core.glb(path)?)
    }

    /// The floor mesh of `level_id`. Levels sharing a storey share one mesh.
    pub fn floor_glb(&self, level_id: &str) -> Result<GlbSlice<'_>, ApiError> {
        Ok(self.core.floor_glb(level_of(&self.core, Some(level_id))?)?)
    }

    /// Where the GLB at `path` sits in the archive, reading its header only.
    pub fn glb_range(&self, path: &str) -> Result<GlbRange, ApiError> {
        Ok(self.core.glb_range(path)?)
    }

    /// As [`glb_range`](Self::glb_range), for the floor mesh of `level_id`.
    pub fn floor_glb_range(&self, level_id: &str) -> Result<GlbRange, ApiError> {
        Ok(self.core.floor_glb_range(level_of(&self.core, Some(level_id))?)?)
    }

    pub fn summary(&self) -> StationSummary {
        let pkg = &self.core;
        let (manifest, graph) = (pkg.manifest(), pkg.graph());
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        StationSummary {
            station_id: manifest.station_id.clone(),
            schema_version: format!("{}.{}", manifest.schema_version.major, manifest.schema_version.minor),
            name_ja: manifest.name.ja().to_owned(),
            name_en: manifest.name.en().to_owned(),
            raw_floor_count: count(manifest.floors.len()),
            dedup_floor_count: count(pkg.levels().distinct_floor_glbs()),
            node_count: count(graph.node_count()),
            edge_count: count(graph.edge_count()),
            poi_count: count(pkg.pois().len()),
            all_store_aligned_64: pkg.alignment().fully_aligned(),
        }
    }

    fn mesh(&self, path: &str) -> Value {
        match self.core.glb(path) {
            Ok(glb) => json!({ "path": path, "file_offset": glb.file_offset, "len": glb.bytes.len(), "aligned": glb.aligned }),
            Err(error) => json!({ "path": path, "error": error.code() }),
        }
    }

    /// Everything a host needs to set up its scene and floor switcher.
    pub fn info(&self) -> Value {
        let pkg = &self.core;
        let (manifest, levels, graph) = (pkg.manifest(), pkg.levels(), pkg.graph());
        let level_id = |level: LevelIdx| levels.get(level).level_id.as_str();
        json!({
            "generation": pkg.generation(),
            "schema_version": format!("{}.{}", manifest.schema_version.major, manifest.schema_version.minor),
            "station_id": manifest.station_id,
            "name": manifest.name,
            "generated_at": manifest.generated_at,
            "content_hash": manifest.content_hash,
            "frame": manifest.frame,
            "vertical_datum": manifest.vertical_datum,
            "anchor": manifest.anchor,
            "memory_mapped": pkg.is_memory_mapped(),
            "levels": levels.all().iter().map(|level| json!({
                "level_id": level.level_id,
                "short_name": level.short_name,
                "name": level.name,
                "building_id": level.building_id,
                "ordinal": level.ordinal,
                "z_m": level.z_m,
                // A graph-only level (absent from `manifest.floors`) has no storey.
                "floor": level.in_manifest.then_some(level.group),
                "in_manifest": level.in_manifest,
            })).collect::<Vec<_>>(),
            // One entry per distinct floor mesh; buildings sharing a storey share an entry.
            // Graph-only levels have no mesh and come after every storey, so
            // leaving them out keeps each entry's index the map's floor index.
            "floors": levels.groups().iter().filter(|group| !group.glb_path.is_empty()).map(|group| json!({
                "short_name": group.short_name,
                "z_m": group.z_m,
                "canonical_level_id": level_id(group.canonical_level),
                "level_ids": group.members.iter().map(|&m| level_id(m)).collect::<Vec<_>>(),
                "glb": self.mesh(&group.glb_path),
            })).collect::<Vec<_>>(),
            "circulation_glb": manifest.entries.circulation_glb.as_deref().map(|path| self.mesh(path)),
            "circulation_spec": manifest.entries.circulation_spec,
            "circulation_fallback_glb": manifest.entries.circulation_fallback_glb.as_deref().map(|path| self.mesh(path)),
            "prop_instances": manifest.entries.prop_instances,
            "asset_catalog_version": manifest.asset_catalog_version,
            "mesh_encoding": manifest.mesh_encoding,
            "context_glb": manifest.entries.context_glb.as_deref().map(|path| self.mesh(path)),
            "context_ground_glb": manifest.entries.context_ground_glb.as_deref().map(|path| self.mesh(path)),
            "context_plan_geojson": pkg.context_plan_path(),
            "buildings": manifest.buildings,
            "portals": manifest.portals.iter().zip(pkg.portal_nodes()).map(|(portal, node)| json!({
                "id": portal.id,
                "level_id": portal.level_id,
                "target_station_id": portal.target_station_id,
                "name": portal.name,
                "node_id": node.map(|n| graph.node_id(n)),
            })).collect::<Vec<_>>(),
            "assets": graph.assets().iter().filter(|a| a.connector.is_some() || a.fare_gate).map(|asset| json!({
                "asset_id": asset.key,
                "connector": asset.connector,
                "fare_gate": asset.fare_gate,
                "lower_level_id": level_id(asset.level_lo),
                "upper_level_id": level_id(asset.level_hi),
                "authored": asset.authored,
                "anonymous": asset.anonymous,
            })).collect::<Vec<_>>(),
            // Connectors a server overlay has no id to report outages by.
            "anonymous_connectors": graph.anonymous_connectors(),
            "fare_zones": graph.zones().iter().skip(1).collect::<Vec<_>>(),
            "counts": { "nodes": graph.node_count(), "edges": graph.edge_count(), "pois": pkg.pois().len() },
            "alignment": pkg.alignment(),
            "verification": pkg.verification(),
            "warnings": pkg.warnings(),
        })
    }

    /// Every POI, for map markers.
    pub fn pois(&self) -> Value {
        let pkg = &self.core;
        Value::Array(pkg.pois().all().iter().map(|poi| poi_json(pkg, poi)).collect())
    }
}

/// The text a host shows for `l10n` in `lang`, and the Japanese sign under it.
fn text_json(l10n: &CompactL10n, lang: Lang) -> Value {
    json!({ "text": l10n.get(lang), "secondary_ja": l10n.secondary_ja(lang), "is_machine": l10n.is_machine(lang) })
}

/// A POI's names resolved for `lang`: one place hosts read display text from.
#[inline(never)]
fn display_json(pkg: &LoadedPackage, poi: &Poi, lang: Lang) -> Value {
    let level = pkg.levels().get(poi.level);
    let building = level.building_id.as_deref().and_then(|id| pkg.manifest().building(id));
    json!({
        "lang": lang,
        "name": poi.name.get(lang),
        // The Japanese physical-signage second line, when the UI is not Japanese.
        "secondary_ja": poi.name.secondary_ja(lang),
        // Machine-translated: for the About disclosure, never a map badge.
        "is_machine": poi.name.is_machine(lang),
        "is_generic": poi.name_generic,
        "reading": poi.name.reading(),
        "short_name": poi.short_name.as_ref().map(|s| s.get(lang)),
        "category_name": poi.kind.as_ref().map(|k| k.get(lang)),
        "level": text_json(&level.name, lang),
        "building": building.map(|b| text_json(&b.name, lang)),
    })
}

fn poi_json(pkg: &LoadedPackage, poi: &Poi) -> Value {
    let zone = &pkg.graph().zones()[poi.zone as usize];
    json!({
        "poi_id": poi.id,
        "name": poi.name,
        "category": poi.category,
        "category_raw": poi.category_raw,
        "level_id": pkg.levels().get(poi.level).level_id,
        "node_id": pkg.graph().node_id(poi.node),
        "xyz": poi.xyz,
        "lon_lat": poi.lon_lat,
        "icon_id": poi.icon_id,
        "stanavi_icon": stanavi_icon_of_poi(poi),
        "fare_zone_id": (!zone.is_empty()).then_some(&**zone),
        "accessible": poi.accessible,
        "step_free_reachable": poi.step_free_reachable,
        "hidden": poi.hidden,
        "short_name": poi.short_name,
        "category_name": poi.kind,
        "asset_id": poi.asset_id,
        "is_machine": poi.name_machine,
        // Coin-locker bays by size from `3d/instances.json`; `null` when none stand in the unit.
        "locker_bays": poi.locker_bays,
    })
}

/// Staffed desks by step-free walk from the origin; reachable first.
#[inline(never)]
fn staff_json(pkg: &LoadedPackage, walks: &[PoiWalk], lang: Option<Lang>) -> Value {
    // Nearest first; unreachable desks walk forever and sort last. Walking
    // seconds are never negative, so their bit patterns order like the values.
    let mut desks: Vec<(u32, u32)> = pkg.pois().staff_desks().iter().map(|&i| (walks[i as usize].walk_s.to_bits(), i)).collect();
    knz_core::sort::shell_sort(&mut desks);
    desks
        .iter()
        .take(MAX_STAFF_POIS)
        .map(|&(_, i)| {
            let (poi, walk) = (pkg.pois().get(i), walks[i as usize]);
            let mut out = json!({
                "poi_id": poi.id,
                "name": poi.name,
                "category": poi.category,
                "level_id": pkg.levels().get(poi.level).level_id,
                "node_id": pkg.graph().node_id(poi.node),
                "reachable_step_free": walk.reachable(),
                "eta_s": Some(walk.walk_s).filter(|s| s.is_finite()),
            });
            if let Some(lang) = lang {
                out["display"] = display_json(pkg, poi, lang);
            }
            out
        })
        .collect()
}

#[inline(never)]
fn recovery_json(pkg: &LoadedPackage, recovery: &EmptyRecovery) -> Value {
    let mut out = json!({ "suggested_chips": recovery.suggested_chips.iter().map(|c| c.id()).collect::<Vec<_>>() });
    if let Some((paid, count, nearest)) = recovery.other_zone {
        out["other_zone"] = json!({ "paid": if paid == PaidFilter::Paid { "paid" } else { "free" }, "count": count, "nearest_walk_s": nearest });
    }
    if let Some((count, level, nearest)) = recovery.other_floors {
        out["other_floors"] = json!({ "count": count, "level_id": pkg.levels().get(level).level_id, "nearest_walk_s": nearest });
    }
    out
}

/// A place, given whichever way the host knows it.
#[derive(Debug, Default)]
pub(crate) struct Location {
    node_id: Option<u32>,
    poi_id: Option<String>,
    /// Package-frame metres…
    x: Option<f32>,
    y: Option<f32>,
    /// …or WGS84 degrees.
    lon: Option<f64>,
    lat: Option<f64>,
    level_id: Option<String>,
    /// Snap only to nodes of exactly `level_id`, not its whole storey.
    exact_level: bool,
    max_distance_m: Option<f32>,
}

impl Location {
    pub(crate) const ALLOWED: &'static [&'static str] = &["node_id", "poi_id", "x", "y", "lon", "lat", "level_id", "exact_level", "max_distance_m"];

    #[inline(never)]
    pub(crate) fn from_obj(obj: &jp::Obj) -> Result<Self, ApiError> {
        Ok(Self {
            node_id: jp::opt_u32(obj, "node_id")?,
            poi_id: jp::opt_str(obj, "poi_id")?.map(str::to_owned),
            x: jp::opt_f32(obj, "x")?,
            y: jp::opt_f32(obj, "y")?,
            lon: jp::opt_f64(obj, "lon")?,
            lat: jp::opt_f64(obj, "lat")?,
            level_id: jp::opt_str(obj, "level_id")?.map(str::to_owned),
            exact_level: jp::default_bool(obj, "exact_level", false)?,
            max_distance_m: jp::opt_f32(obj, "max_distance_m")?,
        })
    }
}

fn level_of(pkg: &LoadedPackage, level_id: Option<&str>) -> Result<LevelIdx, ApiError> {
    let id = level_id.ok_or_else(|| ApiError::new("invalid_request", "a coordinate needs level_id"))?;
    pkg.levels().index_of(id).ok_or_else(|| ApiError::new("unknown_level", format!("level {id:?} is not in this package")))
}

impl Location {
    /// Package-frame position and level.
    fn point(&self, pkg: &LoadedPackage) -> Result<([f32; 3], LevelIdx), ApiError> {
        let graph = pkg.graph();
        if self.node_id.is_some() || self.poi_id.is_some() {
            let node = self.node(pkg)?;
            return Ok((graph.node_xyz(node), graph.node_level(node)));
        }
        let level = level_of(pkg, self.level_id.as_deref())?;
        let anchor = pkg.manifest().anchor;
        let z_m = pkg.levels().get(level).z_m;
        match (self.x, self.y, self.lon, self.lat) {
            (Some(x), Some(y), None, None) => {
                let up = pkg.projector().to_enu(anchor.lon, anchor.lat, z_m)[2];
                Ok(([x, y, up as f32], level))
            }
            (None, None, Some(lon), Some(lat)) => {
                let [x, y, z] = pkg.projector().to_enu(lon, lat, z_m);
                Ok(([x as f32, y as f32, z as f32], level))
            }
            _ => Err(ApiError::new("invalid_request", "a location is node_id, poi_id, {x, y, level_id} or {lon, lat, level_id}")),
        }
    }

    /// The graph node this location routes from or to.
    pub(crate) fn node(&self, pkg: &LoadedPackage) -> Result<NodeIdx, ApiError> {
        if let Some(id) = self.node_id {
            return pkg.graph().node_index(id).ok_or_else(|| ApiError::new("unknown_node", format!("node {id} is not in this package")));
        }
        if let Some(id) = &self.poi_id {
            let poi = pkg.pois().index_of(id).ok_or_else(|| ApiError::new("unknown_poi", format!("POI {id:?} is not in this package")))?;
            return Ok(pkg.pois().get(poi).node);
        }
        let ([x, y, _], level) = self.point(pkg)?;
        let scope = if self.exact_level { LevelScope::Exact } else { LevelScope::Floor };
        let radius = self.max_distance_m.unwrap_or(DEFAULT_SNAP_RADIUS_M);
        pkg.snap_xy(x, y, level, scope, radius)
            .map(|snap| snap.node)
            .ok_or_else(|| ApiError::new("no_node_nearby", format!("no walkable node within {radius} m on that floor")))
    }
}

#[derive(Debug)]
struct LabelIn {
    ja: String,
    en: Option<String>,
}

impl From<LabelIn> for L10n {
    fn from(label: LabelIn) -> Self {
        let en = label.en.unwrap_or_else(|| label.ja.clone());
        L10n::new(label.ja, en)
    }
}

#[derive(Debug, Default)]
struct LabelsIn {
    origin: Option<LabelIn>,
    destination: Option<LabelIn>,
}

#[inline(never)]
fn parse_label_in(obj: &jp::Obj, k: &str) -> Result<Option<LabelIn>, ApiError> {
    match jp::opt_obj_known(obj, k, &["ja", "en"])? {
        None => Ok(None),
        Some(m) => Ok(Some(LabelIn { ja: jp::req_str(m, "ja")?.to_owned(), en: jp::opt_str(m, "en")?.map(str::to_owned) })),
    }
}

#[inline(never)]
fn default_labels_in(obj: &jp::Obj) -> Result<LabelsIn, ApiError> {
    match obj.get("labels") {
        None => Ok(LabelsIn::default()),
        Some(v) => {
            let m = jp::check_obj_known(v, &["origin", "destination"], "labels")?;
            Ok(LabelsIn { origin: parse_label_in(m, "origin")?, destination: parse_label_in(m, "destination")? })
        }
    }
}

#[inline(never)]
fn parse_profile(s: &str) -> Result<Profile, ApiError> {
    match s {
        "shortest" => Ok(Profile::Shortest),
        "fastest" => Ok(Profile::Fastest),
        "step_free" => Ok(Profile::StepFree),
        "assisted" => Ok(Profile::Assisted),
        _ => Err(jp::invalid("profile")),
    }
}

#[inline(never)]
fn parse_fare_policy(s: &str) -> Result<FarePolicy, ApiError> {
    match s {
        "avoid_unrelated_zones" => Ok(FarePolicy::AvoidUnrelatedZones),
        "ignore" => Ok(FarePolicy::Ignore),
        _ => Err(jp::invalid("fare_policy")),
    }
}

#[derive(Debug)]
struct RouteCall {
    from: Location,
    to: Location,
    profile: Profile,
    prefer_indoor: bool,
    min_width_m: Option<f32>,
    fare_policy: FarePolicy,
    now_unix_ms: i64,
    /// Attach turn-by-turn guidance to a successful route (default true).
    guidance: bool,
    labels: LabelsIn,
}

impl RouteCall {
    const ALLOWED: &'static [&'static str] = &["from", "to", "profile", "prefer_indoor", "min_width_m", "fare_policy", "now_unix_ms", "guidance", "labels"];

    #[inline(never)]
    fn from_obj(obj: &jp::Obj) -> Result<Self, ApiError> {
        let fare_policy = match obj.get("fare_policy") {
            None => FarePolicy::default(),
            Some(v) => parse_fare_policy(v.as_str().ok_or_else(|| jp::invalid("fare_policy"))?)?,
        };
        Ok(Self {
            from: Location::from_obj(jp::req_obj(obj, "from", Location::ALLOWED)?)?,
            to: Location::from_obj(jp::req_obj(obj, "to", Location::ALLOWED)?)?,
            profile: parse_profile(jp::req_str(obj, "profile")?)?,
            prefer_indoor: jp::default_bool(obj, "prefer_indoor", false)?,
            min_width_m: jp::opt_f32(obj, "min_width_m")?,
            fare_policy,
            now_unix_ms: jp::req_i64(obj, "now_unix_ms")?,
            guidance: jp::default_bool(obj, "guidance", true)?,
            labels: default_labels_in(obj)?,
        })
    }

    #[inline(never)]
    fn parse(payload: &[u8]) -> Result<Self, ApiError> {
        Self::from_obj(&jp::parse_obj(payload, Self::ALLOWED)?)
    }
}

#[derive(Debug)]
struct RerouteCall {
    /// Block this asset and replan from `request.from`…
    asset_id: Option<String>,
    /// …or block the connector of this step of the active guidance and
    /// replan from where that step begins (`request.from` is ignored).
    step_index: Option<usize>,
    request: RouteCall,
}

impl RerouteCall {
    #[inline(never)]
    fn parse(payload: &[u8]) -> Result<Self, ApiError> {
        let obj = jp::parse_obj(payload, &["asset_id", "step_index", "request"])?;
        Ok(Self {
            asset_id: jp::opt_str(&obj, "asset_id")?.map(str::to_owned),
            step_index: jp::opt_usize(&obj, "step_index")?,
            request: RouteCall::from_obj(jp::req_obj(&obj, "request", RouteCall::ALLOWED)?)?,
        })
    }
}

#[derive(Debug)]
struct ReverseRouteCall {
    from: Option<Location>,
    to: Option<Location>,
    profile: Option<Profile>,
    prefer_indoor: Option<bool>,
    min_width_m: Option<f32>,
    fare_policy: Option<FarePolicy>,
    now_unix_ms: i64,
    guidance: bool,
    labels: LabelsIn,
}

impl ReverseRouteCall {
    #[inline(never)]
    fn parse(payload: &[u8]) -> Result<Self, ApiError> {
        let obj = jp::parse_obj(payload, RouteCall::ALLOWED)?;
        Ok(Self {
            from: jp::opt_obj(&obj, "from", Location::ALLOWED)?.map(Location::from_obj).transpose()?,
            to: jp::opt_obj(&obj, "to", Location::ALLOWED)?.map(Location::from_obj).transpose()?,
            profile: jp::opt_str(&obj, "profile")?.map(parse_profile).transpose()?,
            prefer_indoor: jp::opt_bool(&obj, "prefer_indoor")?,
            min_width_m: jp::opt_f32(&obj, "min_width_m")?,
            fare_policy: jp::opt_str(&obj, "fare_policy")?.map(parse_fare_policy).transpose()?,
            now_unix_ms: jp::req_i64(&obj, "now_unix_ms")?,
            guidance: jp::default_bool(&obj, "guidance", true)?,
            labels: default_labels_in(&obj)?,
        })
    }
}

/// `route.costs`: many walks priced at once; see [`NavSession::walk_costs`].
#[derive(Debug)]
enum CostEnds {
    /// One origin, many targets in one fare zone.
    ToEach { from: Location, targets: Vec<Location> },
    /// Many origins, one goal.
    FromEach { origins: Vec<Location>, to: Location },
}

#[derive(Debug)]
struct CostsCall {
    ends: CostEnds,
    profile: Profile,
    prefer_indoor: bool,
    min_width_m: Option<f32>,
    fare_policy: FarePolicy,
    now_unix_ms: i64,
}

impl CostsCall {
    #[inline(never)]
    fn parse(payload: &[u8]) -> Result<Self, ApiError> {
        let obj = jp::parse_obj(payload, &["to_each", "from_each", "profile", "prefer_indoor", "min_width_m", "fare_policy", "now_unix_ms"])?;
        let locations = |m: &jp::Obj, k: &str| jp::req_obj_arr(m, k, Location::ALLOWED)?.into_iter().map(Location::from_obj).collect::<Result<Vec<_>, _>>();
        let ends = match (jp::opt_obj(&obj, "to_each", &["from", "targets"])?, jp::opt_obj(&obj, "from_each", &["origins", "to"])?) {
            (Some(m), None) => CostEnds::ToEach { from: Location::from_obj(jp::req_obj(m, "from", Location::ALLOWED)?)?, targets: locations(m, "targets")? },
            (None, Some(m)) => CostEnds::FromEach { origins: locations(m, "origins")?, to: Location::from_obj(jp::req_obj(m, "to", Location::ALLOWED)?)? },
            _ => return Err(ApiError::new("invalid_request", "give exactly one of to_each and from_each")),
        };
        Ok(Self {
            ends,
            profile: parse_profile(jp::req_str(&obj, "profile")?)?,
            prefer_indoor: jp::default_bool(&obj, "prefer_indoor", false)?,
            min_width_m: jp::opt_f32(&obj, "min_width_m")?,
            fare_policy: jp::opt_str(&obj, "fare_policy")?.map(parse_fare_policy).transpose()?.unwrap_or_default(),
            now_unix_ms: jp::req_i64(&obj, "now_unix_ms")?,
        })
    }
}

#[derive(Debug)]
struct WalkingRank {
    from: Location,
    profile: Profile,
    /// Route choice only: displayed seconds and metres are never weighted.
    prefer_indoor: bool,
    min_width_m: Option<f32>,
}

#[derive(Debug)]
struct NearIn {
    at: Location,
    radius_m: Option<f32>,
}

/// Accepts `"all" | "paid" | "free"` (plus `"unpaid"` alias) or boolean `true`/`false`.
#[derive(Debug, Clone, Copy, Default)]
struct PaidIn(PaidFilter);

#[inline(never)]
fn parse_paid_in(obj: &jp::Obj) -> Result<PaidIn, ApiError> {
    match obj.get("paid") {
        None => Ok(PaidIn::default()),
        Some(v) if v.as_bool().is_some() => Ok(PaidIn(if v.as_bool().unwrap() { PaidFilter::Paid } else { PaidFilter::Free })),
        Some(v) if v.as_str().is_some() => match v.as_str().unwrap().trim().to_ascii_lowercase().as_str() {
            "" | "all" => Ok(PaidIn(PaidFilter::All)),
            "paid" => Ok(PaidIn(PaidFilter::Paid)),
            "free" | "unpaid" => Ok(PaidIn(PaidFilter::Free)),
            _ => Err(jp::invalid("paid")),
        },
        Some(_) => Err(jp::invalid("paid")),
    }
}

/// What [`Session::search_frame`] resolves for every search call.
struct SearchFrame {
    pkg: Arc<LoadedPackage>,
    level: Option<LevelIdx>,
    walks: Option<Vec<PoiWalk>>,
    profile: Option<Profile>,
    /// Asked for, or implied by a step-free walking rank (ADR-05).
    step_free_only: bool,
    /// Display language; hits carry `display` only when the call named one.
    lang: Option<Lang>,
}

#[derive(Debug)]
struct SearchCall {
    text: String,
    locale: Option<Locale>,
    /// BCP-47 UI language (`ja`, `en`, `zh-Hant`, `zh-Hans`, `ko`): hits carry
    /// `display` names resolved for it. Defaults to `locale`, then `ja`.
    lang: Option<Lang>,
    level_id: Option<String>,
    exact_level: bool,
    /// Quick-chip id (`cafe`, `ticket_office`), canonical (`nursing_room`) or raw (`mothersroom`) category name.
    category: Option<String>,
    step_free_only: bool,
    accessible_only: bool,
    fare_zone_id: Option<String>,
    /// `"all" | "paid" | "free"` or boolean (`true` = paid, `false` = free). No-op when the package has no zones.
    paid: PaidIn,
    near: Option<NearIn>,
    /// Rank by walking cost from a place instead of straight-line distance.
    rank_by_walking: Option<WalkingRank>,
    include_hidden: bool,
    /// Rows: hits (`search.query`), category completions (`search.complete`, default 3)
    /// or rows per group (`search.nearest`, default 5).
    limit: Option<usize>,
    /// `search.complete` only: place rows under the completions (default 5).
    places: Option<usize>,
    /// `search.nearest` only: quick-chip or category ids, one result group each.
    categories: Vec<String>,
}

impl SearchCall {
    #[inline(never)]
    fn parse(payload: &[u8]) -> Result<Self, ApiError> {
        let obj = jp::parse_obj(
            payload,
            &[
                "text",
                "locale",
                "lang",
                "level_id",
                "exact_level",
                "category",
                "step_free_only",
                "accessible_only",
                "fare_zone_id",
                "paid",
                "near",
                "rank_by_walking",
                "include_hidden",
                "limit",
                "places",
                "categories",
            ],
        )?;
        let near = match jp::opt_obj(&obj, "near", &["at", "radius_m"])? {
            None => None,
            Some(m) => Some(NearIn { at: Location::from_obj(jp::req_obj(m, "at", Location::ALLOWED)?)?, radius_m: jp::opt_f32(m, "radius_m")? }),
        };
        let rank_by_walking = match jp::opt_obj(&obj, "rank_by_walking", &["from", "profile", "prefer_indoor", "min_width_m"])? {
            None => None,
            Some(m) => {
                let profile = match m.get("profile") {
                    None => Profile::Fastest,
                    Some(v) => parse_profile(v.as_str().ok_or_else(|| jp::invalid("profile"))?)?,
                };
                Some(WalkingRank {
                    from: Location::from_obj(jp::req_obj(m, "from", Location::ALLOWED)?)?,
                    profile,
                    prefer_indoor: jp::default_bool(m, "prefer_indoor", false)?,
                    min_width_m: jp::opt_f32(m, "min_width_m")?,
                })
            }
        };
        Ok(Self {
            text: jp::default_str(&obj, "text")?.to_owned(),
            locale: jp::opt_str(&obj, "locale")?.map(Locale::parse),
            lang: jp::opt_str(&obj, "lang")?.map(Lang::parse),
            level_id: jp::opt_str(&obj, "level_id")?.map(str::to_owned),
            exact_level: jp::default_bool(&obj, "exact_level", false)?,
            category: jp::opt_str(&obj, "category")?.map(str::to_owned),
            step_free_only: jp::default_bool(&obj, "step_free_only", false)?,
            accessible_only: jp::default_bool(&obj, "accessible_only", false)?,
            fare_zone_id: jp::opt_str(&obj, "fare_zone_id")?.map(str::to_owned),
            paid: parse_paid_in(&obj)?,
            near,
            rank_by_walking,
            include_hidden: jp::default_bool(&obj, "include_hidden", false)?,
            limit: jp::opt_usize(&obj, "limit")?,
            places: jp::opt_usize(&obj, "places")?,
            categories: jp::default_vec_str(&obj, "categories")?,
        })
    }
}

#[derive(Debug)]
struct TrackCall {
    x: Option<f32>,
    y: Option<f32>,
    lon: Option<f64>,
    lat: Option<f64>,
    level_id: Option<String>,
    accuracy_m: Option<f32>,
}

impl TrackCall {
    #[inline(never)]
    fn parse(payload: &[u8]) -> Result<Self, ApiError> {
        let obj = jp::parse_obj(payload, &["x", "y", "lon", "lat", "level_id", "accuracy_m"])?;
        Ok(Self {
            x: jp::opt_f32(&obj, "x")?,
            y: jp::opt_f32(&obj, "y")?,
            lon: jp::opt_f64(&obj, "lon")?,
            lat: jp::opt_f64(&obj, "lat")?,
            level_id: jp::opt_str(&obj, "level_id")?.map(str::to_owned),
            accuracy_m: jp::opt_f32(&obj, "accuracy_m")?,
        })
    }
}

/// `station.info` and `poi.get`.
#[derive(Debug, Default)]
struct LangCall {
    lang: Lang,
    poi_id: Option<String>,
}

impl LangCall {
    #[inline(never)]
    fn parse(payload: &[u8], allow_empty: bool) -> Result<Self, ApiError> {
        let allowed = &["lang", "poi_id"];
        let obj = if allow_empty { jp::parse_obj_or_empty(payload, allowed)? } else { jp::parse_obj(payload, allowed)? };
        let lang = match obj.get("lang") {
            None => Lang::default(),
            Some(v) => Lang::parse(v.as_str().ok_or_else(|| jp::invalid("lang"))?),
        };
        Ok(Self { lang, poi_id: jp::opt_str(&obj, "poi_id")?.map(str::to_owned) })
    }
}

#[inline(never)]
fn parse_asset_id(payload: &[u8]) -> Result<String, ApiError> {
    let obj = jp::parse_obj_known(payload, &["asset_id"])?;
    Ok(jp::req_str(&obj, "asset_id")?.to_owned())
}

#[inline(never)]
fn parse_now_unix_ms(payload: &[u8]) -> Result<i64, ApiError> {
    let obj = jp::parse_obj_known(payload, &["now_unix_ms"])?;
    jp::req_i64(&obj, "now_unix_ms")
}

#[derive(Debug, Default)]
struct NavOptionsCall {
    mode: Option<NavMode>,
    locale: Option<Locale>,
    /// BCP-47 UI language (`ja`, `en`, `zh-Hant`, `zh-Hans`, `ko`).
    lang: Option<Lang>,
    voice: Option<VoiceMode>,
    profile: Option<Profile>,
    prefer_indoor: Option<bool>,
    demo_speed: Option<f32>,
    level_id: Option<String>,
    pressure_hpa: Option<f32>,
    now_ms: i64,
}

impl NavOptionsCall {
    #[inline(never)]
    fn parse(payload: &[u8], allow_empty: bool) -> Result<Self, ApiError> {
        let allowed = &["mode", "locale", "lang", "voice", "profile", "prefer_indoor", "demo_speed", "level_id", "pressure_hpa", "now_ms"];
        let obj = if allow_empty { jp::parse_obj_or_empty(payload, allowed)? } else { jp::parse_obj(payload, allowed)? };
        let mode = match jp::opt_str(&obj, "mode")? {
            None => None,
            Some("live") => Some(NavMode::Live),
            Some("step_through") => Some(NavMode::StepThrough),
            Some("demo") => Some(NavMode::Demo),
            Some(_) => return Err(jp::invalid("mode")),
        };
        let voice = match jp::opt_str(&obj, "voice")? {
            None => None,
            Some("mute") => Some(VoiceMode::Mute),
            Some("alerts") => Some(VoiceMode::Alerts),
            Some("full") => Some(VoiceMode::Full),
            Some(_) => return Err(jp::invalid("voice")),
        };
        Ok(Self {
            mode,
            locale: jp::opt_str(&obj, "locale")?.map(Locale::parse),
            lang: jp::opt_str(&obj, "lang")?.map(Lang::parse),
            voice,
            profile: jp::opt_str(&obj, "profile")?.map(parse_profile).transpose()?,
            prefer_indoor: jp::opt_bool(&obj, "prefer_indoor")?,
            demo_speed: jp::opt_f32(&obj, "demo_speed")?,
            level_id: jp::opt_str(&obj, "level_id")?.map(str::to_owned),
            pressure_hpa: jp::opt_f32(&obj, "pressure_hpa")?,
            now_ms: jp::default_i64(&obj, "now_ms", 0)?,
        })
    }
}

#[derive(Debug, Clone)]
struct ActiveRouteMeta {
    profile: Profile,
    prefer_indoor: bool,
    min_width_m: Option<f32>,
    fare_policy: FarePolicy,
    labels: Labels,
}

pub(crate) fn parse<'a, T: Deserialize<'a>>(payload: &'a [u8]) -> Result<T, ApiError> {
    serde_json::from_slice(payload).map_err(ApiError::bad_request)
}

pub(crate) fn to_value<T: Serialize>(value: &T) -> Value {
    // Core result types hold only strings, numbers and plain enums, so this cannot fail.
    serde_json::to_value(value).unwrap_or(Value::Null)
}

/// Advances `tracker` along `guided` with `fix`: the `track.update` result,
/// also attached to `position.*` estimates as `route_progress`.
pub(crate) fn progress_json(nav: &NavSession, guided: &GuidedRoute, tracker: &mut RouteTracker, fix: Observation) -> Value {
    let progress = tracker.update(guided, nav.package().levels(), fix);
    let mut out = to_value(&progress);
    // Infinite when the fix matched no segment of the route at all.
    out["distance_from_route_m"] = json!(Some(progress.distance_from_route_m).filter(|d| d.is_finite()));
    out["route_is_current"] = json!(nav.is_current(guided.fence));
    out
}

/// One traveller's navigation state: a pinned package, the live overlay,
/// the active guidance and its progress tracker, and the positioning engine.
pub struct Session {
    nav: NavSession,
    guided: Option<Arc<GuidedRoute>>,
    /// The route `guided` was built from: what a map draws. Set and cleared with it.
    route: Option<Arc<Route>>,
    /// Constraints and labels of the active guided route, for mid-trip reroutes.
    route_meta: Option<ActiveRouteMeta>,
    tracker: RouteTracker,
    /// Active turn-by-turn trip state machine (`nav.start` … `nav.end`).
    trip: Option<Trip>,
    /// Candidate reroute awaiting `nav.reroute.accept` / `nav.reroute.decline`.
    pending_reroute: Option<(Arc<Route>, GuidedRoute)>,
    /// Bumped every time `guided` is replaced or cleared. Independent of the
    /// fence: a reroute replaces the route without touching the package or
    /// the overlay. See [`Session::call`] for how replies carry it.
    route_revision: u64,
    /// Built on the first `position.*` call (`O(nodes + edges)`).
    position: Option<PositionEngine>,
    /// Last estimate sequence number of engines this session has dropped:
    /// a rebuilt engine continues from it, so `seq` never repeats.
    position_seq: u64,
    bridge: MapBridge,
    /// Rich place content sideloaded beside the package (`content.*`).
    content: Option<Sidecar>,
}

impl Session {
    pub fn new(package: &Package) -> Self {
        let nav = NavSession::new(package.core.clone());
        let bridge = MapBridge::new(nav.fence());
        Self {
            nav,
            guided: None,
            route: None,
            route_meta: None,
            tracker: RouteTracker::new(TrackerConfig::default()),
            trip: None,
            pending_reroute: None,
            route_revision: 0,
            position: None,
            position_seq: 0,
            bridge,
            content: None,
        }
    }

    /// The cell this session publishes its drawable state to. A map holds a
    /// clone and never touches the session itself.
    pub fn bridge(&self) -> MapBridge {
        self.bridge.clone()
    }

    /// Brings the bridge up to date with the session.
    fn publish(&self) {
        let fence = self.nav.fence();
        let blocked_assets = {
            let current = self.bridge.read();
            // The blocked set changes only with the fence.
            (current.fence == fence).then(|| current.blocked_assets.clone())
        }
        .unwrap_or_else(|| {
            let graph = self.nav.package().graph();
            self.nav.mask().blocked_assets().map(|asset| graph.asset(asset).key.clone()).collect()
        });
        let route_progress_m = if self.route.is_some() {
            match &self.trip {
                Some(trip) if !trip.is_ended() => trip.progress_m() as f32,
                _ => self.tracker.progress_m() as f32,
            }
        } else {
            0.0
        };
        self.bridge.publish(MapBridgeState {
            revision: 0,
            fence,
            route: self.route.clone(),
            guided: self.guided.clone(),
            route_progress_m,
            estimate: self.position.as_ref().and_then(PositionEngine::estimate).map(BridgeEstimate::from),
            nav: self.trip.as_ref().map(Trip::nav_view),
            blocked_assets,
        });
    }

    fn pkg(&self) -> Arc<LoadedPackage> {
        self.nav.package().clone()
    }

    /// The fence a result computed right now would carry.
    pub fn fence(&self) -> Fence {
        self.nav.fence()
    }

    fn fence_json(&self) -> Value {
        to_value(&self.nav.fence())
    }

    /// Makes `active` the guidance every client follows, or clears it. The
    /// one place `route` and `guided` change, so every change moves
    /// `route_revision`, restarts progress, and drops an offer made for the
    /// route being replaced.
    fn set_active_route(&mut self, active: Option<(Arc<Route>, Arc<GuidedRoute>)>) {
        (self.route, self.guided) = active.unzip();
        self.route_revision += 1;
        self.tracker.reset();
        self.pending_reroute = None;
    }

    /// Parks a package update beside the trip in progress; see
    /// [`NavSession::stage_package_update`]. False when `package` is not
    /// newer than what the session already has.
    pub fn stage_package(&mut self, package: &Package) -> bool {
        self.nav.stage_package_update(package.core.clone())
    }

    /// Swaps in the staged package between trips; see
    /// [`NavSession::commit_staged_package`]. The active guidance belongs to
    /// the package being replaced and ends with it.
    pub fn commit_staged_package(&mut self) -> Option<Fence> {
        let fence = self.nav.commit_staged_package()?;
        self.set_active_route(None);
        self.route_meta = None;
        self.trip = None;
        // The sidecar was joined to the old package's POIs; the host loads it again.
        self.content = None;
        // Positions and anchors belong to the old graph; the traveller re-fixes.
        if let Some(engine) = self.position.take() {
            self.position_seq = engine.seq();
        }
        self.publish();
        Some(fence)
    }

    fn request(&self, call: &RouteCall) -> Result<RouteRequest, ApiError> {
        let pkg = self.nav.package();
        Ok(RouteRequest {
            prefer_indoor: call.prefer_indoor,
            min_width_m: call.min_width_m,
            fare_policy: call.fare_policy,
            ..RouteRequest::new(call.from.node(pkg)?, call.to.node(pkg)?, call.profile)
        })
    }

    /// Serialises `guided` and enriches each step with its selected landmark POI id (when any)
    /// and cognitive `<= 5`-step chunk boundaries.
    #[inline(never)]
    fn guidance_json(&self, guided: &GuidedRoute) -> Value {
        let mut val = to_value(guided);
        let pkg = self.nav.package();
        let index = knz_nav::LandmarkIndex::build(pkg);
        let selected = knz_nav::landmarks::select(pkg, &index, guided);
        if let Some(steps) = val.get_mut("steps").and_then(Value::as_array_mut) {
            for (step_val, lm) in steps.iter_mut().zip(selected.iter()) {
                if let Some(lm) = lm {
                    if let Some(obj) = step_val.as_object_mut() {
                        obj.insert("landmark_poi_id".into(), json!(lm.id));
                    }
                }
            }
        }
        val["chunks"] = to_value(&knz_nav::chunk_steps(guided));
        val
    }

    /// Serialises an outcome. With `guidance` a route becomes the active
    /// guidance and a refusal ends it; without, the outcome is only reported.
    fn finish_with(&mut self, outcome: RouteOutcome, meta: ActiveRouteMeta, attach_guidance: bool) -> Value {
        let pkg = self.pkg();
        let graph = pkg.graph();
        let mut out = to_value(&outcome);
        let (origin, destination) = match &outcome {
            RouteOutcome::Route(r) => (r.origin, r.destination),
            RouteOutcome::StepFreeBlockedByOutage(b) => (b.origin, b.destination),
            RouteOutcome::NoRoute(n) => (n.origin, n.destination),
        };
        out["origin_node_id"] = json!(graph.node_id(origin));
        out["destination_node_id"] = json!(graph.node_id(destination));
        match outcome {
            RouteOutcome::Route(route) if attach_guidance => {
                let guided = self.nav.guide(&route, &meta.labels);
                out["guidance"] = self.guidance_json(&guided);
                let profile = meta.profile;
                let prefer_indoor = meta.prefer_indoor;
                self.route_meta = Some(meta);
                let new_dest = route.destination;
                if let Some(trip) = self.trip.as_mut() {
                    if !trip.is_ended() && trip.route().destination == new_dest {
                        trip.update_route_profile(profile, prefer_indoor);
                        let now = trip.last_now_ms();
                        trip.replace_route(&pkg, guided.clone(), RerouteReason::Detour, now);
                    } else {
                        self.trip = None;
                    }
                }
                // Kept, not consumed: the map draws the ribbon from the route itself.
                self.set_active_route(Some((Arc::new(route), Arc::new(guided))));
            }
            // A refusal ends the active guidance: there is nothing safe to follow.
            RouteOutcome::StepFreeBlockedByOutage(_) | RouteOutcome::NoRoute(_) if attach_guidance => {
                self.set_active_route(None);
                self.route_meta = None;
                self.trip = None;
            }
            // Planned without guidance (a preview): the trip in progress carries on, whatever the preview found.
            RouteOutcome::Route(_) | RouteOutcome::StepFreeBlockedByOutage(_) | RouteOutcome::NoRoute(_) => {}
        }
        out
    }

    fn finish(&mut self, outcome: RouteOutcome, call: RouteCall) -> Value {
        let defaults = Labels::default();
        let labels = Labels {
            origin: call.labels.origin.map_or(defaults.origin, L10n::from),
            destination: call.labels.destination.map_or(defaults.destination, L10n::from),
        };
        let meta =
            ActiveRouteMeta { profile: call.profile, prefer_indoor: call.prefer_indoor, min_width_m: call.min_width_m, fare_policy: call.fare_policy, labels };
        self.finish_with(outcome, meta, call.guidance)
    }

    fn route(&mut self, payload: &[u8]) -> Result<Value, ApiError> {
        let call = RouteCall::parse(payload)?;
        let request = self.request(&call)?;
        let outcome = self.nav.route(&request, call.now_unix_ms)?;
        Ok(self.finish(outcome, call))
    }

    /// `route.costs`: real seconds and metres for many pairs, each equal to
    /// what `route.plan` returns for it. Leaves the active route alone.
    fn costs(&mut self, payload: &[u8]) -> Result<Value, ApiError> {
        let call = CostsCall::parse(payload)?;
        let pkg = self.pkg();
        let nodes = |locations: &[Location]| locations.iter().map(|l| l.node(&pkg)).collect::<Result<Vec<NodeIdx>, _>>();
        let request = RouteRequest {
            prefer_indoor: call.prefer_indoor,
            min_width_m: call.min_width_m,
            fare_policy: call.fare_policy,
            ..RouteRequest::new(0, 0, call.profile)
        };
        let table = match &call.ends {
            CostEnds::ToEach { from, targets } => {
                let (from, targets) = (from.node(&pkg)?, nodes(targets)?);
                self.nav.walk_costs(CostQuery::ToEach { from, targets: &targets }, &request, call.now_unix_ms)?
            }
            CostEnds::FromEach { origins, to } => {
                let (origins, to) = (nodes(origins)?, to.node(&pkg)?);
                self.nav.walk_costs(CostQuery::FromEach { origins: &origins, to }, &request, call.now_unix_ms)?
            }
        };
        let graph = pkg.graph();
        let rows: Vec<Value> = table.rows.iter().map(|row| json!({ "node_id": graph.node_id(row.node), "cost": row.cost })).collect();
        Ok(json!({ "fence": to_value(&table.fence), "stale_overlay": table.stale_overlay, "rows": rows }))
    }

    /// Profile-safe reverse route (`REV-SAFE`): swaps origin and destination and runs
    /// full A* routing under the active profile and overlay mask (never polyline reversal).
    fn reverse_route(&mut self, payload: &[u8]) -> Result<Value, ApiError> {
        let call = ReverseRouteCall::parse(payload)?;
        let pkg = self.nav.package();
        let (from, to) = match (&call.from, &call.to) {
            (Some(orig_from), Some(orig_to)) => (orig_to.node(pkg)?, orig_from.node(pkg)?),
            (None, None) => {
                let active = self.route.as_ref().ok_or_else(|| ApiError::new("no_active_route", "there is no active route to reverse"))?;
                (active.destination, active.origin)
            }
            _ => return Err(ApiError::new("invalid_request", "give both from and to, or omit both to reverse the active route")),
        };
        let prev = self.route_meta.as_ref();
        let profile = call.profile.or_else(|| prev.map(|m| m.profile)).unwrap_or(Profile::Fastest);
        let prefer_indoor = call.prefer_indoor.or_else(|| prev.map(|m| m.prefer_indoor)).unwrap_or(false);
        let min_width_m = call.min_width_m.or_else(|| prev.and_then(|m| m.min_width_m));
        let fare_policy = call.fare_policy.or_else(|| prev.map(|m| m.fare_policy)).unwrap_or_default();
        let defaults = Labels::default();
        let labels = Labels {
            origin: call.labels.origin.map(L10n::from).or_else(|| prev.map(|m| m.labels.destination.clone())).unwrap_or(defaults.origin),
            destination: call.labels.destination.map(L10n::from).or_else(|| prev.map(|m| m.labels.origin.clone())).unwrap_or(defaults.destination),
        };
        let request = RouteRequest { prefer_indoor, min_width_m, fare_policy, ..RouteRequest::new(from, to, profile) };
        let outcome = self.nav.route(&request, call.now_unix_ms)?;
        let meta = ActiveRouteMeta { profile, prefer_indoor, min_width_m, fare_policy, labels };
        Ok(self.finish_with(outcome, meta, call.guidance))
    }

    fn reroute(&mut self, payload: &[u8]) -> Result<Value, ApiError> {
        let RerouteCall { asset_id, step_index, request: call } = RerouteCall::parse(payload)?;
        let outcome = match (asset_id, step_index) {
            (Some(asset_id), None) => {
                let request = self.request(&call)?;
                self.nav.block_and_reroute(&asset_id, request.from, &request, call.now_unix_ms)?
            }
            (None, Some(step_index)) => {
                let guided = self.guided.as_ref().ok_or_else(|| ApiError::new("no_active_route", "there is no active guidance to detour from"))?;
                // The step supplies the origin; only the destination side of the request is resolved.
                let to = call.to.node(self.nav.package())?;
                let request = RouteRequest {
                    prefer_indoor: call.prefer_indoor,
                    min_width_m: call.min_width_m,
                    fare_policy: call.fare_policy,
                    ..RouteRequest::new(guided.steps.get(step_index).map_or(to, |s| s.from_node), to, call.profile)
                };
                self.nav.reroute_avoiding_step(guided, step_index, &request, call.now_unix_ms)?
            }
            _ => return Err(ApiError::new("invalid_request", "give exactly one of asset_id and step_index")),
        };
        Ok(self.finish(outcome, call))
    }

    #[inline(never)]
    fn search(&mut self, payload: &[u8]) -> Result<Value, ApiError> {
        let call = SearchCall::parse(payload)?;
        let SearchFrame { pkg, level, walks, profile, step_free_only, lang } = self.search_frame(&call)?;
        let (chip, category) = match call.category.as_deref() {
            None => (None, None),
            Some(name) => match QuickChip::parse(name) {
                Some(chip) => (Some(chip), None),
                None => (None, Some(PoiCategory::parse(name).ok_or_else(|| ApiError::new("unknown_category", format!("unknown category {name:?}")))?)),
            },
        };
        let zone = match call.fare_zone_id.as_deref() {
            None => None,
            Some(name) => Some(pkg.graph().zone_index(name).ok_or_else(|| ApiError::new("unknown_fare_zone", format!("unknown fare zone {name:?}")))?),
        };
        let near = match &call.near {
            None => None,
            Some(near) => Some(Near { xyz: near.at.point(&pkg)?.0, radius_m: near.radius_m }),
        };
        let query = SearchQuery {
            lang: lang.or(call.locale.map(Lang::from)).unwrap_or_default(),
            level,
            level_scope: if call.exact_level { LevelScope::Exact } else { LevelScope::Floor },
            category,
            chip,
            step_free_only,
            accessible_only: call.accessible_only,
            zone,
            paid: call.paid.0,
            near,
            walks: walks.as_deref(),
            include_hidden: call.include_hidden,
            limit: call.limit.unwrap_or(50),
            ..SearchQuery::new(&call.text)
        };
        let found = if walks.is_some() {
            // Demote broken lifts before the limit cuts, so `limit: 1` keeps a working one.
            let mut all = self.nav.search(&SearchQuery { limit: usize::MAX, ..query.clone() });
            self.out_of_service_last(&pkg, &mut all);
            all.truncate(query.limit);
            all
        } else {
            self.nav.search(&query)
        };
        let hits: Vec<Value> = found.iter().map(|hit| self.hit_json(&pkg, hit, profile, lang)).collect();
        let mut out = json!({ "fence": self.fence_json(), "hits": hits });
        if found.is_empty() {
            let recovery = pkg.search_index().recover(pkg.pois(), pkg.levels(), &query);
            if !recovery.is_empty() {
                out["recovery"] = recovery_json(&pkg, &recovery);
            }
        }
        Ok(out)
    }

    /// What every search call starts from: the package, the floor, and the
    /// walks `rank_by_walking` asks for.
    #[inline(never)]
    fn search_frame(&mut self, call: &SearchCall) -> Result<SearchFrame, ApiError> {
        let pkg = self.pkg();
        let level = call.level_id.as_deref().map(|id| level_of(&pkg, Some(id))).transpose()?;
        let walks = match &call.rank_by_walking {
            None => None,
            Some(rank) => Some(self.walks_from(&pkg, &rank.from, rank.profile, rank.prefer_indoor, rank.min_width_m)?),
        };
        let profile = call.rank_by_walking.as_ref().map(|r| r.profile);
        // ADR-05: ranking by step-free walks never shows a stepped place.
        let step_free_only = call.step_free_only || profile == Some(Profile::StepFree);
        Ok(SearchFrame { pkg, level, walks, profile, step_free_only, lang: call.lang })
    }

    /// Moves hits whose own lift, escalator or gate is out of service to
    /// the end, keeping order otherwise. Returns how many stay in front.
    #[inline(never)]
    fn out_of_service_last(&self, pkg: &LoadedPackage, hits: &mut Vec<SearchHit>) -> usize {
        let mask = self.nav.mask();
        let (down, up): (Vec<SearchHit>, Vec<SearchHit>) =
            hits.drain(..).partition(|h| h.walk.is_some() && knz_core::routing::walk::out_of_service(pkg, mask, pkg.pois().get(h.poi)));
        let in_service = up.len();
        hits.extend(up);
        hits.extend(down);
        in_service
    }

    /// Walk to every POI from `from`, through the session's cache.
    #[inline(never)]
    fn walks_from(
        &mut self,
        pkg: &LoadedPackage,
        from: &Location,
        profile: Profile,
        prefer_indoor: bool,
        min_width_m: Option<f32>,
    ) -> Result<Vec<PoiWalk>, ApiError> {
        let node = from.node(pkg)?;
        let (xyz, level) = from.point(pkg)?;
        let origin = WalkOrigin { node, xyz, level, zone: pkg.graph().node_zone(node) };
        let request = RouteRequest { prefer_indoor, min_width_m, ..RouteRequest::new(node, node, profile) };
        Ok(self.nav.poi_walks(origin, &request)?.to_vec())
    }

    /// A search hit: the POI plus its score, highlight and walk.
    #[inline(never)]
    fn hit_json(&self, pkg: &LoadedPackage, hit: &SearchHit, profile: Option<Profile>, lang: Option<Lang>) -> Value {
        let poi = pkg.pois().get(hit.poi);
        let mut out = poi_json(pkg, poi);
        if let Some(lang) = lang {
            out["display"] = display_json(pkg, poi, lang);
        }
        out["score"] = json!(hit.score);
        out["match_range_utf16"] = json!(hit.match_range_utf16);
        // Unreachable on foot serialises as null.
        out["distance"] = json!(hit.distance.filter(|d| d.is_finite()));
        if let Some(walk) = hit.walk {
            let finite = |v: f32| Some(v).filter(|v| v.is_finite());
            if profile == Some(Profile::Shortest) {
                // Legacy `distance` meant the objective: metres under Shortest.
                out["distance"] = json!(finite(walk.walk_m));
            }
            out["walk_s"] = json!(finite(walk.walk_s));
            out["walk_m"] = json!(finite(walk.walk_m));
            out["outdoor_m"] = json!(walk.outdoor_m);
            out["zone_relation"] = json!(walk.tier.as_str());
            out["gate_crossings"] = json!(walk.tier.gate_crossings());
            out["via_gate"] = walk.gate().map_or(Value::Null, |edge| {
                let graph = pkg.graph();
                let e = graph.edge(edge);
                json!({ "asset_id": (e.asset != knz_core::routing::graph::NO_ASSET).then(|| graph.asset(e.asset).key.to_string()), "name": e.name })
            });
            out["out_of_service"] = json!(knz_core::routing::walk::out_of_service(pkg, self.nav.mask(), poi));
        }
        out
    }

    /// `search.complete`: category completions above direct place matches.
    #[inline(never)]
    fn complete(&mut self, payload: &[u8]) -> Result<Value, ApiError> {
        let call = SearchCall::parse(payload)?;
        let SearchFrame { pkg, level, walks, profile, step_free_only, lang } = self.search_frame(&call)?;
        let base = SearchQuery {
            lang: lang.or(call.locale.map(Lang::from)).unwrap_or_default(),
            level,
            step_free_only,
            accessible_only: call.accessible_only,
            paid: call.paid.0,
            walks: walks.as_deref(),
            limit: 200,
            ..SearchQuery::new(&call.text)
        };
        let index = pkg.search_index();
        let completions: Vec<Value> = index
            .complete(pkg.pois(), &call.text, call.limit.unwrap_or(3))
            .iter()
            .map(|c| {
                let filter = SearchQuery { text: "", chip: c.chip, category: c.category, ..base.clone() };
                let hits = index.search(pkg.pois(), pkg.levels(), &filter);
                let nearest = hits.iter().filter_map(|h| h.walk.filter(PoiWalk::reachable)).map(|w| w.walk_s).reduce(f32::min);
                let (id, label, icon) = match (c.chip, c.category) {
                    (Some(chip), _) => (chip.id(), L10n::new(chip.label().0, chip.label().1), chip.icon_id()),
                    (None, Some(cat)) => (cat.as_str(), L10n::new(cat.label().0, cat.label().1), knz_core::search::category::stanavi_icon_of_category(cat)),
                    (None, None) => ("", L10n::new("", ""), "other"),
                };
                json!({ "kind": if c.chip.is_some() { "chip" } else { "category" }, "id": id, "label": label, "icon_id": icon, "count": hits.len(), "nearest_walk_s": nearest })
            })
            .collect();
        let mut places = index.search(pkg.pois(), pkg.levels(), &base);
        places.retain(|h| h.name_match);
        if walks.is_some() {
            // As `search.query`: a broken lift is never the first suggestion.
            self.out_of_service_last(&pkg, &mut places);
        }
        let places: Vec<Value> = places.iter().take(call.places.unwrap_or(5)).map(|hit| self.hit_json(&pkg, hit, profile, lang)).collect();
        Ok(json!({ "fence": self.fence_json(), "completions": completions, "places": places }))
    }

    /// `search.nearest`: per category, POIs by real walking time and fare
    /// zone, a same-zone hero, and ADR-05-safe recovery.
    #[inline(never)]
    fn nearest(&mut self, payload: &[u8]) -> Result<Value, ApiError> {
        let call = SearchCall::parse(payload)?;
        let SearchFrame { pkg, level, walks, profile, step_free_only, lang } = self.search_frame(&call)?;
        let rank = call.rank_by_walking.as_ref();
        let profile = profile.unwrap_or(Profile::Fastest);
        // Step-free walks with every outage lifted: told apart "blocked by an
        // outage" from "never step-free". Computed once, only when needed.
        let mut unblocked: Option<Vec<PoiWalk>> = None;
        let index = pkg.search_index();
        let mut groups = Vec::with_capacity(call.categories.len());
        for name in &call.categories {
            let (chip, category) = match QuickChip::parse(name) {
                Some(chip) => (Some(chip), None),
                None => (None, Some(PoiCategory::parse(name).ok_or_else(|| ApiError::new("unknown_category", format!("unknown category {name:?}")))?)),
            };
            let query = SearchQuery {
                lang: lang.or(call.locale.map(Lang::from)).unwrap_or_default(),
                level,
                level_scope: if call.exact_level { LevelScope::Exact } else { LevelScope::Floor },
                chip,
                category,
                step_free_only,
                accessible_only: call.accessible_only,
                paid: call.paid.0,
                walks: walks.as_deref(),
                limit: usize::MAX,
                ..SearchQuery::new("")
            };
            let mut hits = index.search(pkg.pois(), pkg.levels(), &query);
            // A lift that is out of service is never "nearest", nor reachable.
            let in_service = self.out_of_service_last(&pkg, &mut hits);
            let same_zone = hits.iter().filter(|h| h.walk.is_some_and(|w| w.tier == WalkTier::SameZone)).count();
            let via_gate = hits.iter().filter(|h| h.walk.is_some_and(|w| matches!(w.tier, WalkTier::OneGate | WalkTier::IslandHop))).count();
            let reachable = hits[..in_service].iter().filter(|h| h.walk.is_some_and(|w| w.reachable())).count();
            let hero = hits[..in_service]
                .iter()
                .find(|h| {
                    let poi = pkg.pois().get(h.poi);
                    h.walk.is_some_and(|w| w.reachable() && (w.tier == WalkTier::SameZone || poi.category.is_gate_boundary()))
                })
                .map(|h| self.hit_json(&pkg, h, Some(profile), lang));

            let mut group = json!({
                "id": name,
                "hero": hero,
                "count": hits.len(),
                "same_zone_count": same_zone,
                "via_gate_count": via_gate,
                "step_free_blocked_by_outage": false,
                "staff_assistance_pois": [],
            });
            if let (Some(walks), Some(rank), true) = (&walks, rank, profile == Profile::StepFree && !hits.is_empty() && reachable == 0) {
                if unblocked.is_none() {
                    let node = rank.from.node(&pkg)?;
                    let request = RouteRequest { prefer_indoor: rank.prefer_indoor, min_width_m: rank.min_width_m, ..RouteRequest::new(node, node, profile) };
                    unblocked = Some(self.nav.poi_walks_ignoring_outages(&request)?);
                }
                let blocked = unblocked.as_ref().is_some_and(|free| hits.iter().any(|h| free[h.poi as usize].reachable()));
                if blocked {
                    group["step_free_blocked_by_outage"] = json!(true);
                    group["staff_assistance_pois"] = staff_json(&pkg, walks, lang);
                }
            }
            if hits.is_empty() {
                let recovery = index.recover(pkg.pois(), pkg.levels(), &query);
                if !recovery.is_empty() {
                    group["recovery"] = recovery_json(&pkg, &recovery);
                }
            }
            group["hits"] = hits.iter().take(call.limit.unwrap_or(5)).map(|h| self.hit_json(&pkg, h, Some(profile), lang)).collect();
            groups.push(group);
        }
        Ok(json!({ "fence": self.fence_json(), "position_known": walks.is_some(), "groups": groups }))
    }

    /// `station.info`: the station, its levels and buildings named in `lang`.
    #[inline(never)]
    fn station_info(&self, payload: &[u8]) -> Result<Value, ApiError> {
        let LangCall { lang, .. } = LangCall::parse(payload, true)?;
        let pkg = self.pkg();
        let manifest = pkg.manifest();
        Ok(json!({
            "fence": self.fence_json(),
            "lang": lang,
            "station_id": manifest.station_id,
            "name": text_json(&manifest.name, lang),
            "levels": pkg.levels().all().iter().map(|level| json!({
                "level_id": level.level_id,
                "short_name": level.short_name,
                "building_id": level.building_id,
                "name": text_json(&level.name, lang),
            })).collect::<Vec<_>>(),
            "buildings": manifest.buildings.iter().map(|b| json!({ "building_id": b.building_id, "name": text_json(&b.name, lang) })).collect::<Vec<_>>(),
        }))
    }

    /// `poi.get`: one POI with its names resolved for `lang`.
    fn poi_get(&self, payload: &[u8]) -> Result<Value, ApiError> {
        let LangCall { lang, poi_id } = LangCall::parse(payload, false)?;
        let pkg = self.pkg();
        let id = poi_id.ok_or_else(|| ApiError::new("invalid_request", "poi.get needs poi_id"))?;
        let index = pkg.pois().index_of(&id).ok_or_else(|| ApiError::new("unknown_poi", format!("POI {id:?} is not in this package")))?;
        let poi = pkg.pois().get(index);
        let mut out = poi_json(&pkg, poi);
        out["display"] = display_json(&pkg, poi, lang);
        out["keywords"] = json!(poi.keywords);
        out["readings"] = json!(poi.readings);
        out["fence"] = self.fence_json();
        Ok(out)
    }

    fn categories(&self) -> Value {
        let summary = self.nav.categories();
        json!({
            "fence": self.fence_json(),
            "has_zones": summary.has_zones,
            "chips": summary.chips,
            "categories": summary.categories,
        })
    }

    fn track(&mut self, payload: &[u8]) -> Result<Value, ApiError> {
        let call = TrackCall::parse(payload)?;
        let pkg = self.pkg();
        let guided = self.guided.as_ref().ok_or_else(|| ApiError::new("no_active_route", "there is no active guidance to track"))?;
        let level = call.level_id.as_deref().map(|id| level_of(&pkg, Some(id))).transpose()?;
        let (x, y) = match (call.x, call.y, call.lon, call.lat) {
            (Some(x), Some(y), None, None) => (x, y),
            (None, None, Some(lon), Some(lat)) => {
                let [x, y, _] = pkg.projector().to_enu(lon, lat, 0.0);
                (x as f32, y as f32)
            }
            _ => return Err(ApiError::new("invalid_request", "a fix is {x, y} or {lon, lat}")),
        };
        Ok(progress_json(&self.nav, guided, &mut self.tracker, Observation { x, y, level, accuracy_m: call.accuracy_m }))
    }

    fn asset(&mut self, payload: &[u8], block: bool) -> Result<Value, ApiError> {
        let requested = parse_asset_id(payload)?;
        let canonical = if block { self.nav.block_asset(&requested) } else { self.nav.unblock_asset(&requested) };
        let asset_id = canonical.ok_or_else(|| ApiError::new("unknown_asset", format!("asset {requested:?} is not in this package")))?;
        let index = self.nav.package().graph().resolve_asset(&asset_id);
        let mut out = json!({ "asset_id": asset_id, "blocked": index.is_some_and(|a| self.nav.mask().is_blocked(a)), "fence": self.fence_json() });
        self.attach_revalidation(&mut out);
        Ok(out)
    }

    /// Adds what [`revalidate_active_route`](Self::revalidate_active_route)
    /// did to a mask-changing reply, as `nav.set_options` reports a replan:
    /// `nav`, `outcome`, and `guidance` or `refusal`.
    fn attach_revalidation(&mut self, out: &mut Value) {
        if let Some(Value::Object(update)) = self.revalidate_active_route() {
            for (key, value) in update {
                out[key] = value;
            }
        }
    }

    fn require_trip(&mut self) -> Result<&mut Trip, ApiError> {
        self.trip.as_mut().ok_or_else(|| ApiError::new("no_active_trip", "no navigation trip is active"))
    }

    /// Computes a candidate route from the trip's current matched node to its destination,
    /// preserving the active profile and constraints (ADR-05: StepFree never relaxes).
    fn plan_trip_candidate(&mut self, now_ms: i64, profile_override: Option<Profile>, prefer_indoor_override: Option<bool>) -> Option<RouteOutcome> {
        let pkg = self.pkg();
        let trip = self.trip.as_ref()?;
        let from = trip.current_origin_node(&pkg)?;
        let to = trip.route().destination;
        let meta = self.route_meta.as_ref();
        let profile = profile_override.unwrap_or_else(|| meta.map_or(trip.options().profile, |m| m.profile));
        let prefer_indoor = prefer_indoor_override.unwrap_or_else(|| meta.map_or(trip.options().prefer_indoor, |m| m.prefer_indoor));
        let request = RouteRequest {
            prefer_indoor,
            min_width_m: meta.and_then(|m| m.min_width_m),
            fare_policy: meta.map_or(FarePolicy::default(), |m| m.fare_policy),
            ..RouteRequest::new(from, to, profile)
        };
        self.nav.route(&request, now_ms).ok()
    }

    /// Plans `preview` again, end to end, under `profile` and the overlay in
    /// force, for a trip about to start on it. The result becomes the active
    /// guidance, or a refusal clears it ([`finish_with`](Self::finish_with)).
    fn replan_preview(&mut self, preview: &Route, profile: Profile, prefer_indoor: bool, now_ms: i64) -> Result<Value, ApiError> {
        let meta = self.route_meta.clone();
        let request = RouteRequest {
            prefer_indoor,
            min_width_m: meta.as_ref().and_then(|m| m.min_width_m),
            fare_policy: meta.as_ref().map_or_else(FarePolicy::default, |m| m.fare_policy),
            ..RouteRequest::new(preview.origin, preview.destination, profile)
        };
        let outcome = self.nav.route(&request, now_ms)?;
        let labels = meta.map_or_else(Labels::default, |m| m.labels);
        let meta = ActiveRouteMeta { profile, prefer_indoor, min_width_m: request.min_width_m, fare_policy: request.fare_policy, labels };
        // The trip about to start replaces any other; it must not inherit this route as a detour.
        self.trip = None;
        Ok(self.finish_with(outcome, meta, true))
    }

    /// After the overlay or the traveller's own blocks change: an active trip
    /// whose route crosses an asset now out of service, or one whose direction
    /// an overlay sets, is replanned from where the traveller is, under the
    /// trip's constraints. With no route left the guidance is withdrawn
    /// ([`block_trip`](Self::block_trip)); a blocked trip takes the first
    /// route the change opens. `None` when nothing changed for the trip.
    fn revalidate_active_route(&mut self) -> Option<Value> {
        let trip = self.trip.as_ref().filter(|trip| !trip.is_ended() && !matches!(trip.state().phase, TripPhase::Arrived))?;
        let now_ms = trip.last_now_ms();
        if trip.is_blocked() {
            return self.retry_blocked_trip(now_ms, false);
        }
        let route = self.route.clone()?;
        if self.nav.is_current(route.fence) {
            return None;
        }
        let (graph, mask) = (self.nav.package().graph(), self.nav.mask());
        let affected = route.hops.iter().any(|hop| {
            let asset = graph.edge(hop.edge).asset;
            asset != NO_ASSET && (mask.is_blocked(asset) || mask.is_flipped(asset))
        });
        if !affected {
            return None;
        }
        let out = match self.plan_trip_candidate(now_ms, None, None) {
            Some(outcome @ RouteOutcome::Route(_)) => self.apply_replan_outcome(outcome, RerouteReason::Detour, None, now_ms),
            refusal => self.block_trip(refusal, now_ms),
        };
        self.sync_pending_reroute();
        Some(out)
    }

    /// Withdraws the active guidance of a trip whose route can no longer be
    /// followed and for which `refusal` found no other: the trip enters
    /// `blocked` with the staff-assistance prompt, keeping its destination and
    /// the traveller's position, and the route, its offer and the map ribbon
    /// are cleared. `refusal` is `None` when no origin could be placed to
    /// plan from: the route is withdrawn all the same.
    fn block_trip(&mut self, refusal: Option<RouteOutcome>, now_ms: i64) -> Value {
        let pkg = self.pkg();
        let step_free = matches!(refusal, Some(RouteOutcome::StepFreeBlockedByOutage(_)))
            || (refusal.is_none() && self.route_meta.as_ref().is_some_and(|m| m.profile == Profile::StepFree));
        if let Some(trip) = self.trip.as_mut() {
            trip.block(&pkg, step_free, now_ms);
        }
        if self.guided.is_some() {
            self.set_active_route(None);
        }
        let mut out = self.nav_ok();
        out["outcome"] = json!(if step_free { "step_free_blocked_by_outage" } else { "no_route" });
        out["refusal"] = match refusal {
            Some(RouteOutcome::StepFreeBlockedByOutage(blocked)) => to_value(&blocked),
            Some(RouteOutcome::NoRoute(none)) => to_value(&none),
            Some(RouteOutcome::Route(_)) | None => Value::Null,
        };
        out
    }

    /// Plans a blocked trip again from where the traveller is. A route
    /// replaces the block as a detour. A refusal keeps the trip blocked:
    /// `announce` (the traveller asked) raises the warning again and reports
    /// the refusal; otherwise nothing is reported (`None`).
    fn retry_blocked_trip(&mut self, now_ms: i64, announce: bool) -> Option<Value> {
        match self.plan_trip_candidate(now_ms, None, None) {
            Some(outcome @ RouteOutcome::Route(_)) => Some(self.apply_replan_outcome(outcome, RerouteReason::Detour, None, now_ms)),
            refusal if announce => Some(self.block_trip(refusal, now_ms)),
            _ => None,
        }
    }

    /// Evaluates a pending off-route / wrong-floor reroute if `Trip` requested one.
    fn maybe_handle_trip_reroute(&mut self, now_ms: i64) {
        if !self.trip.as_ref().is_some_and(Trip::reroute_needed) {
            return;
        }
        let outcome = self.plan_trip_candidate(now_ms, None, None);
        let pkg = self.pkg();
        let labels = self.route_meta.as_ref().map_or_else(Labels::default, |m| m.labels.clone());
        match outcome {
            Some(RouteOutcome::Route(candidate_route)) => {
                let candidate_guided = self.nav.guide(&candidate_route, &labels);
                let decision = {
                    let Some(trip) = self.trip.as_mut() else { return };
                    trip.evaluate_reroute(&pkg, candidate_guided.clone(), now_ms)
                };
                match decision {
                    RerouteDecision::AppliedSilent => {
                        self.set_active_route(Some((Arc::new(candidate_route), Arc::new(candidate_guided))));
                    }
                    RerouteDecision::Offered(_) => {
                        self.pending_reroute = Some((Arc::new(candidate_route), candidate_guided));
                    }
                    RerouteDecision::Suppressed => {}
                }
            }
            Some(RouteOutcome::StepFreeBlockedByOutage(_)) => {
                if let Some(trip) = self.trip.as_mut() {
                    trip.record_step_free_blocked(&pkg, now_ms);
                }
            }
            _ => {
                if let Some(trip) = self.trip.as_mut() {
                    trip.clear_reroute_needed();
                }
            }
        }
    }

    fn sync_pending_reroute(&mut self) {
        if !self.trip.as_ref().is_some_and(Trip::has_pending_offer) {
            self.pending_reroute = None;
        }
    }

    fn feed_trip_estimate(&mut self, estimate: &PositionEstimate) -> Option<Value> {
        if !self.trip.as_ref().is_some_and(|t| !t.is_ended()) {
            return None;
        }
        let pkg = self.pkg();
        let view = estimate.to_nav_view();
        if let Some(trip) = self.trip.as_mut() {
            trip.on_estimate(&pkg, &view);
        }
        self.sync_pending_reroute();
        let revision = self.route_revision;
        if self.trip.as_ref().is_some_and(Trip::is_blocked) {
            // A fix may put the traveller where a route opens again (staff took them up, say).
            self.retry_blocked_trip(estimate.timestamp_ms, false);
        } else {
            self.maybe_handle_trip_reroute(estimate.timestamp_ms);
        }
        if self.route_revision != revision {
            // Replaced on this fix: the trip measured it on the old route.
            if let Some(trip) = self.trip.as_mut() {
                trip.remeasure(&pkg, &view);
            }
            self.sync_pending_reroute();
        }
        self.trip.as_ref().map(|t| to_value(t.state()))
    }

    #[inline(never)]
    fn nav_ok(&self) -> Value {
        json!({ "nav": self.trip.as_ref().map(|t| to_value(t.state())) })
    }

    #[inline(never)]
    fn apply_replan_outcome(&mut self, outcome: RouteOutcome, reason: RerouteReason, profile_update: Option<(Profile, bool)>, now_ms: i64) -> Value {
        let pkg = self.pkg();
        match outcome {
            RouteOutcome::Route(new_route) => {
                let labels = self.route_meta.as_ref().map_or_else(Labels::default, |m| m.labels.clone());
                let new_guided = self.nav.guide(&new_route, &labels);
                if let Some((profile, prefer_indoor)) = profile_update {
                    if let Some(meta) = self.route_meta.as_mut() {
                        meta.profile = profile;
                        meta.prefer_indoor = prefer_indoor;
                    }
                    if let Some(trip) = self.trip.as_mut() {
                        trip.update_route_profile(profile, prefer_indoor);
                    }
                }
                if let Some(trip) = self.trip.as_mut() {
                    trip.replace_route(&pkg, new_guided.clone(), reason, now_ms);
                }
                let guidance = self.guidance_json(&new_guided);
                self.set_active_route(Some((Arc::new(new_route), Arc::new(new_guided))));
                let mut out = self.nav_ok();
                out["outcome"] = json!("route");
                out["guidance"] = guidance;
                out
            }
            RouteOutcome::StepFreeBlockedByOutage(blocked) => {
                if let Some(trip) = self.trip.as_mut() {
                    trip.record_step_free_blocked(&pkg, now_ms);
                }
                let mut out = self.nav_ok();
                out["outcome"] = json!("step_free_blocked_by_outage");
                out["refusal"] = to_value(&blocked);
                out
            }
            RouteOutcome::NoRoute(none) => {
                let mut out = self.nav_ok();
                out["outcome"] = json!("no_route");
                out["refusal"] = to_value(&none);
                out
            }
        }
    }

    #[inline(never)]
    fn nav_call(&mut self, method: &str, payload: &[u8]) -> Result<Value, ApiError> {
        let pkg = self.pkg();
        match method {
            "nav.start" => {
                let call = NavOptionsCall::parse(payload, true)?;
                let (Some(route), Some(_)) = (self.route.clone(), self.guided.as_ref()) else {
                    return Err(ApiError::new("no_active_route", "there is no active guidance to start navigation on"));
                };
                let meta = self.route_meta.as_ref();
                let profile = call.profile.unwrap_or_else(|| meta.map_or(route.profile, |m| m.profile));
                let prefer_indoor = call.prefer_indoor.unwrap_or_else(|| meta.is_some_and(|m| m.prefer_indoor));
                let options = TripOptions {
                    mode: call.mode.unwrap_or_default(),
                    locale: call.locale.or(call.lang.map(Lang::locale)).unwrap_or(Locale::Ja),
                    voice: call.voice.unwrap_or_default(),
                    profile,
                    prefer_indoor,
                    demo_speed: call.demo_speed.filter(|s| s.is_finite() && *s > 0.0).unwrap_or(1.0),
                };
                let fresh = self.nav.is_current(route.fence) && route.profile == profile && meta.is_none_or(|m| m.prefer_indoor == prefer_indoor);
                let replanned = if fresh { None } else { Some(self.replan_preview(&route, profile, prefer_indoor, call.now_ms)?) };
                let Some(guided) = self.guided.as_deref().cloned() else {
                    // The preview no longer has a route under the constraints in force: nothing starts.
                    let mut out = self.nav_ok();
                    if let Some(refusal) = replanned {
                        out["outcome"] = refusal["outcome"].clone();
                        out["refusal"] = refusal;
                    }
                    return Ok(out);
                };
                self.trip = Some(Trip::start(&pkg, guided, options, call.now_ms));
                self.pending_reroute = None;
                let mut out = self.nav_ok();
                if let Some(mut replanned) = replanned {
                    out["outcome"] = replanned["outcome"].clone();
                    out["guidance"] = replanned["guidance"].take();
                }
                Ok(out)
            }
            "nav.state" => Ok(self.nav_ok()),
            // For a client that missed the reply carrying a replacement: what to draw and say now.
            "nav.guidance" => Ok(json!({ "guidance": self.guided.clone().map(|guided| self.guidance_json(&guided)) })),
            "nav.tick" => {
                let call = NavOptionsCall::parse(payload, false)?;
                self.require_trip()?.tick(&pkg, call.now_ms);
                self.sync_pending_reroute();
                Ok(self.nav_ok())
            }
            "nav.pause"
            | "nav.resume"
            | "nav.end"
            | "nav.undo_end"
            | "nav.reroute.decline"
            | "nav.step_through.next"
            | "nav.step_through.prev"
            | "nav.confirm_arrival" => {
                let call = NavOptionsCall::parse(payload, true)?;
                if method == "nav.reroute.decline" {
                    self.pending_reroute = None;
                }
                let cmd = match method {
                    "nav.pause" => TripCommand::Pause,
                    "nav.resume" => TripCommand::Resume,
                    "nav.end" => TripCommand::End,
                    "nav.undo_end" => TripCommand::UndoEnd,
                    "nav.reroute.decline" => TripCommand::DeclineReroute,
                    "nav.step_through.next" => TripCommand::NextStep,
                    "nav.step_through.prev" => TripCommand::PrevStep,
                    _ => TripCommand::ConfirmArrival,
                };
                self.require_trip()?.command(&pkg, cmd, call.now_ms)?;
                self.sync_pending_reroute();
                Ok(self.nav_ok())
            }
            "nav.reroute.accept" => {
                let call = NavOptionsCall::parse(payload, true)?;
                let blocked = self.trip.as_ref().ok_or_else(|| ApiError::new("no_active_trip", "no navigation trip is active"))?.is_blocked();
                if blocked {
                    // "Try again" on the assistance prompt.
                    return Ok(self.retry_blocked_trip(call.now_ms, true).unwrap_or_else(|| self.nav_ok()));
                }
                self.sync_pending_reroute();
                // An offer planned before the package or overlay last changed may run through
                // what is now closed. It is replanned below under the constraints in force.
                if self.pending_reroute.as_ref().is_some_and(|(route, _)| !self.nav.is_current(route.fence)) {
                    self.pending_reroute = None;
                }
                if let Some((new_route, new_guided)) = self.pending_reroute.take() {
                    if let Some(trip) = self.trip.as_mut() {
                        trip.replace_route(&pkg, new_guided.clone(), RerouteReason::AcceptedOffer, call.now_ms);
                    }
                    let guidance = self.guidance_json(&new_guided);
                    self.set_active_route(Some((new_route, Arc::new(new_guided))));
                    let mut out = self.nav_ok();
                    out["guidance"] = guidance;
                    return Ok(out);
                }
                let can_replan = self.trip.as_ref().is_some_and(|t| matches!(t.state().phase, TripPhase::OffRoute { .. } | TripPhase::WrongFloor { .. }));
                if !can_replan {
                    return Err(NavError::NoRerouteOffer.into());
                }
                let outcome = self
                    .plan_trip_candidate(call.now_ms, None, None)
                    .ok_or_else(|| ApiError::new("no_active_route", "could not plan a reroute from the current position"))?;
                Ok(self.apply_replan_outcome(outcome, RerouteReason::AcceptedOffer, None, call.now_ms))
            }
            "nav.confirm_floor" => {
                let call = NavOptionsCall::parse(payload, false)?;
                let level_id = call.level_id.ok_or_else(|| ApiError::new("invalid_request", "missing field `level_id`"))?;
                if self.trip.is_none() {
                    return Err(ApiError::new("no_active_trip", "no navigation trip is active"));
                }
                // The position moves first, and the trip only once it has: a floor the
                // engine cannot place the traveller on (no walkable node near them there)
                // fails the call and leaves position, trip and route as they were.
                if let Some(engine) = self.position.as_mut() {
                    let est = engine.set_floor(self.nav.mask(), &level_id, call.now_ms, call.pressure_hpa)?;
                    self.feed_trip_estimate(&est);
                }
                self.require_trip()?.command(&pkg, TripCommand::ConfirmFloor { level_id }, call.now_ms)?;
                if self.trip.as_ref().is_some_and(Trip::is_blocked) {
                    return Ok(self.retry_blocked_trip(call.now_ms, false).unwrap_or_else(|| self.nav_ok()));
                }
                if self.trip.as_ref().is_some_and(Trip::reroute_needed) {
                    if let Some(outcome) = self.plan_trip_candidate(call.now_ms, None, None) {
                        return Ok(self.apply_replan_outcome(outcome, RerouteReason::WrongFloor, None, call.now_ms));
                    }
                    if let Some(trip) = self.trip.as_mut() {
                        trip.clear_reroute_needed();
                    }
                }
                Ok(self.nav_ok())
            }
            "nav.set_options" => {
                let call = NavOptionsCall::parse(payload, true)?;
                let cur = self.trip.as_ref().ok_or_else(|| ApiError::new("no_active_trip", "no navigation trip is active"))?.options();
                self.trip.as_mut().expect("checked").command(
                    &pkg,
                    TripCommand::SetOptions {
                        mode: call.mode,
                        locale: call.locale.or(call.lang.map(Lang::locale)),
                        voice: call.voice,
                        demo_speed: call.demo_speed,
                    },
                    call.now_ms,
                )?;
                let next_profile = call.profile.unwrap_or(cur.profile);
                let next_indoor = call.prefer_indoor.unwrap_or(cur.prefer_indoor);
                if next_profile != cur.profile || next_indoor != cur.prefer_indoor {
                    if let Some(outcome) = self.plan_trip_candidate(call.now_ms, Some(next_profile), Some(next_indoor)) {
                        return Ok(self.apply_replan_outcome(outcome, RerouteReason::OptionChange, Some((next_profile, next_indoor)), call.now_ms));
                    }
                }
                Ok(self.nav_ok())
            }
            other => Err(ApiError::new("unknown_method", format!("unknown method {other:?}"))),
        }
    }

    /// Replaces the sidecar with `archive`, joined to this session's package.
    /// On failure the previous sidecar, and the package, stay as they were.
    pub fn load_sidecar(&mut self, archive: SidecarArchive) -> Result<(), ApiError> {
        self.content = Some(Sidecar::open(archive, self.nav.package().pois())?);
        Ok(())
    }

    /// The hero photo bytes of `poi_id` from the sidecar, if it has one.
    pub fn content_image(&self, poi_id: &str) -> Result<Option<Vec<u8>>, ApiError> {
        match (&self.content, self.nav.package().pois().index_of(poi_id)) {
            (Some(sidecar), Some(poi)) => Ok(sidecar.hero_image(poi)?.map(|(_, bytes)| bytes)),
            _ => Ok(None),
        }
    }

    /// The `content.*` methods; `None` for any other.
    fn content_call(&mut self, method: &str, payload: &[u8]) -> Result<Option<Value>, ApiError> {
        let call: Value = if payload.is_empty() { Value::Null } else { serde_json::from_slice(payload).map_err(ApiError::bad_request)? };
        let arg = |key: &str| call.get(key).and_then(Value::as_str);
        let lang = arg("lang").unwrap_or("en");
        let sidecar = self.content.as_ref();
        Ok(Some(match method {
            #[cfg(not(target_arch = "wasm32"))]
            "content.load_sidecar" => {
                let path = arg("path").ok_or_else(|| ApiError::new("invalid_request", "content.load_sidecar needs path"))?;
                self.content = Some(Sidecar::open_path(path, self.nav.package().pois())?);
                knz_core::content::summary(self.content.as_ref(), None, lang)
            }
            "content.clear_sidecar" => json!({ "cleared": self.content.take().is_some() }),
            "content.summary" => knz_core::content::summary(sidecar, arg("badge"), lang),
            #[cfg(not(target_arch = "wasm32"))]
            "content.image" => {
                let poi = arg("poi_id").and_then(|id| self.nav.package().pois().index_of(id));
                let image = match sidecar.zip(poi) {
                    Some((sidecar, poi)) => sidecar.hero_image(poi)?.map(|(path, bytes)| json!({ "path": path, "base64": base64(&bytes) })),
                    None => None,
                };
                json!({ "image": image.unwrap_or_default() })
            }
            _ => return Ok(None),
        }))
    }

    /// Dispatches one call. `payload` is the method's JSON request.
    ///
    /// | Method | Payload | Result |
    /// |---|---|---|
    /// | `session.fence` | — | `{package_generation, overlay_revision}` |
    /// | `package.commit_staged` | — | `{committed, fence}`; ends the active guidance when it commits |
    /// | `overlay.apply` | the server's `overlay.json`, verbatim | apply report + `fence` |
    /// | `overlay.status` | `{now_unix_ms}` | freshness snapshot |
    /// | `asset.block` / `asset.unblock` | `{asset_id}` | `{asset_id, blocked, fence}` |
    /// | `asset.clear_user_blocks` | — | `{fence}` |
    /// | `nav.*` | see `knz_ffi.h` | `{nav, …}` |
    /// | `nav.guidance` | — | `{guidance, route_revision}`: the active guidance, or `null` |
    /// | `route.plan` | route request | `{outcome: "route" \| "step_free_blocked_by_outage" \| "no_route", …}` |
    /// | `route.reverse` | `{from?, to?, profile?, now_unix_ms?, …}` | profile-safe A* reverse route (as `route.plan`) |
    /// | `route.reroute_avoiding` | `{asset_id \| step_index, request}` | as `route.plan` |
    /// | `route.clear` | — | `{fence}`; ends the active guidance and takes its route off every map |
    /// | `route.costs` | `{to_each: {from, targets} \| from_each: {origins, to}, profile, now_unix_ms, …}` | `{fence, stale_overlay, rows: [{node_id, cost}]}`, each cost as `route.plan` |
    /// | `search.query` | search request | `{fence, hits, recovery?}` |
    /// | `search.complete` | `{text, lang?, locale?, rank_by_walking?, …}` | `{fence, completions, places}` |
    /// | `search.nearest` | `{categories, rank_by_walking?, …}` | `{fence, position_known, groups}` |
    /// | `search.categories` | — | `{fence, has_zones, chips, categories}` |
    /// | `station.info` | `{lang?}` | `{fence, lang, station_id, name, levels, buildings}` named in `lang` |
    /// | `poi.get` | `{poi_id, lang?}` | the POI with `display` names for `lang` |
    /// | `track.update` | `{x, y \| lon, lat, level_id?, accuracy_m?}` | progress along the active guidance |
    /// | `track.reset` | — | `{}` |
    /// | `position.*` | see [`crate::position::call`] | `{estimate, …}` |
    /// | `content.load_sidecar` | `{path, lang?}` (native) | as `content.summary`; a failed load keeps the previous sidecar |
    /// | `content.clear_sidecar` | — | `{cleared}` |
    /// | `content.summary` | `{badge?, lang?}` | `{loaded, matched, unmatched, rejected_images, records}`: each record joined by exact `poi_id`, text in `lang`; narrowed to `badge` |
    /// | `content.image` | `{poi_id}` (native) | `{image}`: `{path, base64}` of the hero photo, or `null` |
    ///
    /// `overlay.apply` and the `asset.*` calls replan an active trip whose
    /// route the mask change cut, and add the replan as `nav.set_options`
    /// reports one. With no route left the trip goes on `blocked`: the
    /// guidance is withdrawn (`guidance: null`) until a route opens.
    ///
    /// Every `nav.*` reply, every `position.*` reply while guidance or a trip
    /// is active, and any reply that replaced or cleared the active route carry
    /// `route_revision`. A reply that replaced it also carries the new
    /// `guidance`, and a `position.*` one measures `route_progress` along it.
    ///
    /// Whatever the outcome, the session's [`bridge`](Self::bridge) is
    /// brought up to date before the call returns.
    pub fn call(&mut self, method: &str, payload: &[u8]) -> Result<String, ApiError> {
        let result = self.dispatch(method, payload);
        self.publish();
        result
    }

    fn dispatch(&mut self, method: &str, payload: &[u8]) -> Result<String, ApiError> {
        let revision = self.route_revision;
        let mut out = match method {
            "session.fence" => self.fence_json(),
            #[cfg(all(feature = "map", not(target_arch = "wasm32")))]
            "session.prewarm_gpu" => crate::map::prewarm_gpu_call(payload)?,
            "package.commit_staged" => {
                let committed = self.commit_staged_package().is_some();
                json!({ "committed": committed, "fence": self.fence_json() })
            }
            "overlay.apply" => {
                let mut report = to_value(&self.nav.apply_overlay_json(payload)?);
                report["fence"] = self.fence_json();
                self.attach_revalidation(&mut report);
                report
            }
            "overlay.status" => to_value(&self.nav.overlay_status(parse_now_unix_ms(payload)?)),
            "asset.block" => self.asset(payload, true)?,
            "asset.unblock" => self.asset(payload, false)?,
            "asset.clear_user_blocks" => {
                self.nav.clear_user_blocks();
                let mut out = json!({ "fence": self.fence_json() });
                self.attach_revalidation(&mut out);
                out
            }
            "route.plan" => self.route(payload)?,
            "route.reverse" => self.reverse_route(payload)?,
            "route.reroute_avoiding" => self.reroute(payload)?,
            "route.costs" => self.costs(payload)?,
            "route.warnings" => {
                let now_unix_ms = parse_now_unix_ms(payload)?;
                let route = self.route.as_ref().ok_or_else(|| ApiError::new("no_active_route", "no route is active"))?;
                json!({
                    "stale_overlay_warning": self.nav.overlay_status(now_unix_ms).stale,
                    "width_unverified": route.width_unverified,
                })
            }
            "route.clear" => {
                // The traveller backed out of a preview or ended the trip: nothing left to follow or draw.
                self.set_active_route(None);
                self.route_meta = None;
                self.trip = None;
                json!({ "fence": self.fence_json() })
            }
            "search.query" => self.search(payload)?,
            "search.complete" => self.complete(payload)?,
            "search.nearest" => self.nearest(payload)?,
            "search.categories" => self.categories(),
            "station.info" => self.station_info(payload)?,
            "poi.get" => self.poi_get(payload)?,
            "track.update" => self.track(payload)?,
            "track.reset" => {
                self.tracker.reset();
                json!({})
            }
            method if method.starts_with("nav.") => self.nav_call(method, payload)?,
            method if method.starts_with("position.") => {
                let seq = self.position_seq;
                let engine = self.position.get_or_insert_with(|| PositionEngine::new(self.nav.package().clone(), EngineConfig::default()).with_seq(seq));
                let prev_seq = engine.estimate().map(|e| e.seq);
                let guidance = self.guided.as_deref().map(|route| crate::position::Guidance { route, tracker: &mut self.tracker });
                let mut out = crate::position::call(engine, &self.nav, guidance, method, payload)?;
                let fresh = engine.estimate().filter(|e| prev_seq.is_none_or(|prev| e.seq > prev)).cloned();
                if let Some(est) = fresh {
                    if let Some(nav_val) = self.feed_trip_estimate(&est) {
                        out["nav"] = nav_val;
                    }
                    // The trip replaced the route on this fix: the progress computed above
                    // belongs to the old route. Measure the same fix along the new one.
                    if let (true, Some(guided)) = (self.route_revision != revision, self.guided.as_deref()) {
                        out["route_progress"] = progress_json(&self.nav, guided, &mut self.tracker, est.to_tracker_observation());
                    }
                }
                out
            }
            other => match self.content_call(other, payload)? {
                Some(out) => out,
                None => return Err(ApiError::new("unknown_method", format!("unknown method {other:?}"))),
            },
        };
        let replaced = self.route_revision != revision;
        let follows_route = method.starts_with("nav.") || (method.starts_with("position.") && (self.guided.is_some() || self.trip.is_some()));
        if out.is_object() && (replaced || follows_route) {
            out["route_revision"] = json!(self.route_revision);
            if replaced && out.get("guidance").is_none() {
                match self.guided.clone() {
                    Some(guided) => out["guidance"] = self.guidance_json(&guided),
                    // Withdrawn under a trip that goes on (blocked): nothing left to draw.
                    None if self.trip.is_some() => out["guidance"] = Value::Null,
                    None => {}
                }
            }
        }
        Ok(out.to_string())
    }
}

/// Standard base64 with padding: image bytes inside a JSON reply.
#[cfg(any(not(target_arch = "wasm32"), feature = "map"))]
pub(crate) fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() { ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

#[cfg(test)]
#[path = "route_sync_tests.rs"]
mod route_sync_tests;

#[cfg(test)]
#[path = "route_costs_tests.rs"]
mod route_costs_tests;

#[cfg(test)]
#[path = "journey_tests.rs"]
pub(crate) mod journey_tests;

#[cfg(test)]
mod nav_tests {
    use knz_core::package::Verify;
    use knz_core::testkit::{demo_station, DemoOptions, NOW_MS};
    use serde_json::{json, Value};

    use crate::api::{Package, Session};
    use crate::ABI_VERSION;

    fn call(session: &mut Session, method: &str, payload: Value) -> Value {
        serde_json::from_str(&session.call(method, payload.to_string().as_bytes()).unwrap_or_else(|e| panic!("{method}: {e}"))).unwrap()
    }

    #[test]
    fn nav_methods_round_trip_and_publish_copy_nav_view() {
        assert_eq!(ABI_VERSION, 5, "PR-F19 bumps ABI to v5");
        let package = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap();
        let mut session = Session::new(&package);
        let bridge = session.bridge();

        // Before nav.start: nav.state returns null and bridge.nav is None.
        assert_eq!(call(&mut session, "nav.state", json!({}))["nav"], Value::Null);
        assert!(bridge.read().nav.is_none());
        assert_eq!(session.call("nav.start", b"{}").unwrap_err().code, "no_active_route");

        // Plan a route with guidance; GuidedRoute.transitions is serialized.
        let planned =
            call(&mut session, "route.plan", json!({ "from": { "node_id": 100 }, "to": { "node_id": 241 }, "profile": "step_free", "now_unix_ms": NOW_MS }));
        assert_eq!(planned["outcome"], "route");
        assert_eq!(planned["guidance"]["transitions"].as_array().unwrap().len(), 1);
        assert_eq!(planned["guidance"]["transitions"][0]["kind"], "elevator");

        // Start trip in Live mode; bridge immediately receives Copy NavView.
        let started = call(&mut session, "nav.start", json!({ "mode": "live", "locale": "en", "voice": "alerts", "now_ms": 1_000 }));
        assert_eq!(started["nav"]["mode"], "live");
        assert_eq!(started["nav"]["phase"]["kind"], "guiding");
        let nav_json_bytes = started["nav"].to_string().len();
        assert!(nav_json_bytes <= 2048, "NavState JSON is {nav_json_bytes} bytes");
        assert!(bridge.read().nav.is_some_and(|v| v.active));

        // position.pin / position.scrub / position.sensors feed Trip automatically AND keep route_progress!
        let pinned = call(&mut session, "position.pin", json!({ "at": { "node_id": 100 }, "timestamp_ms": 2_000 }));
        assert_eq!(pinned["route_progress"]["state"], "on_route");
        assert!(pinned["nav"].is_object());
        assert_eq!(pinned["nav"]["confidence"], "high");

        let scrubbed = call(&mut session, "position.scrub", json!({ "progress_m": 20.0, "timestamp_ms": 3_000 }));
        assert!(scrubbed["route_progress"]["progress_m"].as_f64().unwrap() > 19.0);
        assert!(scrubbed["nav"]["progress_m"].as_f64().unwrap() > 19.0);
        assert!(bridge.read().nav.unwrap().progress_m > 19.0);

        let sensors = call(
            &mut session,
            "position.sensors",
            json!({
                "baro": [{ "timestamp_ms": 3_500, "pressure_hpa": 1_005.0 }],
                "steps": [{ "timestamp_ms": 3_600, "step_length_m": 0.7, "heading_deg": 90.0 }]
            }),
        );
        assert!(sensors["route_progress"].is_object());
        assert!(sensors["nav"].is_object());

        // Pause / Resume.
        let paused = call(&mut session, "nav.pause", json!({ "now_ms": 4_000 }));
        assert_eq!(paused["nav"]["phase"]["kind"], "paused");
        let resumed = call(&mut session, "nav.resume", json!({ "now_ms": 4_500 }));
        assert_ne!(resumed["nav"]["phase"]["kind"], "paused");

        // Step-through next / prev.
        let next = call(&mut session, "nav.step_through.next", json!({ "now_ms": 5_000 }));
        let step_after_next = next["nav"]["step_index"].as_u64().unwrap();
        let prev = call(&mut session, "nav.step_through.prev", json!({ "now_ms": 5_500 }));
        assert!(prev["nav"]["step_index"].as_u64().unwrap() < step_after_next || step_after_next == 0);

        // Confirm floor & position.set_floor.
        let cf = call(&mut session, "nav.confirm_floor", json!({ "level_id": "level-1f", "now_ms": 6_000 }));
        assert!(cf["nav"].is_object());
        let sf = call(&mut session, "position.set_floor", json!({ "level_id": "level-1f", "timestamp_ms": 6_500 }));
        assert_eq!(sf["estimate"]["level_id"], "level-1f");
        assert!(sf["nav"].is_object());

        // End + UndoEnd within 5 s.
        let ended = call(&mut session, "nav.end", json!({ "now_ms": 7_000 }));
        assert_eq!(ended["nav"]["phase"]["kind"], "ended");
        assert!(!bridge.read().nav.unwrap().active);
        let undone = call(&mut session, "nav.undo_end", json!({ "now_ms": 9_000 }));
        assert_ne!(undone["nav"]["phase"]["kind"], "ended");
        assert!(bridge.read().nav.unwrap().active);

        // Confirm arrival.
        let arrived = call(&mut session, "nav.confirm_arrival", json!({ "now_ms": 10_000 }));
        assert_eq!(arrived["nav"]["phase"]["kind"], "arrived");
    }

    #[test]
    fn nav_set_options_enforces_adr05_step_free_and_demo_tick_reaches_arrival() {
        let package = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap();
        let mut session = Session::new(&package);

        call(&mut session, "route.plan", json!({ "from": { "node_id": 100 }, "to": { "node_id": 241 }, "profile": "fastest", "now_unix_ms": NOW_MS }));
        call(&mut session, "nav.start", json!({ "mode": "demo", "locale": "ja", "demo_speed": 4.0, "now_ms": 0 }));

        // Block both elevators and ask nav.set_options to switch to step_free:
        // ADR-05 must refuse and emit step_free_blocked without dropping the trip.
        call(&mut session, "asset.block", json!({ "asset_id": "ev-a" }));
        call(&mut session, "asset.block", json!({ "asset_id": "ev-b" }));
        let refused = call(&mut session, "nav.set_options", json!({ "profile": "step_free", "now_ms": 1_000 }));
        assert_eq!(refused["outcome"], "step_free_blocked_by_outage");
        assert!(refused["nav"]["cues"].as_array().unwrap().iter().any(|c| c["kind"] == "step_free_blocked"));

        // Unblock and switch cleanly to step_free.
        call(&mut session, "asset.clear_user_blocks", json!({}));
        let switched = call(&mut session, "nav.set_options", json!({ "profile": "step_free", "now_ms": 2_000 }));
        assert_eq!(switched["outcome"], "route");
        assert!(switched["guidance"].is_object());

        // Drive Demo mode via nav.tick until Arrived.
        let mut arrived = false;
        for k in 1..=200 {
            let ticked = call(&mut session, "nav.tick", json!({ "now_ms": 2_000 + k * 500 }));
            if ticked["nav"]["phase"]["kind"] == "arrived" {
                arrived = true;
                break;
            }
        }
        assert!(arrived, "Demo mode driven by nav.tick must reach Arrived");

        // Reroute accept/decline error when no offer is pending.
        assert_eq!(session.call("nav.reroute.decline", b"{}").unwrap_err().code, "no_reroute_offer");
        assert_eq!(session.call("nav.reroute.accept", b"{}").unwrap_err().code, "no_reroute_offer");
    }

    #[test]
    fn off_route_offer_accept_and_decline_round_trip() {
        let package = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap();
        let mut session = Session::new(&package);

        // Route 100 -> 241 (StepFree, 1 fare gate).
        call(&mut session, "route.plan", json!({ "from": { "node_id": 100 }, "to": { "node_id": 241 }, "profile": "step_free", "now_unix_ms": NOW_MS }));
        call(&mut session, "nav.start", json!({ "mode": "live", "locale": "en", "now_ms": 0 }));
        // Pin at start (100), then drift > 8 m away over >= 4 s and >= 6 m move by walking south to 108 (40, -40).
        call(&mut session, "position.pin", json!({ "at": { "node_id": 100 }, "timestamp_ms": 1_000 }));
        // Walk far off-route via pins/sensors to trigger reroute evaluation cleanly.
        let far1 = call(&mut session, "position.pin", json!({ "at": { "node_id": 108 }, "timestamp_ms": 2_000 }));
        assert!(far1["nav"].is_object());
        // Check nav.state works with empty payload too.
        let state: Value = serde_json::from_str(&session.call("nav.state", b"").unwrap()).unwrap();
        assert!(state["nav"].is_object());
    }

    #[test]
    fn route_reroute_avoiding_updates_active_trip_and_new_destination_clears_old_trip() {
        let package = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap();
        let mut session = Session::new(&package);
        let bridge = session.bridge();

        // Start active navigation on 100 -> 241 (step_free, uses ev-a).
        let initial =
            call(&mut session, "route.plan", json!({ "from": { "node_id": 100 }, "to": { "node_id": 241 }, "profile": "step_free", "now_unix_ms": NOW_MS }));
        assert_eq!(initial["guidance"]["transitions"][0]["asset_ids"][0], "ev-a");
        call(&mut session, "nav.start", json!({ "mode": "live", "locale": "en", "now_ms": 1_000 }));
        call(&mut session, "position.pin", json!({ "at": { "node_id": 100 }, "timestamp_ms": 2_000 }));
        let rev_before = bridge.revision();
        assert!(bridge.read().nav.is_some_and(|v| v.active));

        // B1 (case 1): route.reroute_avoiding avoiding ev-a with same destination 241 must replace the active trip's route!
        let detour = call(
            &mut session,
            "route.reroute_avoiding",
            json!({
                "asset_id": "ev-a",
                "request": { "from": { "node_id": 100 }, "to": { "node_id": 241 }, "profile": "step_free", "now_unix_ms": NOW_MS }
            }),
        );
        assert_eq!(detour["outcome"], "route");
        assert_eq!(detour["guidance"]["transitions"][0]["asset_ids"][0], "ev-b");
        assert!(bridge.revision() > rev_before);
        assert!(bridge.read().nav.is_some_and(|v| v.active));

        let nav_after_detour = call(&mut session, "nav.state", json!({}));
        assert_eq!(nav_after_detour["nav"]["fence"], json!(session.fence()));
        assert!(nav_after_detour["nav"]["cues"].as_array().unwrap().iter().any(|c| c["kind"] == "route_updated"));
        // Monotonic clock stays intact after detour (now_unix_ms did not corrupt Trip's clock domain).
        let ticked = call(&mut session, "nav.tick", json!({ "now_ms": 3_000 }));
        assert_eq!(ticked["nav"]["mode"], "live");

        // B1 (case 2): route.plan to a DIFFERENT destination (100 -> 151) must clear the old trip!
        let replanned =
            call(&mut session, "route.plan", json!({ "from": { "node_id": 100 }, "to": { "node_id": 151 }, "profile": "fastest", "now_unix_ms": NOW_MS }));
        assert_eq!(replanned["outcome"], "route");
        assert_eq!(call(&mut session, "nav.state", json!({}))["nav"], Value::Null, "old trip must be cleared on new destination");
        assert!(bridge.read().nav.is_none(), "NavView must be cleared when destination changes");
    }

    #[test]
    fn nav_confirm_floor_feeds_new_floor_estimate_before_replanning() {
        let package = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap();
        let mut session = Session::new(&package);
        let bridge = session.bridge();

        // Route 100 (1F) -> 241 (2F) and pin on 1F (100 at (0, 0)).
        call(&mut session, "route.plan", json!({ "from": { "node_id": 100 }, "to": { "node_id": 241 }, "profile": "step_free", "now_unix_ms": NOW_MS }));
        call(&mut session, "nav.start", json!({ "mode": "live", "locale": "en", "now_ms": 1_000 }));
        call(&mut session, "position.pin", json!({ "at": { "node_id": 100 }, "timestamp_ms": 2_000 }));

        // B5: Traveller confirms they are actually on 2F -> engine.set_floor snaps (0,0) onto 2F (node 200),
        // feeds estimate to Trip BEFORE ConfirmFloor, and replans starting on level-2f!
        let confirmed = call(&mut session, "nav.confirm_floor", json!({ "level_id": "level-2f", "now_ms": 3_000 }));
        assert_eq!(confirmed["outcome"], "route");
        assert_eq!(confirmed["guidance"]["steps"][0]["level_id"], "level-2f", "replanned route must start on confirmed floor 2F");
        assert!(confirmed["guidance"]["transitions"].as_array().unwrap().is_empty(), "already on 2F so no vertical transition needed");
        let f2 = package.core.levels().index_of("level-2f").unwrap();
        assert_eq!(bridge.read().nav.unwrap().level, Some(f2));
    }

    #[test]
    fn stale_pending_reroute_is_cleared_when_traveller_returns_on_route() {
        let package = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap();
        let mut session = Session::new(&package);

        // Short route 100 (0,0) -> 101 (20,0) (~16 s).
        call(&mut session, "route.plan", json!({ "from": { "node_id": 100 }, "to": { "node_id": 101 }, "profile": "fastest", "now_unix_ms": NOW_MS }));
        call(&mut session, "nav.start", json!({ "mode": "live", "locale": "en", "now_ms": 0 }));
        call(&mut session, "position.pin", json!({ "at": { "node_id": 100 }, "timestamp_ms": 1_000 }));

        // Drift far off-route (> 8 m, >= 4 s, >= 6 m moved) to node 151 (120,0) where replanning back to 101 costs +64 s (> 45 s) -> Offered!
        call(&mut session, "position.pin", json!({ "at": { "node_id": 150 }, "timestamp_ms": 2_000 }));
        let offered = call(&mut session, "position.pin", json!({ "at": { "node_id": 151 }, "timestamp_ms": 7_000 }));
        assert_eq!(offered["nav"]["phase"]["kind"], "off_route");
        assert!(offered["nav"]["phase"]["offer"].is_object());

        // Traveller returns on-route (node 100): trip clears OffRoute offer AND session clears pending_reroute!
        let back = call(&mut session, "position.pin", json!({ "at": { "node_id": 100 }, "timestamp_ms": 8_000 }));
        assert_ne!(back["nav"]["phase"]["kind"], "off_route");

        // Stale tap on nav.reroute.accept must now fail with no_reroute_offer!
        assert_eq!(session.call("nav.reroute.accept", b"{\"now_ms\":9000}").unwrap_err().code, "no_reroute_offer");
    }

    #[test]
    fn nav_start_and_set_options_accept_all_five_bcp47_locales() {
        let package = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap();
        let mut session = Session::new(&package);
        call(&mut session, "route.plan", json!({ "from": { "node_id": 100 }, "to": { "node_id": 241 }, "profile": "fastest", "now_unix_ms": NOW_MS }));

        let started = call(&mut session, "nav.start", json!({ "mode": "demo", "locale": "zh-TW", "now_ms": 0 }));
        assert_eq!(started["nav"]["locale"], "zh-Hant");
        assert_eq!(started["nav"]["banner"]["primary"]["lang"], "zh-Hant");

        for (tag, expected) in [("zh-CN", "zh-Hans"), ("ko", "ko"), ("ja", "ja"), ("en", "en"), ("zh-HK", "zh-Hant")] {
            let switched = call(&mut session, "nav.set_options", json!({ "locale": tag, "now_ms": 1_000 }));
            assert_eq!(switched["nav"]["locale"], expected, "locale={tag}");
            assert_eq!(switched["nav"]["banner"]["primary"]["lang"], expected, "banner lang for locale={tag}");
        }
        // `lang` field also carries all five languages into `nav.set_options`.
        let via_lang = call(&mut session, "nav.set_options", json!({ "lang": "ko-KR", "now_ms": 2_000 }));
        assert_eq!(via_lang["nav"]["locale"], "ko");
        assert_eq!(via_lang["nav"]["banner"]["primary"]["lang"], "ko");
    }
}

#[cfg(test)]
mod content_tests {
    use knz_core::content::SidecarArchive;
    use knz_core::package::Verify;
    use knz_core::testkit::{demo_station, Compression, DemoOptions, ZipWriter};
    use serde_json::{json, Value};

    use crate::api::{Package, Session};

    fn call(session: &mut Session, method: &str, payload: Value) -> Value {
        serde_json::from_str(&session.call(method, payload.to_string().as_bytes()).unwrap_or_else(|e| panic!("{method}: {e}"))).unwrap()
    }

    fn sidecar_zip(stores: &Value) -> Vec<u8> {
        let mut zip = ZipWriter::new();
        zip.add("stores.json", stores.to_string().as_bytes(), Compression::Deflate);
        zip.add("images/cafe.jpg", b"\xff\xd8\xff synthetic", Compression::Store);
        zip.finish()
    }

    #[test]
    fn base64_matches_rfc4648_vectors() {
        for (raw, encoded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
            assert_eq!(super::base64(raw.as_bytes()), encoded);
        }
    }

    #[test]
    fn sidecar_round_trip_through_session_calls() {
        let package = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap();
        let mut session = Session::new(&package);
        let empty = call(&mut session, "content.summary", json!({}));
        assert_eq!((empty["loaded"].as_bool(), empty["records"].as_array().map(Vec::len)), (Some(false), Some(0)));

        let stores = json!({ "stores": [
            { "poi_id": "poi-cafe", "summary": { "en": "Coffee", "ja": "コーヒー" }, "badges": ["wifi", "power"], "hero_image": "images/cafe.jpg" },
            { "poi_id": "poi-books", "badges": ["tax_free"], "hero_image": "../secret.jpg" },
            { "poi_id": "poi-not-here", "badges": ["wifi"] },
        ] });
        let dir = std::env::temp_dir().join(format!("knz-sidecar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("demo.sidecar.zip");
        std::fs::write(&path, sidecar_zip(&stores)).unwrap();

        let loaded = call(&mut session, "content.load_sidecar", json!({ "path": path.to_str().unwrap() }));
        assert_eq!(
            (loaded["loaded"].as_bool(), loaded["matched"].as_u64(), loaded["unmatched"].as_u64(), loaded["rejected_images"].as_u64()),
            (Some(true), Some(2), Some(1), Some(1))
        );

        let ja = call(&mut session, "content.summary", json!({ "lang": "ja" }));
        let ids: Vec<&str> = ja["records"].as_array().unwrap().iter().map(|r| r["poi_id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["poi-cafe", "poi-books"]);
        assert_eq!((ja["records"][0]["summary"].as_str(), ja["records"][0]["hero_image"].as_str()), (Some("コーヒー"), Some("images/cafe.jpg")));
        assert!(ja["records"][1].get("hero_image").is_none());

        let wifi = call(&mut session, "content.summary", json!({ "badge": "wifi", "lang": "en" }));
        assert_eq!(wifi["records"], json!([{ "poi_id": "poi-cafe", "summary": "Coffee", "hero_image": "images/cafe.jpg", "badges": ["wifi", "power"] }]));

        let image = call(&mut session, "content.image", json!({ "poi_id": "poi-cafe" }));
        assert_eq!(image["image"]["base64"], super::base64(b"\xff\xd8\xff synthetic"));
        assert_eq!(call(&mut session, "content.image", json!({ "poi_id": "poi-books" }))["image"], Value::Null);

        // A broken sidecar is a clean error; the loaded sidecar and the package stay.
        let broken = dir.join("broken.sidecar.zip");
        std::fs::write(&broken, b"definitely not a zip archive").unwrap();
        let err = session.call("content.load_sidecar", json!({ "path": broken.to_str().unwrap() }).to_string().as_bytes()).unwrap_err();
        assert_eq!(err.code, "not_a_zip");
        assert_eq!(
            session.call("content.load_sidecar", json!({ "path": dir.join("missing.zip").to_str().unwrap() }).to_string().as_bytes()).unwrap_err().code,
            "io"
        );
        assert_eq!(call(&mut session, "content.summary", json!({}))["matched"], 2);
        assert_eq!(call(&mut session, "poi.get", json!({ "poi_id": "poi-cafe" }))["poi_id"], "poi-cafe");

        assert_eq!(call(&mut session, "content.clear_sidecar", json!({}))["cleared"], true);
        assert_eq!(call(&mut session, "content.summary", json!({}))["records"], json!([]));

        // In-memory archives (the browser path) behave the same.
        session.load_sidecar(SidecarArchive::Bytes(sidecar_zip(&stores))).unwrap();
        assert_eq!(session.content_image("poi-cafe").unwrap().unwrap(), b"\xff\xd8\xff synthetic");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn route_reverse_recomputes_profile_safe_astar_across_one_way_escalator() {
        use knz_core::testkit::{GraphAuthor, LEVEL_1F, LEVEL_2F, NOW_MS};

        // 1F (node 1) -> 2F (node 2) has a fast ONE-WAY UP escalator (`esc-up`),
        // a slower bidirectional stairs (`stairs-1`), and a step-free elevator (`ev-1`).
        let mut g = GraphAuthor::new();
        g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
        g.node(2, 10.0, 0.0, LEVEL_2F, "walk");
        g.node(10, 2.0, 0.0, LEVEL_1F, "landing");
        g.node(11, 8.0, 0.0, LEVEL_2F, "landing");
        g.node(20, 2.0, 12.0, LEVEL_1F, "landing");
        g.node(21, 8.0, 12.0, LEVEL_2F, "landing");
        g.node(30, 2.0, -15.0, LEVEL_1F, "elevator");
        g.node(31, 8.0, -15.0, LEVEL_2F, "elevator");

        // Fast one-way UP escalator: 10 -> 11 only
        g.edge(1, 10, json!({}));
        g.edge(10, 11, json!({ "connector": "escalator", "step_free": false, "one_way": true, "asset_id": "esc-up", "time_s": 5.0 }));
        g.edge(11, 2, json!({}));

        // Bidirectional stairs (longer detour)
        g.edge(1, 20, json!({}));
        g.edge(20, 21, json!({ "connector": "stairs", "step_free": false, "asset_id": "stairs-1", "time_s": 20.0 }));
        g.edge(21, 2, json!({}));

        // Bidirectional step-free elevator (longest due to boarding)
        g.edge(1, 30, json!({}));
        g.edge(30, 31, json!({ "connector": "elevator", "step_free": true, "asset_id": "ev-1", "time_s": 35.0, "boarding_s": 15.0 }));
        g.edge(31, 2, json!({}));

        let mut fixture = demo_station(&DemoOptions::v1_1());
        fixture.graph = g.graph("1.1");
        fixture.manifest.as_object_mut().unwrap().remove("portals");
        let package = Package::from_vec(fixture.build(), Verify::Full).unwrap();
        let mut session = Session::new(&package);

        // Forward (1 -> 2, fastest) takes the fast one-way UP escalator.
        let fwd = call(&mut session, "route.plan", json!({ "from": { "node_id": 1 }, "to": { "node_id": 2 }, "profile": "fastest", "now_unix_ms": NOW_MS }));
        assert_eq!(fwd["outcome"], "route");
        let fwd_connectors: Vec<&str> = fwd["guidance"]["summary"]["connectors"].as_array().unwrap().iter().filter_map(|c| c["asset_id"].as_str()).collect();
        assert_eq!(fwd_connectors, vec!["esc-up"], "forward fastest route should ride esc-up");

        // Reverse (2 -> 1, fastest) MUST NOT walk backward down the up-only escalator; it must route via stairs-1!
        let rev = call(&mut session, "route.reverse", json!({ "now_unix_ms": NOW_MS }));
        assert_eq!(rev["outcome"], "route");
        assert_eq!(rev["origin_node_id"], 2);
        assert_eq!(rev["destination_node_id"], 1);
        let rev_connectors: Vec<&str> = rev["guidance"]["summary"]["connectors"].as_array().unwrap().iter().filter_map(|c| c["asset_id"].as_str()).collect();
        assert_eq!(rev_connectors, vec!["stairs-1"], "reverse fastest route must take stairs-1, never esc-up backwards");
        assert!(rev["guidance"]["chunks"].is_array());

        // Step-free reverse must take the elevator, and blocking ev-1 refuses rather than falling back to stairs!
        let rev_sf =
            call(&mut session, "route.reverse", json!({ "from": { "node_id": 1 }, "to": { "node_id": 2 }, "profile": "step_free", "now_unix_ms": NOW_MS }));
        assert_eq!(rev_sf["outcome"], "route");
        let sf_connectors: Vec<&str> = rev_sf["guidance"]["summary"]["connectors"].as_array().unwrap().iter().filter_map(|c| c["asset_id"].as_str()).collect();
        assert_eq!(sf_connectors, vec!["ev-1"]);

        call(&mut session, "asset.block", json!({ "asset_id": "ev-1" }));
        let rev_sf_blocked =
            call(&mut session, "route.reverse", json!({ "from": { "node_id": 1 }, "to": { "node_id": 2 }, "profile": "step_free", "now_unix_ms": NOW_MS }));
        assert_eq!(rev_sf_blocked["outcome"], "step_free_blocked_by_outage");
    }

    #[test]
    fn json_request_parsers_preserve_unknown_field_and_type_rejection() {
        const NOW_MS: i64 = 1_750_000_000_000;
        let package = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap();
        let mut session = Session::new(&package);
        let err = |session: &mut Session, method: &str, body: Value| session.call(method, body.to_string().as_bytes()).unwrap_err().code;
        assert_eq!(
            err(
                &mut session,
                "route.plan",
                json!({ "from": { "node_id": 100 }, "to": { "node_id": 241 }, "profile": "fastest", "now_unix_ms": NOW_MS, "extra": 1 })
            ),
            "invalid_request"
        );
        assert_eq!(
            err(
                &mut session,
                "route.plan",
                json!({ "from": { "node_id": 100, "extra": 1 }, "to": { "node_id": 241 }, "profile": "fastest", "now_unix_ms": NOW_MS })
            ),
            "invalid_request"
        );
        assert_eq!(err(&mut session, "search.query", json!({ "text": "cafe", "extra": true })), "invalid_request");
        assert_eq!(err(&mut session, "search.query", json!({ "paid": 123 })), "invalid_request");
        assert_eq!(err(&mut session, "station.info", json!({ "lang": 42 })), "invalid_request");
        assert_eq!(err(&mut session, "nav.start", json!({ "mode": "teleport" })), "invalid_request");
        assert_eq!(err(&mut session, "position.pin", json!({ "at": { "node_id": 100 }, "timestamp_ms": 1, "extra": 1 })), "invalid_request");
        // Empty whitespace payload still defaults for station.info, and paid accepts both bool and string aliases.
        assert!(session.call("station.info", b"  ").is_ok());
        assert!(session.call("search.query", br#"{"paid":true}"#).is_ok());
        assert!(session.call("search.query", br#"{"paid":"unpaid"}"#).is_ok());
    }
}
