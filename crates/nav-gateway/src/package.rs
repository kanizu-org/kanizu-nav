//! What the gateway reads from a station's `.knznav` package.
//!
//! The package is the canonical side of everything: the frame coordinates
//! are aligned into, the floors a record can belong to, the points it may
//! snap to, the asset ids an override may name, and what the world map
//! shows of the station before it is opened.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use knz_core::package::levels::LevelIdx;
use knz_core::package::poi::Poi;
use knz_core::package::{LoadedPackage, OpenOptions};
use knz_core::routing::graph::{ConnectorKind, NodeKind, UNPAID_ZONE};
use knz_core::search::category::PoiCategory;
use knz_core::PackageError;
use serde::{Deserialize, Serialize};

use crate::artifacts::world_index::{WorldExit, WorldFacility, WorldName};
use crate::clock::UnixMillis;
use crate::geo::EnuFrame;
use crate::model::{L10n, PackageRef, Station};
use crate::sha256_hex;
use crate::snap::SnapTarget;

/// A connector or gate an emergency override may address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AssetInfo {
    pub asset_id: String,
    /// `elevator`, `escalator`, `stairs`, `ramp`, `moving_walkway`, `fare_gate` or `other`.
    pub kind: &'static str,
    /// Short names of the lowest and highest floor it serves.
    pub from_floor: String,
    pub to_floor: String,
    pub step_free: bool,
    /// Its running direction can be flipped by an override.
    pub reversible: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LevelInfo {
    pub level_id: String,
    pub short_name: String,
    pub ordinal: i32,
}

/// How an upstream floor code was matched to a level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FloorMatchSource {
    /// The station's explicit floor map.
    Mapped,
    /// `manifest.floors[].external_codes`.
    ExternalCode,
    /// Normalised string matching (`F1` ↔ `1F`); reported as a warning.
    Normalised,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FloorMatch {
    pub level: LevelIdx,
    /// Floor group: what "the same floor" means when snapping.
    pub floor: u16,
    pub source: FloorMatchSource,
}

/// What the world map shows of a station, before any size limit applies.
#[derive(Debug, Clone, PartialEq)]
pub struct WorldMetadata {
    /// Exterior rings of the venue outline, `[lon, lat]` degrees, as
    /// authored. Empty when the package has no usable outline.
    pub outline: Vec<Vec<[f64; 2]>>,
    /// `[bottom, top]` of the underground and the above-ground volume,
    /// millimetres in the package frame.
    pub volumes_mm: Vec<[i32; 2]>,
    /// Ground floor height above the package's vertical datum.
    pub ground_elev_m: f64,
    pub exits: Vec<WorldExit>,
    /// Most important first.
    pub facilities: Vec<RankedFacility>,
    /// Why part of the package could not be used.
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RankedFacility {
    pub facility: WorldFacility,
    /// A lift, toilet, information desk or ticket office: the last to be cut.
    pub essential: bool,
}

pub struct StationPackage {
    pub pkg: Arc<LoadedPackage>,
    /// SHA-256 of the archive bytes.
    pub sha256: String,
    pub frame: EnuFrame,
    pub targets: Vec<SnapTarget>,
    pub world: WorldMetadata,
}

impl StationPackage {
    /// Opens `bytes` with full verification: every member is hashed against
    /// the manifest before the gateway will roll the package out.
    pub fn load(bytes: Arc<[u8]>) -> Result<Self, PackageError> {
        let sha256 = sha256_hex(&bytes);
        let pkg = Arc::new(LoadedPackage::from_bytes(bytes, &OpenOptions::default())?);
        let frame = EnuFrame::new(pkg.manifest().anchor);
        let targets = snap_targets(&pkg);
        let world = world_metadata(&pkg);
        Ok(Self { pkg, sha256, frame, targets, world })
    }

    pub fn station_id(&self) -> &str {
        &self.pkg.manifest().station_id
    }

