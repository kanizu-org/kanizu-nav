//! `.knznav` v1.4 `3d/connector_views.json` reader and zero-schema fallback.
//!
//! Parses per-connector cutaway framing metadata (Kanizu PR #826,
//! `schema_version == 1`), converts coordinates once at package load into
//! world glTF Y-up space (`+X` east, `+Y` up above `manifest.anchor.elev_m`,
//! `-Z` north), and indexes views by `asset_id` and `edge_keys` for O(1)
//! lookup with zero per-frame allocations.
//!
//! When a package omits `3d/connector_views.json`, [`ConnectorViews::synthesize_from_package`]
//! builds deterministic fallback views directly from the package's routing
//! graph and level elevations.

use std::cmp::Ordering;
use std::collections::HashMap;

use knz_core::package::levels::LevelIdx;
use knz_core::package::LoadedPackage;
use knz_core::routing::graph::{AssetIdx, ConnectorKind};
use serde_json::{Map, Value};

use crate::circulation::CAB_HEIGHT_M;
use crate::error::SceneError;
use crate::math::{vec3, Aabb, Vec3};
use crate::mesh::LEVEL_EPS;

/// Default archive path for connector cutaway views.
pub const CONNECTOR_VIEWS_ENTRY: &str = "3d/connector_views.json";
/// Expected coordinate frame identifier (matching `3d/circulation_spec.json`).
pub const COORDINATE_FRAME: &str = "local_z_up_m";
/// Supported `connector_views.json` schema version.
pub const SCHEMA_VERSION: u32 = 1;
/// Default downward cutaway pitch angle in degrees.
pub const DEFAULT_PITCH_DEG: f32 = 34.0;

/// Vertical connector class carried by `3d/connector_views.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConnectorViewKind {
    Elevator,
    Escalator,
    Stairs,
    Ramp,
}

impl ConnectorViewKind {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "elevator" => Some(Self::Elevator),
            "escalator" => Some(Self::Escalator),
            "stairs" => Some(Self::Stairs),
            "ramp" => Some(Self::Ramp),
            _ => None,
        }
    }

    pub fn from_core(kind: ConnectorKind) -> Option<Self> {
        match kind {
            ConnectorKind::Elevator => Some(Self::Elevator),
            ConnectorKind::Escalator => Some(Self::Escalator),
            ConnectorKind::Stairs => Some(Self::Stairs),
            ConnectorKind::Ramp => Some(Self::Ramp),
            ConnectorKind::MovingWalkway | ConnectorKind::Other => None,
        }
    }

    pub fn to_core(self) -> ConnectorKind {
        match self {
            Self::Elevator => ConnectorKind::Elevator,
            Self::Escalator => ConnectorKind::Escalator,
            Self::Stairs => ConnectorKind::Stairs,
            Self::Ramp => ConnectorKind::Ramp,
        }
    }
}

/// True when `frame.z` explicitly declares datum-absolute elevations (e.g.
/// vertical-datum `tp_m`) rather than `up_m_above_anchor_elev_m`.
fn z_is_datum_absolute(z: Option<&str>) -> bool {
    matches!(z, Some("tp_m" | "up_m_tp" | "z_m_tp" | "elevation_m" | "datum_m" | "absolute_m"))
}

/// Provenance of a [`ConnectorView`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConnectorViewSource {
    /// Authored in `3d/connector_views.json`.
    Authored,
    /// Synthesized deterministically from graph geometry & level elevations.
    Synthesized,
}

/// One landing endpoint converted into world glTF Y-up coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectorEndpoint {
    pub level_id: String,
    pub ordinal: i32,
    /// World Y elevation in real metres (relative to `manifest.anchor.elev_m`,
    /// matching [`FloorAsset::y`](crate::assets::FloorAsset::y)).
    pub y_m: f32,
    /// World glTF Y-up position: `vec3(east, y_m, -north)`.
    pub world: Vec3,
}

/// One connector stop converted into world glTF Y-up elevation.
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectorStop {
    pub level_id: String,
    pub ordinal: i32,
    /// World Y elevation in real metres (relative to `manifest.anchor.elev_m`).
    pub y_m: f32,
    /// Outward cab door compass bearing (`0 = N, 90 = E`), normalized to `[0, 360)`.
    pub door_bearing_deg: Option<f32>,
}

