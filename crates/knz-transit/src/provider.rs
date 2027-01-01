//! Where the engine gets networks and live data (SPEC §4.5, §12).
//!
//! Hosts fetch; Rust validates. Both providers hand the engine the same
//! types, so the demo runs the production path.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::doc::{DataMode, DocError, Name};
use crate::ids::{RailDirection, RailwayId, ServiceDate, TrainNumber, UnixMs};
use crate::live::{LiveDoc, LiveTrain, UpstreamStatus};
use crate::network::{Geometry, GeometryKind, HostTier, Network, NetworkDoc, NetworkStation, Service, Source, Stop};

pub trait TransitDataProvider {
    fn network(&self, railway: &RailwayId, date: ServiceDate) -> Option<Arc<Network>>;
    fn live(&self, railway: &RailwayId) -> Option<Arc<LiveDoc>>;
    /// Demo providers advance; pushed providers do nothing.
    fn advance(&mut self, now: UnixMs);
}

/// Whether a pushed live document replaced the one held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LivePush {
    Accepted,
    /// Its `live_seq` is older than the one held, which stays.
    Older,
}

/// Documents the host fetched and pushed as bytes. Each is checked before it is kept.
#[derive(Debug, Clone)]
pub struct PushedProvider {
    mode: DataMode,
    networks: BTreeMap<(RailwayId, ServiceDate), Arc<Network>>,
    live: BTreeMap<RailwayId, Arc<LiveDoc>>,
}

impl PushedProvider {
    pub fn new(mode: DataMode) -> Self {
        Self { mode, networks: BTreeMap::new(), live: BTreeMap::new() }
    }

    pub fn push_network(&mut self, bytes: &[u8]) -> Result<Arc<Network>, DocError> {
        let network = Arc::new(Network::parse(bytes, self.mode)?);
        self.networks.insert((network.railway().clone(), network.service_date()), network.clone());
        Ok(network)
    }

    /// `live_seq` never goes backwards: an older document is ignored.
    pub fn push_live(&mut self, bytes: &[u8]) -> Result<LivePush, DocError> {
        let doc = LiveDoc::parse(bytes)?;
        if self.mode != DataMode::Demo && doc.is_synthetic() {
            return Err(DocError::SyntheticRefused);
        }
        if self.live.get(&doc.railway).is_some_and(|held| held.live_seq > doc.live_seq) {
            return Ok(LivePush::Older);
        }
        self.live.insert(doc.railway.clone(), Arc::new(doc));
        Ok(LivePush::Accepted)
    }
}

impl TransitDataProvider for PushedProvider {
    fn network(&self, railway: &RailwayId, date: ServiceDate) -> Option<Arc<Network>> {
        self.networks.get(&(railway.clone(), date)).cloned()
    }

    fn live(&self, railway: &RailwayId) -> Option<Arc<LiveDoc>> {
        self.live.get(railway).cloned()
    }

    fn advance(&mut self, _now: UnixMs) {}
}

/// The demo timeline of §12. `T` is 09:00:00 JST on 2030-01-01.
pub mod demo {
    use crate::ids::UnixMs;

    pub const T_UNIX_MS: UnixMs = 1_893_456_000_000;
    /// The demo clock starts one minute before `T`.
    pub const CLOCK_START_UNIX_MS: UnixMs = T_UNIX_MS - 60_000;
    /// `T` in seconds after service-day midnight.
    pub const T_S: i32 = 32_400;
    pub const SERVICE_DAY_START_UNIX_MS: UnixMs = T_UNIX_MS - T_S as i64 * 1000;
    pub const RAILWAY: &str = "odpt.Railway:Synthetic.Demo";
    pub const EASTBOUND: &str = "odpt.RailDirection:Synthetic.Eastbound";
    pub const STATION_PREV: &str = "odpt.Station:Synthetic.Demo.Prev";
    pub const STATION_A: &str = "odpt.Station:Synthetic.Demo.A";
    pub const STATION_B: &str = "odpt.Station:Synthetic.Demo.B";
    pub const STATION_NEXT: &str = "odpt.Station:Synthetic.Demo.Next";
    /// The source polls every 20 s; a sighting is stamped at the poll.
    pub const POLL_MS: i64 = 20_000;
    /// A sighting stays valid for five minutes, as ODPT's `dct:valid`.
    pub const VALID_MS: i64 = 300_000;
    /// Trains are reported from a minute before they leave the first stop
    /// until a minute after they reach the last.
    pub const REPORTED_MS: i64 = 60_000;
}

/// `(number, express, delay_s, [(station, arrival_s, departure_s)])`, seconds relative to `T`.
type DemoService = (&'static str, bool, i32, &'static [(u16, Option<i32>, Option<i32>)]);

const DEMO_SERVICES: [DemoService; 4] = [
    // Passes B: shown, never offered.
    ("X1", true, 0, &[(0, None, Some(-150)), (1, Some(90), Some(120)), (3, Some(330), None)]),
    // Fastest. Too tight for a slow traveller.
    ("L1", false, 60, &[(0, None, Some(-120)), (1, Some(150), Some(180)), (2, Some(420), Some(450)), (3, Some(660), None)]),
    // StepFree, for car 2, and for car 6 after the outage.
    ("L2", false, 0, &[(0, None, Some(120)), (1, Some(390), Some(420)), (2, Some(660), Some(690)), (3, Some(900), None)]),
    // Reserve.
    ("L3", false, 0, &[(0, None, Some(360)), (1, Some(630), Some(660)), (2, Some(900), Some(930)), (3, Some(1140), None)]),
];

