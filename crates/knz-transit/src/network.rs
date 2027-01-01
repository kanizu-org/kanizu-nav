//! `transit-network.v1` (SPEC §4.2): one railway's timetable for one service date.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::doc::{invalid, nullable, parse, DataMode, DocError, Name, NetworkSchema};
use crate::ids::{RailDirection, RailwayId, ServiceDate, ServiceKey, StationRef, TrainNumber, UnixMs};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkDoc {
    pub schema: NetworkSchema,
    pub railway: RailwayId,
    pub service_date: ServiceDate,
    /// Midnight of the service day. Stop times count seconds from here.
    pub service_day_start_unix_ms: UnixMs,
    pub valid_until_unix_ms: UnixMs,
    pub source: Source,
    pub geometry: Geometry,
    pub stations: Vec<NetworkStation>,
    pub services: Vec<Service>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub host_tier: HostTier,
    pub issued: ServiceDate,
    pub attribution_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostTier {
    Public,
    Registered,
    Challenge,
    /// Demo data. Refused outside [`DataMode::Demo`].
    Synthetic,
}

impl NetworkDoc {
    /// Says so itself, or names a line, station or direction that was invented.
    pub fn is_synthetic(&self) -> bool {
        self.source.host_tier == HostTier::Synthetic
            || self.railway.is_synthetic()
            || self.stations.iter().any(|s| s.id.is_synthetic())
            || self.services.iter().any(|s| s.direction.is_synthetic())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Geometry {
    pub kind: GeometryKind,
    /// Lon/lat × 10⁷ of a surveyed line. `null` for straight station-to-station lines.
    #[serde(deserialize_with = "nullable")]
    pub polyline_e7: Option<Vec<[i32; 2]>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeometryKind {
    /// Straight lines between stations, labelled schematic on screen.
    StationToStation,
    Surveyed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkStation {
    pub id: StationRef,
    pub name: Name,
    pub lon_e7: i32,
    pub lat_e7: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Service {
    pub train_number: TrainNumber,
    pub direction: RailDirection,
    pub train_type: Name,
    pub destination: Name,
    /// Set only when a source states the train's length.
    #[serde(deserialize_with = "nullable")]
    pub cars: Option<u8>,
    /// Station indexes after which the train changes direction.
    pub reverses_after: Vec<u16>,
    /// Stations where the train stops, in order. A station it passes is not listed.
    pub stops: Vec<Stop>,
}

/// `[station index, arrival_s | null, departure_s | null]`, seconds after service-day midnight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "(u16, Option<i32>, Option<i32>)", into = "(u16, Option<i32>, Option<i32>)")]
pub struct Stop {
    pub station: u16,
    pub arrival_s: Option<i32>,
    pub departure_s: Option<i32>,
}

impl From<(u16, Option<i32>, Option<i32>)> for Stop {
    fn from((station, arrival_s, departure_s): (u16, Option<i32>, Option<i32>)) -> Self {
        Self { station, arrival_s, departure_s }
    }
}

impl From<Stop> for (u16, Option<i32>, Option<i32>) {
    fn from(s: Stop) -> Self {
        (s.station, s.arrival_s, s.departure_s)
    }
}

impl Service {
    /// Position of `station` in `stops`.
    pub fn stop_pos(&self, station: u16) -> Option<usize> {
        self.stops.iter().position(|s| s.station == station)
    }

    /// Direction changes strictly between the stops at `a_pos` and `b_pos`.
    /// A reversal at A happens before boarding, one at B after alighting.
    pub fn reversals_between(&self, a_pos: usize, b_pos: usize) -> u32 {
        self.stops.get(a_pos + 1..b_pos).unwrap_or_default().iter().filter(|s| self.reverses_after.contains(&s.station)).count() as u32
    }
}

/// A network document that passed its checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    doc: NetworkDoc,
    stations: BTreeMap<StationRef, u16>,
}

impl Network {
    pub fn parse(bytes: &[u8], mode: DataMode) -> Result<Self, DocError> {
        Self::new(parse(bytes)?, mode)
    }

    pub fn new(doc: NetworkDoc, mode: DataMode) -> Result<Self, DocError> {
        if mode != DataMode::Demo && doc.is_synthetic() {
            return Err(DocError::SyntheticRefused);
        }
        if doc.valid_until_unix_ms <= doc.service_day_start_unix_ms {
            return Err(invalid("valid_until_unix_ms must be after the service day starts"));
        }
        match (doc.geometry.kind, &doc.geometry.polyline_e7) {
            (GeometryKind::StationToStation, None) => {}
            (GeometryKind::Surveyed, Some(line)) if line.len() >= 2 => {}
            _ => return Err(invalid("surveyed geometry needs a polyline of two points or more; station_to_station has none")),
        }
        if doc.stations.len() > usize::from(u16::MAX) {
            return Err(invalid("too many stations"));
        }
        let mut stations = BTreeMap::new();
        for (i, s) in doc.stations.iter().enumerate() {
            if stations.insert(s.id.clone(), i as u16).is_some() {
                return Err(invalid(format!("station {} is listed twice", s.id)));
            }
        }
        for service in &doc.services {
            check_service(service, doc.stations.len()).map_err(|why| invalid(format!("service {}: {why}", service.train_number)))?;
        }
        Ok(Self { doc, stations })
    }

    pub fn doc(&self) -> &NetworkDoc {
        &self.doc
    }

    pub fn railway(&self) -> &RailwayId {
        &self.doc.railway
    }

    pub fn service_date(&self) -> ServiceDate {
        self.doc.service_date
    }

    pub fn services(&self) -> &[Service] {
        &self.doc.services
    }

    pub fn station_index(&self, station: &StationRef) -> Option<u16> {
        self.stations.get(station).copied()
    }

    pub fn key(&self, service: &Service) -> ServiceKey {
        ServiceKey { railway: self.doc.railway.clone(), service_date: self.doc.service_date, train_number: service.train_number.clone() }
    }

    /// Unix time of `seconds` after this service day's midnight.
    pub fn unix_ms(&self, seconds: i32) -> UnixMs {
        self.doc.service_day_start_unix_ms + i64::from(seconds) * 1000
    }

    /// Whether the service day has begun and the document is still valid.
    /// Two service days overlap after midnight, until `valid_until_unix_ms`
    /// of the earlier one. See [`active_day`] for the one that counts.
    pub fn is_current(&self, now: UnixMs) -> bool {
        (self.doc.service_day_start_unix_ms..self.doc.valid_until_unix_ms).contains(&now)
    }

    /// Straight-line distance between two stations, in millimetres.
    pub fn straight_mm(&self, from: u16, to: u16) -> Option<f64> {
        let (a, b) = (self.doc.stations.get(usize::from(from))?, self.doc.stations.get(usize::from(to))?);
        const EARTH_MM: f64 = 6_371_008_800.0;
        let rad = |e7: i32| f64::from(e7) * 1e-7_f64.to_radians();
        let lat = (rad(a.lat_e7) + rad(b.lat_e7)) / 2.0;
        let (dx, dy) = ((rad(b.lon_e7) - rad(a.lon_e7)) * lat.cos(), rad(b.lat_e7) - rad(a.lat_e7));
        Some(EARTH_MM * dx.hypot(dy))
    }
}

/// The networks of `railway` for the one service day that is running at
/// `now`: the earliest current one. The next day's timetable offers nothing
/// before the earlier document expires, so a missed last train does not roll
/// on to the next morning (§11).
pub fn active_day<'n>(networks: &'n [Arc<Network>], railway: &RailwayId, now: UnixMs) -> Vec<&'n Network> {
    let mut active: Vec<&Network> = networks.iter().map(Arc::as_ref).filter(|n| n.railway() == railway && n.is_current(now)).collect();
    let day = active.iter().map(|n| n.service_date()).min();
    active.retain(|n| Some(n.service_date()) == day);
    active
}

fn check_service(service: &Service, station_count: usize) -> Result<(), String> {
    let stops = &service.stops;
    if stops.len() < 2 {
        return Err("needs two stops or more".into());
    }
    if service.cars == Some(0) {
        return Err("cars must be at least 1".into());
    }
    let mut previous: Option<i32> = None;
    for (i, stop) in stops.iter().enumerate() {
        if usize::from(stop.station) >= station_count {
            return Err(format!("stop {i} names station {} of {station_count}", stop.station));
        }
        if i > 0 && stops[i - 1].station == stop.station {
            return Err(format!("stop {i} repeats the previous station"));
        }
        let needs_departure = i + 1 < stops.len();
        let needs_arrival = i > 0;
        if (needs_departure && i == 0 && stop.departure_s.is_none()) || (needs_arrival && i + 1 == stops.len() && stop.arrival_s.is_none()) {
            return Err(format!("stop {i} lacks the time it needs"));
        }
        if stop.arrival_s.is_none() && stop.departure_s.is_none() {
            return Err(format!("stop {i} has no time"));
        }
        for t in [stop.arrival_s, stop.departure_s].into_iter().flatten() {
            if t < 0 || previous.is_some_and(|p| t < p) {
                return Err(format!("stop {i} goes back in time"));
            }
            previous = Some(t);
        }
    }
    if let Some(s) = service.reverses_after.iter().find(|&&s| !stops[1..stops.len() - 1].iter().any(|stop| stop.station == s)) {
        return Err(format!("reverses after station {s}, which is not an inner stop"));
    }
    Ok(())
}
