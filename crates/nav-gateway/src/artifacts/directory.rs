//! `directory.json`: a station's stores and facilities, normalised.
//!
//! Nothing of the upstream wire format survives into this document: names
//! are bilingual objects, floors are package `level_id`s, positions are in
//! the package's own frame, opening hours are structured, and the fare flag
//! is spelled out. A client reads it without knowing which upstream, or
//! which version of one, the gateway ingested.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::round_to;
use crate::alignment::Aligner;
use crate::clock::{rfc3339, UnixMillis};
use crate::config::PipelineConfig;
use crate::model::{L10n, SnapAuditRow, SnapOutcome, Station};
use crate::package::{FloorMatchSource, StationPackage};
use crate::snap::{self, FareLock};
use crate::upstream::{HoursWindow, UpstreamEntity, UpstreamSnapshot};

pub const SCHEMA_VERSION: u32 = 1;

/// How far a record may be from the walking graph and still get a routing node.
const ROUTE_NODE_REACH_M: f64 = 60.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub lon: f64,
    pub lat: f64,
    /// Metres in the package's local frame; absent for places outside the station.
    pub east_m: Option<f64>,
    pub north_m: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entity {
    pub id: String,
    pub name: L10n,
    pub categories: Vec<String>,
    /// `manifest.floors[].level_id`; `null` when the floor could not be resolved.
    pub level_id: Option<String>,
    pub floor: Option<String>,
    pub position: Option<Position>,
    /// Walking-graph node to route to, on the entity's own floor and fare side.
    pub route_node_id: Option<u32>,
    pub placement: SnapOutcome,
    /// `unpaid`, `paid`, `gate` or `unknown`.
    pub fare_area: String,
    pub fare_zone_id: Option<String>,
    pub area: Option<L10n>,
    pub hours: Vec<HoursWindow>,
    pub website: Option<String>,
    pub availability_url: Option<String>,
    pub outside_station: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Category {
    pub id: String,
    pub name: L10n,
    pub facility_count: usize,
    pub store_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DataSource {
    /// When the gateway last fetched this data.
    pub as_of: String,
    /// The upstream was down at publish time; this is the previous fetch.
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirectoryDoc {
    pub schema_version: u32,
    pub station_id: String,
    pub name: L10n,
    pub generated_at: String,
    pub source: DataSource,
    pub categories: Vec<Category>,
    pub facilities: Vec<Entity>,
    pub stores: Vec<Entity>,
}

const CATEGORY_NAMES: [(&str, &str, &str); 17] = [
    ("vertical_transport", "エレベーター・エスカレーター", "Elevators & Escalators"),
    ("ticket_gate", "改札", "Ticket Gates"),
    ("platform", "ホーム", "Platforms"),
    ("coin_locker", "コインロッカー", "Coin Lockers"),
    ("restroom", "トイレ", "Restrooms"),
    ("waiting_area", "待合室", "Waiting Areas"),
    ("bus_stop", "バスのりば", "Bus Stops"),
    ("landmark", "目印", "Landmarks"),
    ("information", "案内所", "Information"),
    ("atm", "ATM", "ATMs"),
    ("medical", "救護・医療", "Medical"),
    ("police", "交番", "Police"),
    ("restaurant", "レストラン・カフェ", "Restaurants & Cafes"),
    ("takeaway", "弁当・テイクアウト", "Takeaway"),
    ("souvenir", "おみやげ", "Souvenirs"),
    ("shopping", "ショッピング", "Shopping"),
    ("service", "サービス", "Services"),
];

/// Decodes the upstream fare flag (contract §3.6) into the directory's
/// vocabulary and the lock a snap must respect.
fn fare(flag: Option<i32>, station: &Station) -> (&'static str, Option<String>, FareLock) {
    match flag {
        Some(0) => ("unpaid", None, FareLock::Unpaid),
        Some(1) => ("paid", None, FareLock::Paid),
        // Operator-specific paid areas: locked to that operator's zone when the station maps it.
        Some(operator @ (2 | 3)) => match station.fare_zone_map.get(&operator.to_string()) {
            Some(zone) => ("paid", Some(zone.clone()), FareLock::PaidZone(zone.clone())),
            None => ("paid", None, FareLock::Paid),
        },
        Some(9) => ("gate", None, FareLock::Either),
        _ => ("unknown", None, FareLock::Either),
    }
}

pub struct DirectoryInput<'a> {
    pub station: &'a Station,
    pub package: &'a StationPackage,
    pub aligner: Aligner,
    pub snapshot: &'a UpstreamSnapshot,
    /// The snapshot is the last-known-good one, not a fresh fetch.
    pub stale: bool,
    pub now_ms: UnixMillis,
    pub config: &'a PipelineConfig,
}

pub struct DirectoryOutput {
    pub doc: DirectoryDoc,
    /// One row per record that needed more than the plain Helmert placement.
    pub snap_audit: Vec<SnapAuditRow>,
    pub warnings: Vec<String>,
}

struct Placer<'a> {
    input: &'a DirectoryInput<'a>,
    snap_audit: Vec<SnapAuditRow>,
    fallback_floors: BTreeMap<String, String>,
}

impl Placer<'_> {
    fn place(&mut self, entity: &UpstreamEntity) -> Entity {
        let DirectoryInput { station, package, aligner, config, .. } = self.input;
        let levels = package.pkg.levels();
        let (fare_area, fare_zone_id, lock) = fare(entity.fare_flag, station);
        let floor = package.resolve_floor(station, &entity.floor_code);
        if let Some(found) = floor.filter(|f| f.source == FloorMatchSource::Normalised) {
            self.fallback_floors.insert(entity.floor_code.clone(), levels.get(found.level).short_name.clone());
        }

        let mut out = Entity {
            id: entity.id.clone(),
            name: entity.name.clone(),
            categories: entity.categories.clone(),
            level_id: floor.map(|f| levels.get(f.level).level_id.clone()),
            floor: floor.map(|f| levels.get(f.level).short_name.clone()),
            position: None,
            route_node_id: None,
            placement: SnapOutcome::Unplaced,
            fare_area: fare_area.to_owned(),
            fare_zone_id,
            area: entity.area.clone(),
            hours: entity.hours.clone(),
            website: entity.website.clone(),
            availability_url: entity.availability_url.clone(),
            outside_station: false,
        };
        let mut audit = SnapAuditRow {
            entity_id: entity.id.clone(),
            name: if entity.name.en.is_empty() { entity.name.ja.clone() } else { entity.name.en.clone() },
            floor_code: entity.floor_code.clone(),
            level_id: out.level_id.clone(),
            rflag: entity.fare_flag,
            precision_m: entity.point.map(|p| p.quantum_m),
            outcome: SnapOutcome::Unplaced,
            target_id: None,
            distance_m: None,
        };

        if let Some([lon, lat]) = entity.external_lon_lat {
            // Outside the station: its own WGS84 coordinate, no indoor frame, no snap.
            out.position = Some(Position { lon: round_to(lon, 8), lat: round_to(lat, 8), east_m: None, north_m: None });
            out.outside_station = true;
            out.placement = SnapOutcome::External;
            (out.level_id, out.floor) = (None, None);
            return out;
        }
        let Some(point) = entity.point else {
            self.snap_audit.push(audit);
            return out;
        };

        let mut enu = aligner.place(point);
        out.placement = SnapOutcome::Helmert;
        match floor {
            None => out.placement = SnapOutcome::FloorUnresolved,
            Some(found) => {
                let low_precision = point.quantum_m >= config.snap_precision_threshold_m;
                if low_precision {
                    match snap::nearest(&package.targets, enu, found.floor, &lock, config.snap_max_distance_m) {
                        Some(hit) => {
                            let target = &package.targets[hit.target];
                            enu = [target.east_m, target.north_m];
                            out.placement = SnapOutcome::Snapped;
                            out.level_id = Some(target.level_id.clone());
                            out.route_node_id = Some(target.node_id);
                            (audit.target_id, audit.distance_m) = (Some(target.id.clone()), Some(round_to(hit.distance_m, 3)));
                        }
                        None => out.placement = SnapOutcome::NoTargetInReach,
                    }
                }
                if out.route_node_id.is_none() {
                    // Same locks as the snap: the routing node is never on another floor or fare side.
                    if let Some(hit) = snap::nearest(&package.targets, enu, found.floor, &lock, ROUTE_NODE_REACH_M) {
                        let target = &package.targets[hit.target];
                        out.route_node_id = Some(target.node_id);
                        out.level_id = Some(target.level_id.clone());
                    }
                }
            }
        }
        let (lon, lat) = aligner.frame.from_enu(enu);
        out.position = Some(Position { lon: round_to(lon, 8), lat: round_to(lat, 8), east_m: Some(round_to(enu[0], 3)), north_m: Some(round_to(enu[1], 3)) });
        if out.placement != SnapOutcome::Helmert {
            audit.outcome = out.placement;
            audit.level_id.clone_from(&out.level_id);
            self.snap_audit.push(audit);
        }
        out
    }
}

