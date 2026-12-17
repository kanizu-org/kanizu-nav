//! `network/poi_index.json` → [`PoiTable`].
//!
//! POIs arrive pre-snapped to the walking graph. Loading resolves each one
//! to dense node / level / zone indices and classifies its category once.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::l10n::CompactL10n;
use super::levels::{LevelIdx, Levels};
use super::manifest::{json_error, RawL10n};
use crate::error::PackageError;
use crate::geo::EnuProjector;
use crate::routing::graph::{EdgeIdx, Graph, NodeIdx, ZoneIdx};
use crate::search::category::{classify, PoiCategory, QuickChip};

pub type PoiIdx = u32;

/// Display priority when the package does not state one (web-prototype parity).
const DEFAULT_PRIORITY: f32 = 3.0;

#[derive(Debug, Clone)]
pub struct Poi {
    pub id: String,
    pub name: CompactL10n,
    /// Category exactly as authored (`restroom.wheelchair`).
    pub category_raw: String,
    pub category: PoiCategory,
    /// The category's display name (`kind`, or schema 1.4 `category_name`), when the package provides one.
    pub kind: Option<CompactL10n>,
    /// Schema 1.4 `short_name`: the shorter form the name states (`3・4番線`, `A1出口`), for tight labels.
    pub short_name: Option<CompactL10n>,
    /// Schema 1.4 kana readings, search-only.
    pub readings: Vec<String>,
    /// Schema 1.4 `asset_id` of the equipment the POI stands for (a locker bank, a gate).
    pub asset_id: Option<String>,
    pub level: LevelIdx,
    /// Graph node the POI is snapped to.
    pub node: NodeIdx,
    /// `(east, north, up)` metres in the package frame.
    pub xyz: [f32; 3],
    pub lon_lat: Option<[f64; 2]>,
    pub unit_id: Option<String>,
    pub icon_id: Option<String>,
    /// Edge the POI projects onto, and where along it (`0` = `from`, `1` = `to`).
    pub edge: Option<EdgeIdx>,
    pub offset_t: Option<f32>,
    pub zone: ZoneIdx,
    /// Wheelchair-accessible: asserted by the package, or implied by its category.
    pub accessible: bool,
    /// Its node sits in the station's main step-free walking area.
    pub step_free_reachable: bool,
    /// Higher survives marker decluttering longer and ranks earlier.
    pub priority: f32,
    /// Not a destination (voids, staff-only areas); excluded from search by default.
    pub hidden: bool,
    /// Extra search-only terms: readings, synonyms.
    pub keywords: Vec<String>,
    /// Quick-chips this POI belongs to, one bit per [`QuickChip`]; computed
    /// once at load so chip filters and counts never re-normalise text.
    pub chip_mask: u16,
    /// Schema 1.4 `frontage`: the shopfront or doorway a traveller sees,
    /// projected to `(east, north)` metres. See [`Poi::anchor_xy`].
    pub frontage_xy: Option<[f32; 2]>,
    /// Schema 1.4 `label_point`: visual centre of the POI's unit projected to
    /// `(east, north)` metres for map label placement. See [`Poi::label_xyz`].
    pub label_point_xy: Option<[f32; 2]>,
    /// Schema 1.4 authored visual salience, `0.0..=1.0`.
    pub salience: Option<f32>,
    /// Schema 1.4 code printed on the overhead sign (`A3`, `East 2`).
    pub signage_code: Option<String>,
    /// Schema 1.4 entrance nodes; unknown ids are dropped.
    pub entrances: Vec<NodeIdx>,
    /// The name is a generic label (`_generic`), or the package gave none
    /// and [`Poi::name`] is a fallback id: nothing a traveller reads on a sign.
    pub name_generic: bool,
    /// Some of the name is machine-translated (`_machine`).
    pub name_machine: bool,
    /// Coin-locker bays placed in this locker POI's unit, counted from `3d/instances.json`.
    pub locker_bays: Option<LockerBays>,
}

/// Coin-locker bays by size: how many `coin_locker_bay_{s,m,l}` props stand
/// in a unit. Bays, not compartments; the package states neither
/// compartments per bay, prices nor availability.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct LockerBays {
    pub small: u32,
    pub medium: u32,
    pub large: u32,
}

impl LockerBays {
    pub fn total(&self) -> u32 {
        self.small + self.medium + self.large
    }