/// One vertical connector's cutaway framing metadata in world glTF Y-up space.
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectorView {
    pub asset_id: String,
    pub kind: ConnectorViewKind,
    pub edge_keys: Vec<String>,
    pub lower: ConnectorEndpoint,
    pub upper: ConnectorEndpoint,
    /// World glTF Y-up AABB enclosing the connector.
    pub bounds: Aabb,
    /// World glTF Y-up focus point for the cutaway camera.
    pub target: Vec3,
    pub fit_radius_m: f32,
    pub pitch_deg: f32,
    /// Compass bearing the cutaway camera looks along (`0 = N, 90 = E`), if authored or derived.
    pub view_bearing_deg: Option<f32>,
    /// Compass bearing along `lower -> upper`, if horizontal run is non-zero.
    pub travel_bearing_deg: Option<f32>,
    pub view_basis: Option<String>,
    pub ends_from: Option<String>,
    /// Stops sorted bottom-up by `y_m`.
    pub stops: Vec<ConnectorStop>,
    pub source: ConnectorViewSource,
}

impl ConnectorView {
    /// Finds the stop matching `level_id`, falling back to elevation match within `LEVEL_EPS`.
    pub fn stop_for(&self, level_id: &str, y_m: f32) -> Option<&ConnectorStop> {
        self.stops.iter().find(|s| s.level_id == level_id).or_else(|| self.stops.iter().find(|s| (s.y_m - y_m).abs() <= LEVEL_EPS))
    }
}

/// Indexed collection of [`ConnectorView`]s for a station, built once at load.
#[derive(Debug, Clone, Default)]
pub struct ConnectorViews {
    views: Vec<ConnectorView>,
    by_asset_id: HashMap<String, usize>,
    by_edge_key: HashMap<String, usize>,
    authored: bool,
}

/// Small-list stable insertion sort (typically 2–10 stops/rings/floors) to avoid
/// monomorphizing `slice::sort_by`'s driftsort into Wasm/native binaries.
pub(crate) fn insertion_sort_by<T>(slice: &mut [T], mut cmp: impl FnMut(&T, &T) -> Ordering) {
    for i in 1..slice.len() {
        let mut j = i;
        while j > 0 && cmp(&slice[j], &slice[j - 1]).is_lt() {
            slice.swap(j - 1, j);
            j -= 1;
        }
    }
}

fn req_str<'a>(obj: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    obj.get(key).and_then(Value::as_str).ok_or_else(|| format!("{key}: expected string"))
}

fn opt_str<'a>(obj: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().map(Some).ok_or_else(|| format!("{key}: expected string")),
    }
}

fn req_i32(obj: &Map<String, Value>, key: &str) -> Result<i32, String> {
    obj.get(key).and_then(Value::as_i64).and_then(|n| i32::try_from(n).ok()).ok_or_else(|| format!("{key}: expected integer"))
}

fn val_f32(v: &Value, key: &str) -> Result<f32, String> {
    let x = v.as_f64().map(|n| n as f32).ok_or_else(|| format!("{key}: expected number"))?;
    if !x.is_finite() {
        return Err(format!("{key}: must be finite"));
    }
    Ok(x)
}

fn req_f32(obj: &Map<String, Value>, key: &str) -> Result<f32, String> {
    val_f32(obj.get(key).ok_or_else(|| format!("{key}: missing"))?, key)
}

fn opt_f32(obj: &Map<String, Value>, key: &str) -> Result<Option<f32>, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => val_f32(v, key).map(Some),
    }
}

fn req_obj<'a>(obj: &'a Map<String, Value>, key: &str) -> Result<&'a Map<String, Value>, String> {
    obj.get(key).and_then(Value::as_object).ok_or_else(|| format!("{key}: expected object"))
}

fn req_vec3(obj: &Map<String, Value>, key: &str) -> Result<[f32; 3], String> {
    let arr = obj.get(key).and_then(Value::as_array).ok_or_else(|| format!("{key}: expected [x, y, z]"))?;
    if arr.len() != 3 {
        return Err(format!("{key}: expected 3 elements"));
    }
    Ok([val_f32(&arr[0], key)?, val_f32(&arr[1], key)?, val_f32(&arr[2], key)?])
}

fn parse_endpoint(obj: &Map<String, Value>, key: &str, z_shift: f32) -> Result<ConnectorEndpoint, String> {
    let ep = req_obj(obj, key)?;
    let level_id = req_str(ep, "level_id")?;
    if level_id.is_empty() {
        return Err(format!("{key}.level_id: must not be empty"));
    }
    let ordinal = req_i32(ep, "ordinal")?;
    let z_m = req_f32(ep, "z_m")?;
    let at = ep.get("at").and_then(Value::as_array).ok_or_else(|| format!("{key}.at: expected [east, north(, up)]"))?;
    if at.len() != 2 && at.len() != 3 {
        return Err(format!("{key}.at: expected 2 or 3 elements"));
    }
    let east = val_f32(&at[0], "at[0]")?;
    let north = val_f32(&at[1], "at[1]")?;
    if at.len() == 3 {
        let _ = val_f32(&at[2], "at[2]")?;
    }
    Ok(ConnectorEndpoint { level_id: level_id.to_owned(), ordinal, y_m: z_m + z_shift, world: local_to_world(east, north, z_m, z_shift) })
}