pub fn build(input: &DirectoryInput<'_>) -> DirectoryOutput {
    let mut placer = Placer { input, snap_audit: Vec::new(), fallback_floors: BTreeMap::new() };
    let data = &input.snapshot.data;
    let facilities: Vec<Entity> = data.facilities.iter().map(|e| placer.place(e)).collect();
    let stores: Vec<Entity> = data.stores.iter().map(|e| placer.place(e)).collect();

    let mut counts: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for entity in &facilities {
        for category in &entity.categories {
            counts.entry(category).or_default().0 += 1;
        }
    }
    for entity in &stores {
        for category in &entity.categories {
            counts.entry(category).or_default().1 += 1;
        }
    }
    // Known categories in their display order, then any the table does not know.
    let mut categories: Vec<Category> = CATEGORY_NAMES
        .iter()
        .filter_map(|(id, ja, en)| {
            counts.remove(id).map(|(facility_count, store_count)| Category { id: (*id).to_owned(), name: L10n::new(*ja, *en), facility_count, store_count })
        })
        .collect();
    categories.extend(counts.into_iter().map(|(id, (facility_count, store_count))| Category {
        id: id.to_owned(),
        name: L10n::new(id, id),
        facility_count,
        store_count,
    }));

    let mut warnings = data.warnings.clone();
    for (code, short_name) in &placer.fallback_floors {
        warnings.push(format!("floor code {code} is not in the station's floor map; matched {short_name} by name"));
    }
    let count = |outcome: SnapOutcome| placer.snap_audit.iter().filter(|row| row.outcome == outcome).count();
    for (outcome, what) in [
        (SnapOutcome::FloorUnresolved, "have a floor code that maps to no level"),
        (SnapOutcome::NoTargetInReach, "are low-precision with nothing to snap to on their floor and fare side"),
        (SnapOutcome::Unplaced, "have no usable coordinate"),
    ] {
        if count(outcome) > 0 {
            warnings.push(format!("{} record(s) {what}", count(outcome)));
        }
    }

    DirectoryOutput {
        doc: DirectoryDoc {
            schema_version: SCHEMA_VERSION,
            station_id: input.station.id.clone(),
            name: input.station.name.clone(),
            generated_at: rfc3339(input.now_ms),
            source: DataSource { as_of: rfc3339(input.snapshot.fetched_at_ms), stale: input.stale },
            categories,
            facilities,
            stores,
        },
        snap_audit: placer.snap_audit,
        warnings,
    }
}