    /// Bay counts per `unit_id` from `3d/instances.json`. Read as a plain
    /// JSON tree: only `catalog_id` and `unit_id` matter here, and the scene
    /// validates the rest. Units without a bay are left out.
    pub fn by_unit(bytes: &[u8]) -> Result<HashMap<String, LockerBays>, String> {
        let root: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let instances = root.get("instances").and_then(Value::as_array).ok_or("instances: expected an array")?;
        let mut units: HashMap<String, LockerBays> = HashMap::new();
        for instance in instances {
            let Some(unit) = instance.get("unit_id").and_then(Value::as_str).filter(|u| !u.is_empty()) else { continue };
            let size = instance.get("catalog_id").and_then(Value::as_str);
            if !matches!(size, Some("coin_locker_bay_s" | "coin_locker_bay_m" | "coin_locker_bay_l")) {
                continue;
            }
            let bays = units.entry(unit.to_owned()).or_default();
            let count = match size {
                Some("coin_locker_bay_s") => &mut bays.small,
                Some("coin_locker_bay_m") => &mut bays.medium,
                _ => &mut bays.large,
            };
            *count = count.saturating_add(1);
        }
        Ok(units)
    }
}

impl Poi {
    /// Where a traveller sees the POI from the walkway: its frontage when
    /// authored, its position otherwise.
    pub fn anchor_xy(&self) -> [f32; 2] {
        self.frontage_xy.unwrap_or([self.xyz[0], self.xyz[1]])
    }

