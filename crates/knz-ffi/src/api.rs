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

use knz_core::guidance::tracker::{Observation, RouteTracker, TrackerConfig};
use knz_core::guidance::{GuidedRoute, Labels};
use knz_core::package::levels::LevelIdx;
use knz_core::package::manifest::{L10n, Locale};
use knz_core::package::poi::Poi;
use knz_core::package::{GlbRange, GlbSlice, LoadedPackage, OpenOptions, Verify};
use knz_core::routing::graph::NodeIdx;
use knz_core::routing::overlay::OverlayError;
use knz_core::routing::spatial::LevelScope;
use knz_core::routing::{FarePolicy, Fence, Profile, Route, RouteError, RouteOutcome, RouteRequest};
use knz_core::search::category::{stanavi_icon_of_poi, PoiCategory, QuickChip};
use knz_core::search::{Near, PaidFilter, SearchQuery};
use knz_core::session::{DetourError, NavSession};
use knz_core::PackageError;
use knz_position::{EngineConfig, PositionEngine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::bridge::{BridgeEstimate, MapBridge, MapBridgeState};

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
        Self::new("unknown_node", error.to_string())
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
            DetourError::Route(_) => "unknown_node",
        };
        Self::new(code, error.to_string())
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
            name_ja: manifest.name.ja.clone(),
            name_en: manifest.name.en.clone(),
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
                "ordinal": level.ordinal,
                "z_m": level.z_m,
                "floor": level.group,
                "in_manifest": level.in_manifest,
            })).collect::<Vec<_>>(),
            // One entry per distinct floor mesh; buildings sharing a storey share an entry.
            "floors": levels.groups().iter().map(|group| json!({
                "short_name": group.short_name,
                "z_m": group.z_m,
                "canonical_level_id": level_id(group.canonical_level),
                "level_ids": group.members.iter().map(|&m| level_id(m)).collect::<Vec<_>>(),
                "glb": (!group.glb_path.is_empty()).then(|| self.mesh(&group.glb_path)),
            })).collect::<Vec<_>>(),
            "circulation_glb": manifest.entries.circulation_glb.as_deref().map(|path| self.mesh(path)),
            "circulation_spec": manifest.entries.circulation_spec,
            "circulation_fallback_glb": manifest.entries.circulation_fallback_glb.as_deref().map(|path| self.mesh(path)),
            "prop_instances": manifest.entries.prop_instances,
            "asset_catalog_version": manifest.asset_catalog_version,
            "mesh_encoding": manifest.mesh_encoding,
            "context_glb": manifest.entries.context_glb.as_deref().map(|path| self.mesh(path)),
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
    })
}

/// A place, given whichever way the host knows it.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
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
    #[serde(default)]
    exact_level: bool,
    max_distance_m: Option<f32>,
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

#[derive(Debug, Deserialize)]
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