/// Normalizes a compass bearing into `[0, 360)`.
pub(crate) fn normalize_bearing_deg(deg: f32) -> f32 {
    let b = deg.rem_euclid(360.0);
    if b >= 360.0 || b == 0.0 {
        0.0
    } else {
        b
    }
}

/// Compass bearing (`0 = N, 90 = E`) from world point `a` to `b`, if horizontally separated by `>= 0.25 m`.
pub(crate) fn horizontal_bearing_deg(a: Vec3, b: Vec3) -> Option<f32> {
    let d_east = b.x - a.x;
    let d_north = -(b.z - a.z);
    if d_east.hypot(d_north) < 0.25 {
        return None;
    }
    Some(normalize_bearing_deg(d_east.atan2(d_north).to_degrees()))
}

fn local_to_world(east: f32, north: f32, z_m: f32, z_shift: f32) -> Vec3 {
    vec3(east, z_m + z_shift, -north)
}

impl ConnectorViews {
    /// Parses and validates `3d/connector_views.json` (`schema_version == 1`),
    /// converting all coordinates into world glTF Y-up space.
    ///
    /// `anchor_elev_m` is `manifest.anchor.elev_m`; when `frame.z` explicitly
    /// declares datum-absolute elevations (e.g. `"tp_m"`), `anchor_elev_m` is
    /// subtracted so every world Y aligns with [`FloorAsset::y`](crate::assets::FloorAsset::y).
    /// Under the standard Kanizu PR #826 contract (`z: "up_m_above_anchor_elev_m"`,
    /// `same_as: "3d/circulation_spec.json"`), elevations are already relative
    /// to `anchor.elev_m`.
    pub fn parse(entry: &str, bytes: &[u8], anchor_elev_m: f64) -> Result<Self, SceneError> {
        Self::parse_inner(bytes, anchor_elev_m).map_err(|msg| SceneError::schema(entry, msg))
    }

    fn parse_inner(bytes: &[u8], anchor_elev_m: f64) -> Result<Self, String> {
        let root: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let obj = root.as_object().ok_or_else(|| "expected JSON object".to_owned())?;

        let schema_version = obj
            .get("schema_version")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| "schema_version: expected integer".to_owned())?;
        if schema_version != SCHEMA_VERSION {
            return Err(format!("schema_version: expected {SCHEMA_VERSION}, found {schema_version}"));
        }
        if let Some(cf) = opt_str(obj, "coordinate_frame")? {
            if cf != COORDINATE_FRAME {
                return Err(format!("coordinate_frame: expected \"{COORDINATE_FRAME}\", found {cf:?}"));
            }
        }
        let frame_z = match obj.get("frame") {
            None | Some(Value::Null) => None,
            Some(v) => opt_str(v.as_object().ok_or_else(|| "frame: expected object".to_owned())?, "z")?,
        };
        if !anchor_elev_m.is_finite() {
            return Err("anchor.elev_m must be finite".to_owned());
        }
        let z_shift = if z_is_datum_absolute(frame_z) { -(anchor_elev_m as f32) } else { 0.0 };

        let raw_views: &[Value] = match obj.get("views") {
            None => &[],
            Some(v) => v.as_array().ok_or_else(|| "views: expected array".to_owned())?.as_slice(),
        };