    /// Where the POI's map label is placed: its visual-centre `label_point`
    /// when authored, else its position `(east, north, up)`.
    pub fn label_xyz(&self) -> [f32; 3] {
        match self.label_point_xy {
            Some([x, y]) => [x, y, self.xyz[2]],
            None => self.xyz,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PoiTable {
    pois: Vec<Poi>,
    by_id: HashMap<String, PoiIdx>,
    staff_desks: Vec<PoiIdx>,
    /// True when the package's routing graph defines at least one paid fare zone.
    has_zones: bool,
}

#[derive(Deserialize)]
struct RawWrapped {
    #[serde(default)]
    pois: Vec<RawPoi>,
    #[serde(default)]
    items: Vec<RawPoi>,
}

#[derive(Deserialize)]
struct RawPoi {
    poi_id: Option<String>,
    amenity_id: Option<String>,
    id: Option<String>,
    name: Option<RawL10n>,
    category: Option<String>,
    kind: Option<RawL10n>,
    category_name: Option<RawL10n>,
    level_id: Option<String>,
    lon: Option<f64>,
    lat: Option<f64>,
    z_m: Option<f64>,
    nearest_node_id: Option<u64>,
    node_id: Option<u64>,
    edge_id: Option<u64>,
    offset_t: Option<f64>,
    unit_id: Option<String>,
    icon_id: Option<String>,
    #[serde(default)]
    marker: serde_json::Value,
    accessible: Option<bool>,
    priority: Option<f64>,
    #[serde(default)]
    search: Vec<String>,
    #[serde(default)]
    keywords: Vec<String>,
    /// WGS84 `[lon, lat]`.
    frontage: Option<[f64; 2]>,
    /// WGS84 `[lon, lat]` visual centre of the unit for label placement.
    label_point: Option<[f64; 2]>,
    salience: Option<f64>,
    signage_code: Option<String>,
    #[serde(default)]
    entrances: Vec<u64>,
    short_name: Option<RawL10n>,
    #[serde(default)]
    readings: Vec<String>,
    asset_id: Option<String>,
}

/// One out-of-line projection, so both POI positions share it.
#[inline(never)]
fn project(projector: &EnuProjector, [lon, lat]: [f64; 2], z_m: f64) -> [f32; 3] {
    let [x, y, z] = projector.to_enu(lon, lat, z_m);
    [x as f32, y as f32, z as f32]
}

impl PoiTable {
    pub(crate) fn build(
        entry: &str,
        bytes: &[u8],
        graph: &Graph,
        levels: &Levels,
        projector: &EnuProjector,
        warnings: &mut Vec<String>,
    ) -> Result<Self, PackageError> {
        // Either a bare array or `{ "pois": [...] }` / `{ "items": [...] }`.
        let is_array = bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'[');
        let list: Vec<RawPoi> = if is_array {
            serde_json::from_slice(bytes).map_err(|e| json_error(entry, &e))?
        } else {
            let wrapped: RawWrapped = serde_json::from_slice(bytes).map_err(|e| json_error(entry, &e))?;
            if wrapped.pois.is_empty() {
                wrapped.items
            } else {
                wrapped.pois
            }
        };

        let step_free_core = graph.step_free_core();
        let non_empty = |s: Option<String>| s.filter(|s| !s.is_empty());
        let mut table = Self { has_zones: graph.zones().len() > 1, ..Self::default() };
        let (mut skipped, mut duplicates) = (0usize, 0usize);
        for p in list {
            let id = non_empty(p.poi_id).or_else(|| non_empty(p.amenity_id)).or_else(|| non_empty(p.id));
            let node = p.nearest_node_id.or(p.node_id).and_then(|n| u32::try_from(n).ok()).and_then(|n| graph.node_index(n));
            let (Some(id), Some(node)) = (id, node) else {
                skipped += 1;
                continue;
            };
            if table.by_id.contains_key(&id) {
                duplicates += 1;
                continue;
            }

            let node_xyz = graph.node_xyz(node);
            let in_range = |ll: Option<[f64; 2]>| ll.filter(|&[lon, lat]| (-180.0..=180.0).contains(&lon) && (-90.0..=90.0).contains(&lat));
            let position = in_range(p.lon.zip(p.lat).map(|(lon, lat)| [lon, lat]));
            let level = p.level_id.as_deref().and_then(|l| levels.index_of(l)).unwrap_or_else(|| graph.node_level(node));
            let z_m = p.z_m.filter(|z| z.is_finite()).unwrap_or(levels.get(level).z_m);
            let xyz = position.map_or(node_xyz, |ll| project(projector, ll, z_m));
            let frontage_xy = in_range(p.frontage).map(|ll| {
                let [x, y, _] = project(projector, ll, z_m);
                [x, y]
            });
            let label_point_xy = in_range(p.label_point).map(|ll| {
                let [x, y, _] = project(projector, ll, z_m);
                [x, y]
            });

            let category_raw = non_empty(p.category).unwrap_or_else(|| "unspecified".to_owned()).to_lowercase();
            let class = classify(&category_raw);
            let fallback_name: String = id.chars().take(8).collect();
            let (generic, name_machine) = p.name.as_ref().map_or((false, false), RawL10n::flags);
            let name_generic = generic || p.name.as_ref().is_none_or(RawL10n::is_blank);
            let mut name = RawL10n::compact(p.name, &fallback_name);
            if name_generic {
                name.mark_generic();
            }
            let entrances = p.entrances.iter().filter_map(|&n| u32::try_from(n).ok().and_then(|n| graph.node_index(n))).collect();
            let mut keywords = p.search;
            keywords.extend(p.keywords);
            let index = table.pois.len() as PoiIdx;
            if class.category.is_staff_desk() && !class.hidden {
                table.staff_desks.push(index);
            }
            table.by_id.insert(id.clone(), index);
            let edge = p.edge_id.and_then(|e| u32::try_from(e).ok()).and_then(|e| graph.edge_index(e));
            let zone = edge.map(|e| graph.edge(e)).filter(|e| !e.fare_gate).map_or_else(|| graph.node_zone(node), |e| e.zone);
            table.pois.push(Poi {
                name,
                kind: p.kind.or(p.category_name).map(|k| RawL10n::compact(Some(k), &category_raw)),
                short_name: p.short_name.filter(|s| !s.is_blank()).map(|s| RawL10n::compact(Some(s), "")),
                readings: p.readings.into_iter().filter(|r| !r.is_empty()).collect(),
                asset_id: non_empty(p.asset_id),
                id,
                category: class.category,
                level,
                node,
                xyz,
                lon_lat: position,
                unit_id: non_empty(p.unit_id),
                icon_id: non_empty(p.icon_id).or_else(|| match p.marker {
                    serde_json::Value::String(marker) => non_empty(Some(marker)),
                    _ => None,
                }),
                edge,
                offset_t: p.offset_t.filter(|t| t.is_finite()).map(|t| t.clamp(0.0, 1.0) as f32),
                zone,
                accessible: p.accessible.unwrap_or(class.wheelchair || class.category == PoiCategory::Elevator),
                step_free_reachable: step_free_core[node as usize],
                priority: p.priority.filter(|v| v.is_finite()).map_or(DEFAULT_PRIORITY, |v| v as f32),
                hidden: class.hidden,
                keywords,
                category_raw,
                chip_mask: 0,
                frontage_xy,
                label_point_xy,
                salience: p.salience.filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0) as f32),
                signage_code: non_empty(p.signage_code),
                entrances,
                name_generic,
                name_machine,
                locker_bays: None,
            });
            let poi = table.pois.last_mut().expect("just pushed");
            poi.chip_mask = QuickChip::mask_of(poi);
        }
        if skipped > 0 {
            warnings.push(format!("{skipped} POI(s) skipped: no id or no reachable graph node"));
        }
        if duplicates > 0 {
            warnings.push(format!("{duplicates} POI(s) skipped: duplicate id"));
        }
        Ok(table)
    }

