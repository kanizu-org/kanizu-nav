//! An invented rail operator in the public ODPT shape, and a source that
//! answers, fails or hangs on request. Rows go through the real decoder.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use nav_gateway::clock::{rfc3339, Clock, ManualClock};
use nav_gateway::config::{Secret, ServerConfig, TransitConfig};
use nav_gateway::gateway::Gateway;
use nav_gateway::transit::{Dataset, FeedEntitlement, HostTier, LiveBundle, OdptSource, StaticBundle, TransitRunner, TransitSource};
use nav_gateway::upstream::UpstreamError;
use serde_json::{json, Value};

pub const OPERATOR: &str = "odpt.Operator:Toei";
pub const PAPER: &str = "odpt.Railway:Toei.Paper";
pub const INK: &str = "odpt.Railway:Toei.Ink";
pub const ATTRIBUTION: &str = "paper";
pub const INDEX: &str = "/cdn/transit/index.json";
pub const PAPER_LIVE: &str = "/cdn/transit/live/toei-paper.json";
const DIRECTION: &str = "odpt.RailDirection:Toei.Sunward";

pub fn demo_server() -> ServerConfig {
    ServerConfig::from_lookup(|name| (name == "NAV_GATEWAY_DEMO").then(|| "1".to_owned())).unwrap()
}

pub fn config(tier: HostTier, api_key: Option<&str>) -> TransitConfig {
    let entitlement = |dataset| FeedEntitlement {
        id: format!("paper-{dataset:?}"),
        tier,
        operator: OPERATOR.into(),
        dataset,
        licence: "test-only".into(),
        attribution_id: ATTRIBUTION.into(),
        may_redistribute_normalized: true,
        checked_on: "2029-01-01".into(),
    };
    TransitConfig {
        entitlements: Dataset::ALL.map(entitlement).to_vec(),
        api_key: api_key.map(Secret::new),
        gtfs_path: "no-such-calendar.zip".into(),
        calendar_ids: BTreeMap::new(),
        rollover_s: 3 * 3_600,
    }
}

fn station(line: &str, suffix: &str) -> String {
    format!("{}.{suffix}", line.replace("Railway", "Station"))
}

pub struct Rail {
    decoder: OdptSource,
    clock: Arc<ManualClock>,
    statics: Mutex<Result<StaticBundle, UpstreamError>>,
    live: Mutex<Result<LiveBundle, UpstreamError>>,
    /// When each live poll arrived.
    pub polls: Mutex<Vec<tokio::time::Instant>>,
    pub static_fetches: AtomicUsize,
    /// While a test holds the write half, every request hangs.
    pub gate: tokio::sync::RwLock<()>,
}

impl Rail {
    /// Two railways with a train each.
    pub fn new(server: &ServerConfig, config: TransitConfig, clock: Arc<ManualClock>) -> Arc<Self> {
        let decoder = OdptSource::new(server, config, clock.clone()).unwrap();
        let rail = Self {
            decoder,
            clock,
            statics: Mutex::new(Err(UpstreamError::NotConfigured)),
            live: Mutex::new(Err(UpstreamError::NotConfigured)),
            polls: Mutex::default(),
            static_fetches: AtomicUsize::default(),
            gate: tokio::sync::RwLock::default(),
        };
        rail.set_lines(&[PAPER, INK], &["A", "B"]);
        rail.set_trains(vec![rail.train(PAPER, "P1"), rail.train(INK, "P1")]).unwrap();
        Arc::new(rail)
    }

    pub fn public(clock: Arc<ManualClock>) -> Arc<Self> {
        Self::new(&demo_server(), config(HostTier::Public, None), clock)
    }

