//! What the gateway reads from a station's `.knznav` package.
//!
//! The package is the canonical side of everything: the frame coordinates
//! are aligned into, the floors a record can belong to, the points it may
//! snap to, and the asset ids an override may name.

use std::collections::BTreeMap;
use std::sync::Arc;

use knz_core::package::levels::LevelIdx;
use knz_core::package::{LoadedPackage, OpenOptions};
use knz_core::routing::graph::{ConnectorKind, NodeKind, UNPAID_ZONE};
use knz_core::PackageError;
use serde::Serialize;

use crate::clock::UnixMillis;
use crate::geo::EnuFrame;
use crate::model::{PackageRef, Station};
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

pub struct StationPackage {
    pub pkg: Arc<LoadedPackage>,
    /// SHA-256 of the archive bytes.
    pub sha256: String,
    pub frame: EnuFrame,
    pub targets: Vec<SnapTarget>,
}

impl StationPackage {
    /// Opens `bytes` with full verification: every member is hashed against
    /// the manifest before the gateway will roll the package out.
    pub fn load(bytes: Arc<[u8]>) -> Result<Self, PackageError> {
        let sha256 = sha256_hex(&bytes);
        let pkg = Arc::new(LoadedPackage::from_bytes(bytes, &OpenOptions::default())?);
        let frame = EnuFrame::new(pkg.manifest().anchor);
        let targets = snap_targets(&pkg);
        Ok(Self { pkg, sha256, frame, targets })
    }

    pub fn station_id(&self) -> &str {
        &self.pkg.manifest().station_id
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
            size_bytes: self.pkg.bytes().len() as u64,
            schema_version: format!("{}.{}", manifest.schema_version.major, manifest.schema_version.minor),
            generated_at: manifest.generated_at.clone(),
            ingested_at_ms,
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