    /// The station's name as the package has it.
    pub fn name(&self) -> L10n {
        let name = &self.pkg.manifest().name;
        L10n::new(name.ja(), name.en())
    }

    pub fn package_ref(&self, ingested_at_ms: UnixMillis) -> PackageRef {
        let manifest = self.pkg.manifest();
        let graph = self.pkg.graph();
        let mut bounds = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for node in 0..graph.node_count() as u32 {
            let [lon, lat] = graph.node_lon_lat(node);
            bounds = [bounds[0].min(lon), bounds[1].min(lat), bounds[2].max(lon), bounds[3].max(lat)];
        }
        if graph.node_count() == 0 {
            bounds = [manifest.anchor.lon, manifest.anchor.lat, manifest.anchor.lon, manifest.anchor.lat];
        }
        PackageRef {
            sha256: self.sha256.clone(),
            content_hash: manifest.content_hash.clone(),
            size_bytes: self.pkg.size(),
            schema_version: format!("{}.{}", manifest.schema_version.major, manifest.schema_version.minor),
            generated_at: manifest.generated_at.clone(),
            ingested_at_ms,
            replaces: None,
            anchor: [manifest.anchor.lon, manifest.anchor.lat, manifest.anchor.elev_m],
            bounds,
        }
    }

    pub fn levels(&self) -> Vec<LevelInfo> {
        let mut levels: Vec<LevelInfo> = self
            .pkg
            .levels()
            .all()
            .iter()
            .filter(|l| l.in_manifest)
            .map(|l| LevelInfo { level_id: l.level_id.clone(), short_name: l.short_name.clone(), ordinal: l.ordinal })
            .collect();
        levels.sort_by(|a, b| b.ordinal.cmp(&a.ordinal).then_with(|| a.level_id.cmp(&b.level_id)));
        levels
    }

    /// Every asset a server overlay can name, elevators first.
    pub fn assets(&self) -> Vec<AssetInfo> {
        let (graph, levels) = (self.pkg.graph(), self.pkg.levels());
        let mut assets: Vec<AssetInfo> = graph
            .assets()
            .iter()
            .enumerate()
            .filter(|(_, asset)| !asset.anonymous)
            .map(|(index, asset)| {
                let edges = graph.asset_edges(index as u32);
                let kind = match asset.connector {
                    Some(ConnectorKind::Elevator) => "elevator",
                    Some(ConnectorKind::Escalator) => "escalator",
                    Some(ConnectorKind::Stairs) => "stairs",
                    Some(ConnectorKind::Ramp) => "ramp",
                    Some(ConnectorKind::MovingWalkway) => "moving_walkway",
                    Some(ConnectorKind::Other) => "other",
                    None if asset.fare_gate => "fare_gate",
                    None => "other",
                };
                AssetInfo {
                    asset_id: asset.key.to_string(),
                    kind,
                    from_floor: levels.get(asset.level_lo).short_name.clone(),
                    to_floor: levels.get(asset.level_hi).short_name.clone(),
                    step_free: edges.iter().all(|&e| graph.edge(e).step_free),
                    reversible: edges.iter().any(|&e| graph.edge(e).reversible),
                }
            })
            .collect();
        let rank = |kind: &str| {
            ["elevator", "escalator", "fare_gate", "ramp", "moving_walkway", "stairs", "other"].iter().position(|k| *k == kind).unwrap_or(usize::MAX)
        };
        assets.sort_by(|a, b| rank(a.kind).cmp(&rank(b.kind)).then_with(|| a.asset_id.cmp(&b.asset_id)));
        assets
    }

