//! `network/poi_index.json` → [`PoiTable`].
//!
//! POIs arrive pre-snapped to the walking graph. Loading resolves each one
//! to dense node / level / zone indices and classifies its category once.

use std::collections::HashMap;

use serde::Deserialize;

use super::levels::{LevelIdx, Levels};
use super::manifest::{json_error, L10n, RawL10n};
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
    pub name: L10n,
    /// Category exactly as authored (`restroom.wheelchair`).
    pub category_raw: String,
    pub category: PoiCategory,
    /// Finer bilingual label, when the package provides one.
    pub kind: Option<L10n>,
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
    accessible: Option<bool>,
    priority: Option<f64>,
    #[serde(default)]
    search: Vec<String>,
    #[serde(default)]
    keywords: Vec<String>,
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
            let position = match (p.lon, p.lat) {
                (Some(lon), Some(lat)) if (-180.0..=180.0).contains(&lon) && (-90.0..=90.0).contains(&lat) => Some([lon, lat]),
                _ => None,
            };
            let level = p.level_id.as_deref().and_then(|l| levels.index_of(l)).unwrap_or_else(|| graph.node_level(node));
            let xyz = match position {
                Some([lon, lat]) => {
                    let z_m = p.z_m.filter(|z| z.is_finite()).unwrap_or(levels.get(level).z_m);
                    let [x, y, z] = projector.to_enu(lon, lat, z_m);
                    [x as f32, y as f32, z as f32]
                }
                None => node_xyz,
            };

            let category_raw = non_empty(p.category).unwrap_or_else(|| "unspecified".to_owned()).to_lowercase();
            let class = classify(&category_raw);
            let fallback_name: String = id.chars().take(8).collect();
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
                name: RawL10n::resolve(p.name, &fallback_name),
                kind: p.kind.or(p.category_name).map(|k| RawL10n::resolve(Some(k), &category_raw)),
                id,
                category: class.category,
                level,
                node,
                xyz,
                lon_lat: position,
                unit_id: non_empty(p.unit_id),
                icon_id: non_empty(p.icon_id),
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
}