fn id<T: TryFrom<String>>(text: &str) -> T
where
    T::Error: std::fmt::Debug,
{
    T::try_from(text.to_owned()).expect("demo identifiers are valid")
}

fn name(ja: &str, en: &str) -> Name {
    Name { ja: ja.into(), en: Some(en.into()) }
}

/// The demo network document, exactly as a gateway would serve it.
pub fn demo_network_doc() -> NetworkDoc {
    let date = ServiceDate::new(2030, 1, 1).expect("valid date");
    let station = |id_text: &str, ja: &str, en: &str, lon_e7: i32| NetworkStation { id: id(id_text), name: name(ja, en), lon_e7, lat_e7: 300_000_000 };
    NetworkDoc {
        schema: Default::default(),
        railway: id(demo::RAILWAY),
        service_date: date,
        service_day_start_unix_ms: demo::SERVICE_DAY_START_UNIX_MS,
        valid_until_unix_ms: demo::SERVICE_DAY_START_UNIX_MS + 28 * 3_600_000,
        source: Source { host_tier: HostTier::Synthetic, issued: date, attribution_id: "synthetic".into() },
        geometry: Geometry { kind: GeometryKind::StationToStation, polyline_e7: None },
        stations: vec![
            station(demo::STATION_PREV, "架空前", "Prev", 1_499_960_000),
            station(demo::STATION_A, "架空A", "Demo A", 1_500_100_000),
            station(demo::STATION_B, "架空B", "Demo B", 1_500_255_500),
            station(demo::STATION_NEXT, "架空次", "Next", 1_500_390_000),
        ],
        services: DEMO_SERVICES
            .iter()
            .map(|&(number, express, _, stops)| Service {
                train_number: id(number),
                direction: id(demo::EASTBOUND),
                train_type: if express { name("急行", "Express") } else { name("各停", "Local") },
                destination: name("架空終点", "Demo Terminus"),
                cars: None,
                reverses_after: Vec::new(),
                stops: stops
                    .iter()
                    .map(|&(station, arrival, departure)| Stop {
                        station,
                        arrival_s: arrival.map(|s| demo::T_S + s),
                        departure_s: departure.map(|s| demo::T_S + s),
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// Where a demo train is at `at`, as a source would report it.
fn demo_position(stops: &[(u16, Option<i32>, Option<i32>)], delay_s: i32, at: UnixMs) -> Option<(u16, Option<u16>)> {
    let t = |s: Option<i32>| s.map(|s| demo::T_UNIX_MS + i64::from(s + delay_s) * 1000);
    let first = t(stops.first()?.2)?;
    let last = t(stops.last()?.1)?;
    if at < first - demo::REPORTED_MS || at >= last + demo::REPORTED_MS {
        return None;
    }
    for (i, &(station, arrival, departure)) in stops.iter().enumerate() {
        let leaves = t(departure);
        if leaves.is_none_or(|leaves| at < leaves) && t(arrival).is_none_or(|arrives| at >= arrives) {
            return Some((station, None));
        }
        let next = stops.get(i + 1)?;
        if leaves.is_some_and(|leaves| at >= leaves) && t(next.1).is_some_and(|arrives| at < arrives) {
            return Some((station, Some(next.0)));
        }
    }
    None
}

/// The live document a source would give at `now` (§12): polls every 20 s, L1 runs 60 s late.
pub fn demo_live_doc(now: UnixMs) -> LiveDoc {
    let polled = now.div_euclid(demo::POLL_MS) * demo::POLL_MS;
    let trains = DEMO_SERVICES
        .iter()
        .filter_map(|&(number, _, delay_s, stops)| {
            let (from, to) = demo_position(stops, delay_s, polled)?;
            Some(LiveTrain {
                train_number: id::<TrainNumber>(number),
                direction: id::<RailDirection>(demo::EASTBOUND),
                from,
                to,
                delay_s: Some(delay_s),
                cars: None,
                observed_at_unix_ms: polled,
                valid_until_unix_ms: polled + demo::VALID_MS,
            })
        })
        .collect();
    LiveDoc {
        schema: Default::default(),
        railway: id(demo::RAILWAY),
        live_seq: polled.div_euclid(demo::POLL_MS).max(0) as u64,
        generated_at_unix_ms: polled,
        upstream: UpstreamStatus::Ok,
        notices: Vec::new(),
        trains,
    }
}

/// The demo timeline, deterministic in `now`.
#[derive(Debug, Clone)]
pub struct ScriptedProvider {
    network: Arc<Network>,
    live: Arc<LiveDoc>,
}

impl ScriptedProvider {
    /// Starts at the demo clock's first instant, `T − 60 s`.
    pub fn new() -> Self {
        let network = Network::new(demo_network_doc(), DataMode::Demo).expect("the demo network is valid");
        Self { network: Arc::new(network), live: Arc::new(demo_live_doc(demo::CLOCK_START_UNIX_MS)) }
    }
}

impl Default for ScriptedProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl TransitDataProvider for ScriptedProvider {
    fn network(&self, railway: &RailwayId, date: ServiceDate) -> Option<Arc<Network>> {
        (self.network.railway() == railway && self.network.service_date() == date).then(|| self.network.clone())
    }

    fn live(&self, railway: &RailwayId) -> Option<Arc<LiveDoc>> {
        (&self.live.railway == railway).then(|| self.live.clone())
    }

    fn advance(&mut self, now: UnixMs) {
        self.live = Arc::new(demo_live_doc(now));
    }
}