    /// Resolves an upstream floor code (contract §2.3): the station's
    /// explicit map first, then the package's `external_codes`, then
    /// normalised string matching.
    pub fn resolve_floor(&self, station: &Station, code: &str) -> Option<FloorMatch> {
        let levels = self.pkg.levels();
        let found = |level: LevelIdx, source| FloorMatch { level, floor: levels.get(level).group, source };
        let code = code.trim();
        if code.is_empty() {
            return None;
        }
        if let Some(level) = station.floor_map.get(code).and_then(|level_id| levels.index_of(level_id)) {
            return Some(found(level, FloorMatchSource::Mapped));
        }
        let by_external_code: Vec<&str> =
            self.pkg.manifest().floors.iter().filter(|f| f.external_codes.values().flatten().any(|c| c == code)).map(|f| f.level_id.as_str()).collect();
        if let [level_id] = by_external_code[..] {
            if let Some(level) = levels.index_of(level_id) {
                return Some(found(level, FloorMatchSource::ExternalCode));
            }
        }
        let wanted = normalised_floor_names(code);
        // Several levels can share a short name (a main building and its
        // annex); the floor group's canonical level stands for all of them.
        levels
            .all()
            .iter()
            .enumerate()
            .find(|(_, level)| level.in_manifest && wanted.iter().any(|name| name.eq_ignore_ascii_case(&level.short_name)))
            .map(|(index, _)| found(levels.canonical(index as LevelIdx), FloorMatchSource::Normalised))
    }
}

/// `F1` → `1F`, `B1` → `B1F`, `M2` → `M2F`, `B2_LINE_A` → `B2F`.
fn normalised_floor_names(code: &str) -> Vec<String> {
    let base = code.split('_').next().unwrap_or(code).to_ascii_uppercase();
    let mut names = vec![base.clone()];
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    match base.split_at(base.len().min(1)) {
        ("F", n) if digits(n) => names.push(format!("{n}F")),
        (prefix @ ("B" | "M"), n) if digits(n) => names.push(format!("{prefix}{n}F")),
        _ => {}
    }
    names
}

/// The canonical points a record may snap to: every walking-graph node, and
/// every POI that names an IMDF unit.
fn snap_targets(pkg: &LoadedPackage) -> Vec<SnapTarget> {
    let (graph, levels) = (pkg.graph(), pkg.levels());
    let fare_zone = |zone: u16| (zone != UNPAID_ZONE).then(|| graph.zones()[zone as usize].to_string());
    let mut targets: Vec<SnapTarget> = (0..graph.node_count() as u32)
        .map(|node| {
            let [east, north, _] = graph.node_xyz(node);
            let level = levels.get(graph.node_level(node));
            SnapTarget {
                id: format!("node:{}", graph.node_id(node)),
                node_id: graph.node_id(node),
                floor: level.group,
                level_id: level.level_id.clone(),
                east_m: f64::from(east),
                north_m: f64::from(north),
                fare_zone: fare_zone(graph.node_zone(node)),
                boundary: graph.node_kind(node) == NodeKind::Gate,
            }
        })
        .collect();
    let mut units = BTreeMap::new();
    for poi in pkg.pois().all().iter().filter(|poi| !poi.hidden) {
        if let Some(unit_id) = &poi.unit_id {
            let level = levels.get(poi.level);
            units.entry(unit_id.clone()).or_insert_with(|| SnapTarget {
                id: format!("unit:{unit_id}"),
                node_id: graph.node_id(poi.node),
                floor: level.group,
                level_id: level.level_id.clone(),
                east_m: f64::from(poi.xyz[0]),
                north_m: f64::from(poi.xyz[1]),
                fare_zone: fare_zone(graph.node_zone(poi.node)),
                boundary: graph.node_kind(poi.node) == NodeKind::Gate,
            });
        }
    }
    targets.extend(units.into_values());
    targets
}

/// Storey height assumed where the package has no floor above to measure to.
const DEFAULT_STOREY_M: f64 = 4.0;

fn world_metadata(pkg: &LoadedPackage) -> WorldMetadata {
    let mut warnings = Vec::new();
    let outline = venue_outline(pkg).unwrap_or_else(|error| {
        warnings.push(format!("the venue outline is not readable ({error}); the world map shows the station's bounds"));
        Vec::new()
    });
    let (volumes_mm, ground_m) = volumes(pkg);
    WorldMetadata {
        outline,
        volumes_mm,
        ground_elev_m: ground_m + pkg.manifest().anchor.elev_m,
        exits: world_exits(pkg),
        facilities: world_facilities(pkg),
        warnings,
    }
}

/// The exterior rings of `venue.geojson`. Empty without the file.
fn venue_outline(pkg: &LoadedPackage) -> Result<Vec<Vec<[f64; 2]>>, String> {
    #[derive(Deserialize)]
    struct Collection {
        features: Vec<Feature>,
    }
    #[derive(Deserialize)]
    struct Feature {
        geometry: Option<Geometry>,
    }
    // A position may carry an elevation after longitude and latitude.
    type Polygon = Vec<Vec<Vec<f64>>>;
    #[derive(Deserialize)]
    #[serde(tag = "type", content = "coordinates")]
    enum Geometry {
        Polygon(Polygon),
        MultiPolygon(Vec<Polygon>),
    }

    let dir = pkg.manifest().entries.imdf_manifest.as_deref().and_then(|path| path.rsplit_once('/')).map_or("imdf", |(dir, _)| dir);
    let path = format!("{dir}/venue.geojson");
    if pkg.archive().get(&path).is_none() {
        return Ok(Vec::new());
    }
    let bytes = pkg.read_text_entry(&path).map_err(|e| e.to_string())?;
    let venue: Collection = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    venue
        .features
        .into_iter()
        .filter_map(|feature| feature.geometry)
        .flat_map(|geometry| match geometry {
            Geometry::Polygon(polygon) => vec![polygon],
            Geometry::MultiPolygon(polygons) => polygons,
        })
        // The first ring is the exterior; the rest are holes.
        .filter_map(|polygon| polygon.into_iter().next())
        .map(|ring| {
            ring.into_iter()
                .map(|position| match position[..] {
                    [lon, lat, ..] if (-180.0..=180.0).contains(&lon) && (-90.0..=90.0).contains(&lat) => Ok([lon, lat]),
                    _ => Err("a position is not a longitude and latitude".to_owned()),
                })
                .collect()
        })
        .collect()
}

/// The station's underground and above-ground volumes, and its ground floor
/// height, both in the package frame. Ground is the floor of ordinal 0, or
/// the anchor's own height when the package has no such floor.
fn volumes(pkg: &LoadedPackage) -> (Vec<[i32; 2]>, f64) {
    let anchor_m = pkg.manifest().anchor.elev_m;
    let floors: Vec<(i32, f64)> = pkg.levels().all().iter().filter(|level| level.in_manifest).map(|level| (level.ordinal, level.z_m - anchor_m)).collect();
    let ground = floors.iter().filter(|(ordinal, _)| *ordinal == 0).map(|(_, z)| *z).min_by(f64::total_cmp).unwrap_or(0.0);
    let mut heights: Vec<f64> = floors.iter().map(|(_, z)| *z).collect();
    heights.sort_by(f64::total_cmp);

    let mm = |metres: f64| (metres * 1_000.0).round() as i32;
    let mut volumes = Vec::new();
    if let Some(&lowest) = heights.first().filter(|z| mm(**z) < mm(ground)) {
        volumes.push([mm(lowest), mm(ground)]);
    }
    if let Some(&highest) = heights.last().filter(|z| mm(**z) >= mm(ground)) {
        // The top floor is as tall as the storey under it, where that is a plausible height.
        let storey = heights.iter().rev().map(|z| highest - z).find(|gap| (2.5..=10.0).contains(gap)).unwrap_or(DEFAULT_STOREY_M);
        volumes.push([mm(ground), mm(highest + storey)]);
    }
    (volumes, ground)
}

fn world_name(name: &knz_core::package::l10n::CompactL10n, category: PoiCategory) -> WorldName {
    WorldName::new(name.ja(), name.en()).unwrap_or_else(|| label(category))
}

fn label(category: PoiCategory) -> WorldName {
    let (ja, en) = category.label();
    WorldName { ja: ja.to_owned(), en: Some(en.to_owned()) }
}

/// Every POI that is an exit. A package that names none still has its
/// graph's entrance nodes, under the generic label.
fn world_exits(pkg: &LoadedPackage) -> Vec<WorldExit> {
    let graph = pkg.graph();
    let mut seen = HashSet::new();
    let mut exits: Vec<WorldExit> = pkg
        .pois()
        .all()
        .iter()
        .filter(|poi| !poi.hidden && poi.category == PoiCategory::Exit)
        .map(|poi| WorldExit { node_id: graph.node_id(poi.node), name: world_name(&poi.name, PoiCategory::Exit) })
        .filter(|exit| seen.insert((exit.node_id, exit.name.ja.clone())))
        .collect();
    if exits.is_empty() {
        exits = (0..graph.node_count() as u32)
            .filter(|&node| graph.node_kind(node) == NodeKind::Entrance)
            .map(|node| WorldExit { node_id: graph.node_id(node), name: label(PoiCategory::Exit) })
            .collect();
    }
    exits
}

/// Every POI that is not an exit, most important first. The four essential
/// categories take turns, so that a station with a hundred lifts does not
/// push its toilets off a shortened list.
fn world_facilities(pkg: &LoadedPackage) -> Vec<RankedFacility> {
    const ESSENTIAL: [PoiCategory; 4] = [PoiCategory::Elevator, PoiCategory::Restroom, PoiCategory::Information, PoiCategory::Ticketing];
    // What a traveller looks for next. Anything not listed comes last.
    const USEFUL: [PoiCategory; 10] = [
        PoiCategory::NursingRoom,
        PoiCategory::FirstAid,
        PoiCategory::Aed,
        PoiCategory::Locker,
        PoiCategory::Atm,
        PoiCategory::WaitingRoom,
        PoiCategory::Gate,
        PoiCategory::Platform,
        PoiCategory::Bus,
        PoiCategory::Taxi,
    ];
    let mut pois: Vec<&Poi> = pkg.pois().all().iter().filter(|poi| !poi.hidden && poi.category != PoiCategory::Exit).collect();
    pois.sort_by(|a, b| b.priority.total_cmp(&a.priority).then_with(|| a.id.cmp(&b.id)));
    let mut turns = [0usize; ESSENTIAL.len()];
    let mut ranked: Vec<_> = pois
        .into_iter()
        .map(|poi| {
            let rank = match ESSENTIAL.iter().position(|category| *category == poi.category) {
                Some(kind) => {
                    turns[kind] += 1;
                    (Reverse(true), turns[kind], kind)
                }
                None => (Reverse(false), USEFUL.iter().position(|category| *category == poi.category).unwrap_or(USEFUL.len()), 0),
            };
            (rank, poi)
        })
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked
        .into_iter()
        .map(|((Reverse(essential), ..), poi)| RankedFacility {
            facility: WorldFacility {
                poi_id: poi.id.clone(),
                category: poi.category_raw.clone(),
                level_id: pkg.levels().get(poi.level).level_id.clone(),
                name: world_name(&poi.name, poi.category),
            },
            essential,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floor_codes_normalise_like_the_contract_table() {
        assert_eq!(normalised_floor_names("F1"), ["F1", "1F"]);
        assert_eq!(normalised_floor_names("b1"), ["B1", "B1F"]);
        assert_eq!(normalised_floor_names("M2"), ["M2", "M2F"]);
        assert_eq!(normalised_floor_names("B2_LINE_A"), ["B2", "B2F"]);
        assert_eq!(normalised_floor_names("3F"), ["3F"]);
        assert_eq!(normalised_floor_names("ROOF"), ["ROOF"]);
    }
}