    /// Every line calls at `stops`, in this order.
    pub fn set_lines(&self, lines: &[&str], stops: &[&str]) {
        let (mut railways, mut stations, mut trips) = (Vec::new(), Vec::new(), Vec::new());
        for line in lines {
            let order: Vec<Value> = stops.iter().enumerate().map(|(i, s)| json!({ "odpt:index": i, "odpt:station": station(line, s) })).collect();
            railways.push(json!({ "odpt:operator": OPERATOR, "owl:sameAs": line, "odpt:stationOrder": order }));
            for (i, stop) in stops.iter().enumerate() {
                stations.push(json!({ "odpt:operator": OPERATOR, "odpt:railway": line, "owl:sameAs": station(line, stop),
                    "odpt:stationTitle": { "ja": format!("架空{stop}"), "en": stop }, "geo:long": 150.0 + i as f64 * 0.01, "geo:lat": 30.0 }));
            }
            trips.push(json!({ "odpt:operator": OPERATOR, "odpt:railway": line, "odpt:railDirection": DIRECTION, "odpt:trainNumber": "P1",
                "odpt:calendar": "odpt.Calendar:Daily", "odpt:trainType": "odpt.TrainType:Toei.Local", "odpt:destinationStation": [station(line, stops[1])],
                "odpt:trainTimetableObject": [
                    { "odpt:departureStation": station(line, stops[0]), "odpt:departureTime": "09:03" },
                    { "odpt:arrivalStation": station(line, stops[1]), "odpt:arrivalTime": "09:10" }] }));
        }
        let [railways, stations, trips] = [railways, stations, trips].map(|rows| serde_json::to_vec(&rows).unwrap());
        let calendar = "service_id,monday,tuesday,wednesday,thursday,friday,saturday,sunday,start_date,end_date\nDaily,1,1,1,1,1,1,1,20000101,20991231\n";
        *self.statics.lock().unwrap() = Ok(self.decoder.decode_static(&railways, &stations, &trips, calendar, "service_id,date,exception_type\n").unwrap());
    }

    pub fn fail_static(&self, error: UpstreamError) {
        *self.statics.lock().unwrap() = Err(error);
    }

    /// A train at the first station, seen now.
    pub fn train(&self, line: &str, number: &str) -> Value {
        let now = self.clock.now_ms();
        json!({ "odpt:operator": OPERATOR, "odpt:railway": line, "odpt:railDirection": DIRECTION, "odpt:trainNumber": number,
            "odpt:fromStation": station(line, "A"), "odpt:delay": 60, "dc:date": rfc3339(now), "dct:valid": rfc3339(now + 300_000) })
    }

    /// What the next polls answer. Rows the decoder refuses make them fail.
    pub fn set_trains(&self, rows: Vec<Value>) -> Result<(), UpstreamError> {
        let decoded = self.decoder.decode_live(json!(rows).to_string().as_bytes(), b"[]", false);
        let outcome = decoded.as_ref().map(|_| ()).map_err(Clone::clone);
        *self.live.lock().unwrap() = decoded;
        outcome
    }

    pub fn fail_live(&self, error: UpstreamError) {
        *self.live.lock().unwrap() = Err(error);
    }

    pub fn poll_count(&self) -> usize {
        self.polls.lock().unwrap().len()
    }
}

#[async_trait::async_trait]
impl TransitSource for Rail {
    async fn fetch_static(&self) -> Result<StaticBundle, UpstreamError> {
        self.static_fetches.fetch_add(1, Ordering::SeqCst);
        let _open = self.gate.read().await;
        self.statics.lock().unwrap().clone()
    }

    async fn fetch_live(&self) -> Result<LiveBundle, UpstreamError> {
        self.polls.lock().unwrap().push(tokio::time::Instant::now());
        let _open = self.gate.read().await;
        self.live.lock().unwrap().clone()
    }
}

/// A runner for a public feed. Nothing runs until the test says so.
pub fn runner(gateway: &Arc<Gateway>, rail: &Arc<Rail>) -> Arc<TransitRunner> {
    Arc::new(TransitRunner::new(gateway.clone(), rail.clone(), &config(HostTier::Public, None).entitlements[0]))
}