        let mut views = Vec::with_capacity(raw_views.len());
        for (i, item) in raw_views.iter().enumerate() {
            let v = item.as_object().ok_or_else(|| format!("views[{i}]: expected object"))?;
            let asset_id = req_str(v, "asset_id")?;
            if asset_id.is_empty() {
                return Err(format!("views[{i}]: asset_id must not be empty"));
            }
            let kind_str = req_str(v, "kind")?;
            let kind = ConnectorViewKind::parse(kind_str).ok_or_else(|| format!("views[{i}]: unknown kind {kind_str:?}"))?;

            let edge_keys = match v.get("edge_keys") {
                None => Vec::new(),
                Some(ek) => ek
                    .as_array()
                    .ok_or_else(|| format!("views[{i}]: edge_keys must be array"))?
                    .iter()
                    .map(|k| k.as_str().map(str::to_owned).ok_or_else(|| format!("views[{i}]: edge_keys entry must be string")))
                    .collect::<Result<Vec<_>, _>>()?,
            };

            let lower = parse_endpoint(v, "lower", z_shift)?;
            let upper = parse_endpoint(v, "upper", z_shift)?;

            let b = req_obj(v, "bounds")?;
            let bmin = req_vec3(b, "min")?;
            let bmax = req_vec3(b, "max")?;
            if bmin[0] > bmax[0] || bmin[1] > bmax[1] || bmin[2] > bmax[2] {
                return Err(format!("views[{i}] ({asset_id:?}): bounds.min must be <= bounds.max"));
            }
            // North maps to -Z, so world min.z = -bounds.max[1] and max.z = -bounds.min[1].
            let bounds = Aabb { min: vec3(bmin[0], bmin[2] + z_shift, -bmax[1]), max: vec3(bmax[0], bmax[2] + z_shift, -bmin[1]) };

            let target_raw = req_vec3(v, "target")?;
            let target = local_to_world(target_raw[0], target_raw[1], target_raw[2], z_shift);

            let fit_radius_m = req_f32(v, "fit_radius_m")?;
            if fit_radius_m <= 0.0 {
                return Err(format!("views[{i}] ({asset_id:?}): fit_radius_m must be positive"));
            }
            let pitch_deg = match v.get("pitch_deg") {
                None => DEFAULT_PITCH_DEG,
                Some(pv) => val_f32(pv, "pitch_deg")?,
            };
            let view_bearing_deg = opt_f32(v, "view_bearing_deg")?.map(normalize_bearing_deg);
            let travel_bearing_deg = opt_f32(v, "travel_bearing_deg")?.map(normalize_bearing_deg);
            let view_basis = opt_str(v, "view_basis")?.map(str::to_owned);
            let ends_from = opt_str(v, "ends_from")?.map(str::to_owned);

            let raw_stops: &[Value] = match v.get("stops") {
                None => &[],
                Some(sv) => sv.as_array().ok_or_else(|| format!("views[{i}]: stops must be array"))?.as_slice(),
            };
            let mut stops = Vec::with_capacity(raw_stops.len());
            for (si, s_val) in raw_stops.iter().enumerate() {
                let s = s_val.as_object().ok_or_else(|| format!("views[{i}]: stops[{si}] must be object"))?;
                let level_id = req_str(s, "level_id")?;
                if level_id.is_empty() {
                    return Err(format!("views[{i}]: stops[{si}].level_id must not be empty"));
                }
                let ordinal = req_i32(s, "ordinal")?;
                let z_m = req_f32(s, "z_m")?;
                let door_bearing_deg = opt_f32(s, "door_bearing_deg")?.map(normalize_bearing_deg);
                stops.push(ConnectorStop { level_id: level_id.to_owned(), ordinal, y_m: z_m + z_shift, door_bearing_deg });
            }
            insertion_sort_by(&mut stops, |a, b| a.y_m.total_cmp(&b.y_m).then_with(|| a.ordinal.cmp(&b.ordinal)));

            views.push(ConnectorView {
                asset_id: asset_id.to_owned(),
                kind,
                edge_keys,
                lower,
                upper,
                bounds,
                target,
                fit_radius_m,
                pitch_deg,
                view_bearing_deg,
                travel_bearing_deg,
                view_basis,
                ends_from,
                stops,
                source: ConnectorViewSource::Authored,
            });
        }