#[derive(Debug, Default, Deserialize)]
struct LabelsIn {
    origin: Option<LabelIn>,
    destination: Option<LabelIn>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RouteCall {
    from: Location,
    to: Location,
    profile: Profile,
    #[serde(default)]
    prefer_indoor: bool,
    min_width_m: Option<f32>,
    #[serde(default)]
    fare_policy: FarePolicy,
    now_unix_ms: i64,
    /// Attach turn-by-turn guidance to a successful route (default true).
    #[serde(default = "default_true")]
    guidance: bool,
    #[serde(default)]
    labels: LabelsIn,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RerouteCall {
    /// Block this asset and replan from `request.from`…
    asset_id: Option<String>,
    /// …or block the connector of this step of the active guidance and
    /// replan from where that step begins (`request.from` is ignored).
    step_index: Option<usize>,
    request: RouteCall,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WalkingRank {
    from: Location,
    #[serde(default = "default_rank_profile")]
    profile: Profile,
}

fn default_rank_profile() -> Profile {
    Profile::Fastest
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NearIn {
    at: Location,
    radius_m: Option<f32>,
}

/// Accepts `"all" | "paid" | "free"` (plus `"unpaid"` alias) or boolean `true`/`false`.
#[derive(Debug, Clone, Copy, Default)]
struct PaidIn(PaidFilter);

impl<'de> Deserialize<'de> for PaidIn {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl serde::de::Visitor<'_> for Visitor {
            type Value = PaidIn;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(r#""all", "paid", "free", or a boolean"#)
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> {
                Ok(PaidIn(if v { PaidFilter::Paid } else { PaidFilter::Free }))
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                match v.trim().to_ascii_lowercase().as_str() {
                    "" | "all" => Ok(PaidIn(PaidFilter::All)),
                    "paid" => Ok(PaidIn(PaidFilter::Paid)),
                    "free" | "unpaid" => Ok(PaidIn(PaidFilter::Free)),
                    other => Err(E::unknown_variant(other, &["all", "paid", "free"])),
                }
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchCall {
    #[serde(default)]
    text: String,
    locale: Option<Locale>,
    level_id: Option<String>,
    #[serde(default)]
    exact_level: bool,
    /// Quick-chip id (`cafe`, `ticket_office`), canonical (`nursing_room`) or raw (`mothersroom`) category name.
    category: Option<String>,
    #[serde(default)]
    step_free_only: bool,
    #[serde(default)]
    accessible_only: bool,
    fare_zone_id: Option<String>,
    /// `"all" | "paid" | "free"` or boolean (`true` = paid, `false` = free). No-op when the package has no zones.
    #[serde(default)]
    paid: PaidIn,
    near: Option<NearIn>,
    /// Rank by walking cost from a place instead of straight-line distance.
    rank_by_walking: Option<WalkingRank>,
    #[serde(default)]
    include_hidden: bool,
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TrackCall {
    x: Option<f32>,
    y: Option<f32>,
    lon: Option<f64>,
    lat: Option<f64>,
    level_id: Option<String>,
    accuracy_m: Option<f32>,
}

#[derive(Debug, Deserialize)]
struct AssetCall {
    asset_id: String,
}

#[derive(Debug, Deserialize)]
struct NowCall {
    now_unix_ms: i64,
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
    guided: Option<GuidedRoute>,
    /// The route `guided` was built from: what a map draws. Set and cleared with it.
    route: Option<Arc<Route>>,
    tracker: RouteTracker,
    /// Built on the first `position.*` call (`O(nodes + edges)`).
    position: Option<PositionEngine>,
    /// Last estimate sequence number of engines this session has dropped:
    /// a rebuilt engine continues from it, so `seq` never repeats.
    position_seq: u64,
    bridge: MapBridge,
}

impl Session {
    pub fn new(package: &Package) -> Self {
        let nav = NavSession::new(package.core.clone());
        let bridge = MapBridge::new(nav.fence());
        Self { nav, guided: None, route: None, tracker: RouteTracker::new(TrackerConfig::default()), position: None, position_seq: 0, bridge }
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
        self.bridge.publish(MapBridgeState {
            revision: 0,
            fence,
            route: self.route.clone(),
            route_progress_m: if self.route.is_some() { self.tracker.progress_m() as f32 } else { 0.0 },
            estimate: self.position.as_ref().and_then(PositionEngine::estimate).map(BridgeEstimate::from),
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
        self.guided = None;
        self.route = None;
        self.tracker.reset();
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

    /// Serialises an outcome. With `call.guidance` a route becomes the active
    /// guidance and a refusal ends it; without, the outcome is only reported.
    fn finish(&mut self, outcome: RouteOutcome, call: RouteCall) -> Value {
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
            RouteOutcome::Route(route) if call.guidance => {
                let defaults = Labels::default();
                let labels = Labels {
                    origin: call.labels.origin.map_or(defaults.origin, L10n::from),
                    destination: call.labels.destination.map_or(defaults.destination, L10n::from),
                };
                let guided = self.nav.guide(&route, &labels);
                out["guidance"] = to_value(&guided);
                self.guided = Some(guided);
                // Kept, not consumed: the map draws the ribbon from the route itself.
                self.route = Some(Arc::new(route));
                self.tracker.reset();
            }
            // A refusal ends the active guidance: there is nothing safe to follow.
            RouteOutcome::StepFreeBlockedByOutage(_) | RouteOutcome::NoRoute(_) if call.guidance => (self.guided, self.route) = (None, None),
            // Planned without guidance (a preview): the trip in progress carries on, whatever the preview found.
            RouteOutcome::Route(_) | RouteOutcome::StepFreeBlockedByOutage(_) | RouteOutcome::NoRoute(_) => {}
        }
        out
    }

    fn route(&mut self, payload: &[u8]) -> Result<Value, ApiError> {
        let call: RouteCall = parse(payload)?;
        let request = self.request(&call)?;
        let outcome = self.nav.route(&request, call.now_unix_ms)?;
        Ok(self.finish(outcome, call))
    }

    fn reroute(&mut self, payload: &[u8]) -> Result<Value, ApiError> {
        let RerouteCall { asset_id, step_index, request: call } = parse(payload)?;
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

    fn search(&mut self, payload: &[u8]) -> Result<Value, ApiError> {
        let call: SearchCall = parse(payload)?;
        let pkg = self.pkg();
        let level = call.level_id.as_deref().map(|id| level_of(&pkg, Some(id))).transpose()?;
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
        let costs = match &call.rank_by_walking {
            None => None,
            Some(rank) => {
                let from = rank.from.node(&pkg)?;
                Some(self.nav.costs_from(&RouteRequest::new(from, from, rank.profile))?)
            }
        };
        let query = SearchQuery {
            locale: call.locale.unwrap_or(Locale::Ja),
            level,
            level_scope: if call.exact_level { LevelScope::Exact } else { LevelScope::Floor },
            category,
            chip,
            step_free_only: call.step_free_only,
            accessible_only: call.accessible_only,
            zone,
            paid: call.paid.0,
            near,
            node_costs: costs.as_deref(),
            include_hidden: call.include_hidden,
            limit: call.limit.unwrap_or(50),
            ..SearchQuery::new(&call.text)
        };
        let hits: Vec<Value> = self
            .nav
            .search(&query)
            .iter()
            .map(|hit| {
                let mut out = poi_json(&pkg, pkg.pois().get(hit.poi));
                out["score"] = json!(hit.score);
                out["match_range_utf16"] = json!(hit.match_range_utf16);
                // Unreachable on foot serialises as null.
                out["distance"] = json!(hit.distance.filter(|d| d.is_finite()));
                out
            })
            .collect();
        Ok(json!({ "fence": self.fence_json(), "hits": hits }))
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
        let call: TrackCall = parse(payload)?;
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
        let call: AssetCall = parse(payload)?;
        let canonical = if block { self.nav.block_asset(&call.asset_id) } else { self.nav.unblock_asset(&call.asset_id) };
        let asset_id = canonical.ok_or_else(|| ApiError::new("unknown_asset", format!("asset {:?} is not in this package", call.asset_id)))?;
        let index = self.nav.package().graph().resolve_asset(&asset_id);
        Ok(json!({ "asset_id": asset_id, "blocked": index.is_some_and(|a| self.nav.mask().is_blocked(a)), "fence": self.fence_json() }))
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
    /// | `route.plan` | route request | `{outcome: "route" \| "step_free_blocked_by_outage" \| "no_route", …}` |
    /// | `route.reroute_avoiding` | `{asset_id \| step_index, request}` | as `route.plan` |
    /// | `route.clear` | — | `{fence}`; ends the active guidance and takes its route off every map |
    /// | `search.query` | search request | `{fence, hits}` |
    /// | `search.categories` | — | `{fence, has_zones, chips, categories}` |
    /// | `track.update` | `{x, y \| lon, lat, level_id?, accuracy_m?}` | progress along the active guidance |
    /// | `track.reset` | — | `{}` |
    /// | `position.*` | see [`crate::position::call`] | `{estimate, …}` |
    ///
    /// Whatever the outcome, the session's [`bridge`](Self::bridge) is
    /// brought up to date before the call returns.
    pub fn call(&mut self, method: &str, payload: &[u8]) -> Result<String, ApiError> {
        let result = self.dispatch(method, payload);
        self.publish();
        result
    }

    fn dispatch(&mut self, method: &str, payload: &[u8]) -> Result<String, ApiError> {
        let out = match method {
            "session.fence" => self.fence_json(),
            "package.commit_staged" => {
                let committed = self.commit_staged_package().is_some();
                json!({ "committed": committed, "fence": self.fence_json() })
            }
            "overlay.apply" => {
                let mut report = to_value(&self.nav.apply_overlay_json(payload)?);
                report["fence"] = self.fence_json();
                report
            }
            "overlay.status" => to_value(&self.nav.overlay_status(parse::<NowCall>(payload)?.now_unix_ms)),
            "asset.block" => self.asset(payload, true)?,
            "asset.unblock" => self.asset(payload, false)?,
            "asset.clear_user_blocks" => {
                self.nav.clear_user_blocks();
                json!({ "fence": self.fence_json() })
            }
            "route.plan" => self.route(payload)?,
            "route.reroute_avoiding" => self.reroute(payload)?,
            "route.clear" => {
                // The traveller backed out of a preview or ended the trip: nothing left to follow or draw.
                (self.guided, self.route) = (None, None);
                self.tracker.reset();
                json!({ "fence": self.fence_json() })
            }
            "search.query" => self.search(payload)?,
            "search.categories" => self.categories(),
            "track.update" => self.track(payload)?,
            "track.reset" => {
                self.tracker.reset();
                json!({})
            }
            method if method.starts_with("position.") => {
                let seq = self.position_seq;
                let engine = self.position.get_or_insert_with(|| PositionEngine::new(self.nav.package().clone(), EngineConfig::default()).with_seq(seq));
                let guidance = self.guided.as_ref().map(|route| crate::position::Guidance { route, tracker: &mut self.tracker });
                crate::position::call(engine, &self.nav, guidance, method, payload)?
            }
            other => return Err(ApiError::new("unknown_method", format!("unknown method {other:?}"))),
        };
        Ok(out.to_string())
    }
}