    pub fn len(&self) -> usize {
        self.pois.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pois.is_empty()
    }

    pub fn all(&self) -> &[Poi] {
        &self.pois
    }

    pub fn get(&self, poi: PoiIdx) -> &Poi {
        &self.pois[poi as usize]
    }

    pub fn index_of(&self, id: &str) -> Option<PoiIdx> {
        self.by_id.get(id).copied()
    }

    /// Ticket offices, information desks and first-aid rooms.
    pub fn staff_desks(&self) -> &[PoiIdx] {
        &self.staff_desks
    }

    /// True when the package defines paid fare zones beyond the unpaid concourse.
    pub fn has_zones(&self) -> bool {
        self.has_zones
    }

    /// Gives every locker POI the bays counted in its unit.
    pub(crate) fn attach_locker_bays(&mut self, by_unit: &HashMap<String, LockerBays>) {
        for poi in self.pois.iter_mut().filter(|p| p.category == PoiCategory::Locker) {
            poi.locker_bays = poi.unit_id.as_ref().and_then(|unit| by_unit.get(unit)).copied();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::{Anchor, EnuProjector, Frame};
    use crate::package::manifest::Manifest;

    #[test]
    fn label_point_projects_and_falls_back_to_poi_xyz() {
        let manifest = Manifest::parse(
            br#"{"schema_version":"1.0","station_id":"s","anchor":{"lon":139.7,"lat":35.6,"elev_m":0.0},
                "floors":[{"level_id":"1f","ordinal":0,"short_name":"1F","z_m":0.0,"glb_path":"f.glb"}],
                "entries":{"network_graph":"g.json","poi_index":"p.json"}}"#,
        )
        .unwrap();
        let projector = EnuProjector::new(Anchor { lon: 139.7, lat: 35.6, elev_m: 0.0 }, Frame::StationLocalTp);
        let graph_json = br#"{"schema_version":"1.0","nodes":[{"id":1,"level_id":"1f","lon":139.7,"lat":35.6,"z_m":0.0}],"edges":[]}"#;
        let mut warnings = Vec::new();
        let mut levels = crate::package::levels::Levels::from_floors(&manifest.floors).unwrap();
        let graph = Graph::build("g.json", graph_json, &projector, &mut levels, crate::routing::graph::TimeModel::default(), &mut warnings).unwrap();
        let pois_json = br#"{"pois":[
            {"poi_id":"with-lp","name":"Cafe","category":"foodservice","level_id":"1f","lon":139.7,"lat":35.6,"z_m":0.0,"nearest_node_id":1,"label_point":[139.7001,35.6001]},
            {"poi_id":"no-lp","name":"Gate","category":"gate","level_id":"1f","lon":139.7,"lat":35.6,"z_m":0.0,"nearest_node_id":1},
            {"poi_id":"bad-lp","name":"Shop","category":"retail","level_id":"1f","lon":139.7,"lat":35.6,"z_m":0.0,"nearest_node_id":1,"label_point":[999.0,35.6]}
        ]}"#;
        let table = PoiTable::build("p.json", pois_json, &graph, &levels, &projector, &mut warnings).unwrap();
        let with_lp = table.get(table.index_of("with-lp").unwrap());
        let expected_lp = projector.to_enu(139.7001, 35.6001, 0.0);
        let lp = with_lp.label_point_xy.expect("label_point parsed");
        assert!((lp[0] - expected_lp[0] as f32).abs() < 1e-2 && (lp[1] - expected_lp[1] as f32).abs() < 1e-2);
        assert_eq!(with_lp.label_xyz(), [lp[0], lp[1], with_lp.xyz[2]]);
        assert!((with_lp.label_xyz()[0] - with_lp.xyz[0]).abs() > 1.0);

        let no_lp = table.get(table.index_of("no-lp").unwrap());
        assert_eq!(no_lp.label_point_xy, None);
        assert_eq!(no_lp.label_xyz(), no_lp.xyz);

        let bad_lp = table.get(table.index_of("bad-lp").unwrap());
        assert_eq!(bad_lp.label_point_xy, None);
        assert_eq!(bad_lp.label_xyz(), bad_lp.xyz);
    }
}