        Ok(Self::from_views(views, true))
    }

    /// Loads `3d/connector_views.json` from `pkg` when present, falling back
    /// deterministically to [`Self::synthesize_from_package`] when absent.
    ///
    /// Malformed JSON or schema errors in an existing archive entry return `Err`.
    pub fn from_package(pkg: &LoadedPackage, warnings: &mut Vec<String>) -> Result<Self, SceneError> {
        let manifest_path = pkg.manifest().entries.connector_views.as_deref();
        let entry_path = match manifest_path {
            Some(path) => {
                if pkg.archive().get(path).is_some() {
                    Some(path)
                } else {
                    warnings.push(format!("connector views entry missing from archive: {path}"));
                    None
                }
            }
            None => pkg.archive().get(CONNECTOR_VIEWS_ENTRY).map(|_| CONNECTOR_VIEWS_ENTRY),
        };
        if let Some(path) = entry_path {
            let bytes = pkg.read_text_entry(path)?;
            Self::parse(path, &bytes, pkg.manifest().anchor.elev_m)
        } else {
            Ok(Self::synthesize_from_package(pkg))
        }
    }

    /// Deterministic zero-schema fallback: synthesizes a [`ConnectorView`] for
    /// every vertical connector asset in `pkg.graph()`.
    pub fn synthesize_from_package(pkg: &LoadedPackage) -> Self {
        let graph = pkg.graph();
        let levels = pkg.levels();
        let datum = pkg.manifest().anchor.elev_m;
        let level_y = |lvl: LevelIdx| (levels.get(levels.canonical(lvl)).z_m - datum) as f32;

        let mut views = Vec::new();
        for (idx, asset) in graph.assets().iter().enumerate() {
            let asset_idx = idx as AssetIdx;
            let Some(kind) = asset.connector.and_then(ConnectorViewKind::from_core) else { continue };
            let edges = graph.asset_edges(asset_idx);
            if edges.is_empty() {
                continue;
            }

            let mut edge_keys: Vec<String> = Vec::new();
            let mut raw_bounds = Aabb::EMPTY;
            let mut lower_pick: Option<(LevelIdx, f32, Vec3)> = None;
            let mut upper_pick: Option<(LevelIdx, f32, Vec3)> = None;
            let mut stop_map: Vec<(LevelIdx, f32, Option<f32>)> = Vec::new();

            let mut record_stop = |lvl: LevelIdx, y: f32, bearing: Option<f32>| {
                let canon = levels.canonical(lvl);
                if let Some(entry) = stop_map.iter_mut().find(|(l, _, _)| *l == canon) {
                    if entry.2.is_none() {
                        entry.2 = bearing.map(normalize_bearing_deg);
                    }
                } else {
                    stop_map.push((canon, y, bearing.map(normalize_bearing_deg)));
                }
            };

            for &edge_idx in edges {
                let edge = graph.edge(edge_idx);
                if let Some(key) = edge.key.as_deref() {
                    if !edge_keys.iter().any(|k| k == key) {
                        edge_keys.push(key.to_owned());
                    }
                }
                let from_lvl = graph.node_level(edge.from);
                let to_lvl = graph.node_level(edge.to);
                let from_y = level_y(from_lvl);
                let to_y = level_y(to_lvl);
                let from_w = Vec3::from_enu(graph.node_xyz(edge.from));
                let to_w = Vec3::from_enu(graph.node_xyz(edge.to));
                let from_snap = vec3(from_w.x, from_y, from_w.z);
                let to_snap = vec3(to_w.x, to_y, to_w.z);

                raw_bounds.grow(from_snap);
                raw_bounds.grow(to_snap);
                for &via in graph.edge_via_xyz(edge_idx) {
                    raw_bounds.grow(Vec3::from_enu(via));
                }

                for (lvl, y, pt, bearing) in [(from_lvl, from_y, from_snap, edge.start_bearing_deg), (to_lvl, to_y, to_snap, edge.end_bearing_deg)] {
                    if lower_pick.is_none_or(|(_, ly, _)| y < ly) {
                        lower_pick = Some((lvl, y, pt));
                    }
                    if upper_pick.is_none_or(|(_, uy, _)| y > uy) {
                        upper_pick = Some((lvl, y, pt));
                    }
                    if kind == ConnectorViewKind::Elevator {
                        record_stop(lvl, y, bearing);
                    }
                }
            }

            let (Some((lo_lvl, lo_y, lo_pt)), Some((hi_lvl, hi_y, hi_pt))) = (lower_pick, upper_pick) else {
                continue;
            };
            if levels.same_floor(lo_lvl, hi_lvl) && (hi_y - lo_y).abs() <= LEVEL_EPS {
                continue;
            }

            // Expand raw node polyline bounds into physical connector enclosure volume.
            let (pad_xz, head_y) = match kind {
                ConnectorViewKind::Elevator => (1.1, CAB_HEIGHT_M),
                ConnectorViewKind::Escalator | ConnectorViewKind::Stairs | ConnectorViewKind::Ramp => (0.9, 1.0),
            };
            let bounds = Aabb {
                min: vec3(raw_bounds.min.x - pad_xz, raw_bounds.min.y.min(lo_y), raw_bounds.min.z - pad_xz),
                max: vec3(raw_bounds.max.x + pad_xz, raw_bounds.max.y.max(hi_y) + head_y, raw_bounds.max.z + pad_xz),
            };
            let target = bounds.center();
            let fit_radius_m = (bounds.extent().length() * 0.5).max(3.5);

            insertion_sort_by(&mut stop_map, |a, b| a.1.total_cmp(&b.1));
            let stops: Vec<ConnectorStop> = stop_map
                .into_iter()
                .map(|(lvl, y_m, door_bearing_deg)| {
                    let info = levels.get(lvl);
                    ConnectorStop { level_id: info.level_id.clone(), ordinal: info.ordinal, y_m, door_bearing_deg }
                })
                .collect();

            let travel_bearing_deg = horizontal_bearing_deg(lo_pt, hi_pt);
            let (view_bearing_deg, view_basis) = match kind {
                ConnectorViewKind::Elevator => {
                    let door = stops.iter().find_map(|s| s.door_bearing_deg);
                    (door.map(|b| normalize_bearing_deg(b + 180.0)), door.map(|_| "door".to_owned()))
                }
                ConnectorViewKind::Escalator | ConnectorViewKind::Stairs | ConnectorViewKind::Ramp => {
                    (travel_bearing_deg.map(|b| normalize_bearing_deg(b - 90.0)), travel_bearing_deg.map(|_| "open_side".to_owned()))
                }
            };

            let lo_info = levels.get(levels.canonical(lo_lvl));
            let hi_info = levels.get(levels.canonical(hi_lvl));
            views.push(ConnectorView {
                asset_id: asset.key.to_string(),
                kind,
                edge_keys,
                lower: ConnectorEndpoint { level_id: lo_info.level_id.clone(), ordinal: lo_info.ordinal, y_m: lo_y, world: lo_pt },
                upper: ConnectorEndpoint { level_id: hi_info.level_id.clone(), ordinal: hi_info.ordinal, y_m: hi_y, world: hi_pt },
                bounds,
                target,
                fit_radius_m,
                pitch_deg: DEFAULT_PITCH_DEG,
                view_bearing_deg,
                travel_bearing_deg,
                view_basis,
                ends_from: Some("graph".to_owned()),
                stops,
                source: ConnectorViewSource::Synthesized,
            });
        }

        Self::from_views(views, false)
    }

    fn from_views(views: Vec<ConnectorView>, authored: bool) -> Self {
        let mut by_asset_id = HashMap::with_capacity(views.len());
        let mut by_edge_key = HashMap::new();
        for (idx, view) in views.iter().enumerate() {
            by_asset_id.entry(view.asset_id.clone()).or_insert(idx);
            for key in &view.edge_keys {
                by_edge_key.entry(key.clone()).or_insert(idx);
            }
        }
        Self { views, by_asset_id, by_edge_key, authored }
    }

    pub fn len(&self) -> usize {
        self.views.len()
    }

    pub fn is_empty(&self) -> bool {
        self.views.is_empty()
    }

    /// True when loaded from an authored `3d/connector_views.json`; false when
    /// synthesized from graph geometry (zero-schema fallback) or empty.
    pub fn is_authored(&self) -> bool {
        self.authored
    }

    pub fn views(&self) -> &[ConnectorView] {
        &self.views
    }

    pub fn get(&self, index: usize) -> Option<&ConnectorView> {
        self.views.get(index)
    }

    /// O(1) lookup by `asset_id`.
    pub fn by_asset_id(&self, asset_id: &str) -> Option<&ConnectorView> {
        self.by_asset_id.get(asset_id).map(|&i| &self.views[i])
    }

    /// O(1) lookup by graph edge key (`edges[].key`).
    pub fn by_edge_key(&self, edge_key: &str) -> Option<&ConnectorView> {
        self.by_edge_key.get(edge_key).map(|&i| &self.views[i])
    }

    /// Fallback lookup matching a pair of levels (in either vertical direction)
    /// and optional connector kind.
    pub fn by_level_pair(&self, level_a: &str, level_b: &str, kind: Option<ConnectorViewKind>) -> Option<&ConnectorView> {
        self.views.iter().find(|v| {
            let kind_ok = kind.is_none_or(|k| v.kind == k);
            let direct = (v.lower.level_id == level_a && v.upper.level_id == level_b) || (v.lower.level_id == level_b && v.upper.level_id == level_a);
            let via_stops = v.stops.iter().any(|s| s.level_id == level_a) && v.stops.iter().any(|s| s.level_id == level_b);
            kind_ok && (direct || via_stops)
        })
    }

    /// Resolves the best matching [`ConnectorView`] in O(1) by `asset_ids`,
    /// falling back to `edge_keys`, and finally to `(from_level_id, to_level_id, kind)`.
    pub fn resolve(
        &self,
        asset_ids: &[String],
        edge_keys: &[&str],
        from_level_id: &str,
        to_level_id: &str,
        kind: Option<ConnectorViewKind>,
    ) -> Option<&ConnectorView> {
        for id in asset_ids {
            if let Some(view) = self.by_asset_id(id) {
                return Some(view);
            }
        }
        for key in edge_keys {
            if let Some(view) = self.by_edge_key(key) {
                if kind.is_none_or(|k| view.kind == k) {
                    return Some(view);
                }
            }
        }
        self.by_level_pair(from_level_id, to_level_id, kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_json() -> serde_json::Value {
        serde_json::json!({
            "schema_version": 1,
            "coordinate_frame": "local_z_up_m",
            "frame": {
                "same_as": "3d/circulation_spec.json",
                "origin": "manifest.anchor",
                "x": "east_m",
                "y": "north_m",
                "z": "up_m_above_anchor_elev_m"
            },
            "views": [
                {
                    "asset_id": "elevator:b1:ev-1",
                    "kind": "elevator",
                    "edge_keys": ["ek-ev-1", "ek-ev-2"],
                    "lower": { "level_id": "lvl-b2f", "ordinal": -2, "z_m": -9.0, "at": [10.0, 20.0] },
                    "upper": { "level_id": "lvl-2f", "ordinal": 1, "z_m": 4.5, "at": [10.0, 20.0] },
                    "stops": [
                        { "level_id": "lvl-2f", "ordinal": 1, "z_m": 4.5, "door_bearing_deg": 200.0 },
                        { "level_id": "lvl-b2f", "ordinal": -2, "z_m": -9.0, "door_bearing_deg": 20.0 }
                    ],
                    "bounds": { "min": [8.5, 18.5, -9.0], "max": [11.5, 21.5, 7.0] },
                    "target": [10.0, 20.0, -1.0],
                    "fit_radius_m": 8.5,
                    "view_bearing_deg": 20.0,
                    "view_basis": "door",
                    "pitch_deg": 34.0
                },
                {
                    "asset_id": "escalator:b1:esc-1",
                    "kind": "escalator",
                    "edge_keys": ["ek-esc-1"],
                    "lower": { "level_id": "lvl-b1f", "ordinal": -1, "z_m": -4.5, "at": [30.0, 10.0, -4.5] },
                    "upper": { "level_id": "lvl-1f", "ordinal": 0, "z_m": 0.0, "at": [40.0, 10.0, 0.0] },
                    "bounds": { "min": [29.0, 9.0, -4.5], "max": [41.0, 11.0, 0.0] },
                    "target": [35.0, 10.0, -2.25],
                    "fit_radius_m": 6.5,
                    "travel_bearing_deg": 90.0,
                    "view_bearing_deg": 0.0,
                    "view_basis": "open_side",
                    "pitch_deg": 34.0
                },
                {
                    "asset_id": "stair:b1:st-1",
                    "kind": "stairs",
                    "lower": { "level_id": "lvl-1f", "ordinal": 0, "z_m": 0.0, "at": [-5.0, -15.0] },
                    "upper": { "level_id": "lvl-2f", "ordinal": 1, "z_m": 4.5, "at": [-5.0, -5.0] },
                    "bounds": { "min": [-7.0, -16.0, 0.0], "max": [-3.0, -4.0, 4.5] },
                    "target": [-5.0, -10.0, 2.25],
                    "fit_radius_m": 7.0,
                    "ends_from": "edge",
                    "pitch_deg": 34.0
                }
            ]
        })
    }

    #[test]
    fn parses_all_kinds_both_at_arities_and_indexes_o1() {
        let bytes = serde_json::to_vec(&sample_json()).unwrap();
        let views = ConnectorViews::parse(CONNECTOR_VIEWS_ENTRY, &bytes, 0.0).unwrap();
        assert!(views.is_authored());
        assert_eq!(views.len(), 3);

        let ev = views.by_asset_id("elevator:b1:ev-1").unwrap();
        assert_eq!(ev.kind, ConnectorViewKind::Elevator);
        assert_eq!(ev.source, ConnectorViewSource::Authored);
        // Stops sorted bottom-up regardless of JSON order.
        assert_eq!(ev.stops.len(), 2);
        assert_eq!(ev.stops[0].level_id, "lvl-b2f");
        assert_eq!(ev.stops[0].door_bearing_deg, Some(20.0));
        assert_eq!(ev.stops[1].level_id, "lvl-2f");
        assert_eq!(ev.stops[1].door_bearing_deg, Some(200.0));
        // World space: (east, north, up) -> (east, up, -north).
        assert_eq!(ev.target, vec3(10.0, -1.0, -20.0));
        assert_eq!(ev.bounds.min, vec3(8.5, -9.0, -21.5));
        assert_eq!(ev.bounds.max, vec3(11.5, 7.0, -18.5));
        // O(1) lookup by edge key.
        assert_eq!(views.by_edge_key("ek-ev-2").unwrap().asset_id, "elevator:b1:ev-1");

        // 3-element `at` array accepted cleanly on escalator.
        let esc = views.by_asset_id("escalator:b1:esc-1").unwrap();
        assert_eq!(esc.lower.world, vec3(30.0, -4.5, -10.0));
        assert_eq!(esc.upper.world, vec3(40.0, 0.0, -10.0));

        // Optional fields missing on stairs (`view_bearing_deg`, `edge_keys`, `stops`).
        let st = views.by_asset_id("stair:b1:st-1").unwrap();
        assert_eq!(st.view_bearing_deg, None);
        assert!(st.edge_keys.is_empty());
        assert_eq!(st.ends_from.as_deref(), Some("edge"));
        assert_eq!(views.by_level_pair("lvl-1f", "lvl-2f", Some(ConnectorViewKind::Stairs)).unwrap().asset_id, "stair:b1:st-1");
    }

    #[test]
    fn rejects_invalid_schema_and_non_finite_values() {
        let mut bad_ver = sample_json();
        bad_ver["schema_version"] = 2.into();
        assert!(matches!(ConnectorViews::parse("cv", &serde_json::to_vec(&bad_ver).unwrap(), 0.0), Err(SceneError::Schema { .. })));

        let mut bad_frame = sample_json();
        bad_frame["coordinate_frame"] = "gltf_y_up_m".into();
        assert!(matches!(ConnectorViews::parse("cv", &serde_json::to_vec(&bad_frame).unwrap(), 0.0), Err(SceneError::Schema { .. })));

        let mut zero_radius = sample_json();
        zero_radius["views"][0]["fit_radius_m"] = 0.0.into();
        assert!(matches!(ConnectorViews::parse("cv", &serde_json::to_vec(&zero_radius).unwrap(), 0.0), Err(SceneError::Schema { .. })));

        let mut inverted_bounds = sample_json();
        inverted_bounds["views"][0]["bounds"]["min"][0] = 99.0.into();
        assert!(matches!(ConnectorViews::parse("cv", &serde_json::to_vec(&inverted_bounds).unwrap(), 0.0), Err(SceneError::Schema { .. })));
    }

    #[test]
    fn datum_absolute_frame_subtracts_anchor_elevation() {
        let mut tp_doc = sample_json();
        tp_doc["frame"]["z"] = "tp_m".into();
        // Shift sample z values up by +42.5 m (absolute T.P.).
        tp_doc["views"][0]["lower"]["z_m"] = 33.5.into();
        tp_doc["views"][0]["upper"]["z_m"] = 47.0.into();
        tp_doc["views"][0]["stops"][0]["z_m"] = 47.0.into();
        tp_doc["views"][0]["stops"][1]["z_m"] = 33.5.into();
        tp_doc["views"][0]["bounds"]["min"][2] = 33.5.into();
        tp_doc["views"][0]["bounds"]["max"][2] = 49.5.into();
        tp_doc["views"][0]["target"][2] = 41.5.into();

        let views = ConnectorViews::parse(CONNECTOR_VIEWS_ENTRY, &serde_json::to_vec(&tp_doc).unwrap(), 42.5).unwrap();
        let ev = views.by_asset_id("elevator:b1:ev-1").unwrap();
        assert!((ev.lower.y_m - (-9.0)).abs() < 1e-4);
        assert!((ev.upper.y_m - 4.5).abs() < 1e-4);
        assert!((ev.target.y - (-1.0)).abs() < 1e-4);
        assert!((ev.stops[0].y_m - (-9.0)).abs() < 1e-4);
        assert!((ev.stops[1].y_m - 4.5).abs() < 1e-4);
    }

    #[test]
    fn resolve_filters_edge_key_lookup_by_kind() {
        let bytes = serde_json::to_vec(&sample_json()).unwrap();
        let views = ConnectorViews::parse(CONNECTOR_VIEWS_ENTRY, &bytes, 0.0).unwrap();
        // `ek-ev-1` belongs to an elevator; requesting `Stairs` must skip it and resolve stairs via level pair.
        let resolved = views.resolve(&[], &["ek-ev-1"], "lvl-1f", "lvl-2f", Some(ConnectorViewKind::Stairs)).unwrap();
        assert_eq!(resolved.asset_id, "stair:b1:st-1");
        assert_eq!(resolved.kind, ConnectorViewKind::Stairs);
    }
}
