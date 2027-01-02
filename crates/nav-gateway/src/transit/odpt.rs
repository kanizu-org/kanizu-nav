//! ODPT wire format. Only the static endpoints use `.json`; the live endpoints are queries.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use async_trait::async_trait;
use knz_core::package::zip::{ArchiveIndex, ZipLimits};
use knz_transit::doc::Name;
use knz_transit::ids::{RailDirection, RailwayId, StationRef, TrainNumber};
use knz_transit::live::{Notice, NoticeKind, UpstreamStatus};
use knz_transit::network::{NetworkStation, Source};
use knz_transit::Network;
use reqwest::{header, Client, Method, Request, Response, StatusCode, Url};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::Value;

use super::compile::jst_date;
use super::source::{HostTier, LiveBundle, StaticBundle, TransitSource};
use crate::clock::Clock;
use crate::config::{ConfigError, Secret, ServerConfig, TransitConfig};
use crate::upstream::UpstreamError;

const WIRE: UpstreamError = UpstreamError::Decode("ODPT");
const GTFS: UpstreamError = UpstreamError::Decode("GTFS calendars");
const DUMP_HOST: &str = "dataodpt.blob.core.windows.net";
const OEDO: &str = "odpt.Railway:Toei.Oedo";

pub struct OdptSource {
    config: TransitConfig,
    client: Client,
    clock: Arc<dyn Clock>,
}

impl OdptSource {
    pub fn new(server: &ServerConfig, config: TransitConfig, clock: Arc<dyn Clock>) -> Result<Self, ConfigError> {
        config.validate(server)?;
        // Handle signed dump redirects explicitly; never let the HTTP client forward credentials.
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| ConfigError::Invalid("transit feed", "HTTP client unavailable"))?;
        Ok(Self { config, client, clock })
    }

    async fn get(&self, endpoint: &'static str) -> Result<(Vec<u8>, bool), UpstreamError> {
        let classify = |err: reqwest::Error| if err.is_timeout() { UpstreamError::Timeout } else { UpstreamError::Unreachable };
        let feed = &self.config.entitlements[0];
        let url = endpoint_url(feed.tier, &feed.operator, endpoint, self.config.api_key.as_ref());
        let sent = self.clock.now_ms();
        let mut response =
            fetch_response(
                endpoint,
                url,
                DUMP_HOST,
                self.config.api_key.as_ref(),
                |request| async move { self.client.execute(request).await.map_err(classify) },
            )
            .await?;
        let received = self.clock.now_ms();
        let skewed = clock_skew(response.headers().get(header::DATE).and_then(|v| v.to_str().ok()), sent, received);
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(classify)? {
            if body.len() + chunk.len() > 128 << 20 {
                return Err(WIRE);
            }
            body.extend_from_slice(&chunk);
        }
        Ok((body, skewed))
    }

    // Dumps can include other operators even when a query filter was supplied. Filter before
    // decoding the type-specific fields; never include a serde error or an echoed key in output.
    fn rows<T: DeserializeOwned>(&self, bytes: &[u8]) -> Result<Vec<T>, UpstreamError> {
        let rows: Vec<Value> = serde_json::from_slice(bytes).map_err(|_| WIRE)?;
        let feed = &self.config.entitlements[0];
        let mut result = Vec::new();
        for row in rows {
            if row.get("odpt:operator").and_then(Value::as_str).ok_or(WIRE)? != feed.operator {
                continue;
            }
            if self.config.api_key.as_ref().is_some_and(|key| contains_key(&row, key.expose())) {
                return Err(WIRE);
            }
            // Toei's tram reports vehicle rather than train numbers; it isn't a subway feed.
            if matches!(
                row.get("odpt:railway").or_else(|| row.get("owl:sameAs")).and_then(Value::as_str),
                Some("odpt.Railway:Toei.Arakawa" | "odpt.Railway:Toei.TodenArakawa")
            ) {
                continue;
            }
            result.push(serde_json::from_value(row).map_err(|_| WIRE)?);
        }
        Ok(result)
    }

    /// Same admission and projection for offline recordings and for the HTTP path.
    pub fn decode_static(&self, railways: &[u8], stations: &[u8], timetables: &[u8], calendar: &str, dates: &str) -> Result<StaticBundle, UpstreamError> {
        let feed = &self.config.entitlements[0];
        let mut by_line = BTreeMap::<_, BTreeMap<_, _>>::new();
        for station in self.rows::<Station>(stations)? {
            if station.lon.abs() > 180.0 || station.lat.abs() > 90.0 {
                return Err(WIRE);
            }
            let s = NetworkStation {
                id: station.id,
                name: station.title.or_else(|| station.name.map(|ja| Label { ja, en: None })).ok_or(WIRE)?.into(),
                lon_e7: (station.lon * 1e7).round() as i32,
                lat_e7: (station.lat * 1e7).round() as i32,
            };
            if by_line.entry(station.line).or_default().insert(s.id.clone(), s).is_some() {
                return Err(WIRE);
            }
        }
        let mut lines = BTreeMap::new();
        for mut line in self.rows::<Railway>(railways)? {
            let mut available = by_line.remove(&line.id).ok_or(WIRE)?;
            let mut ordered = Vec::new();
            line.order.sort_by_key(|s| s.index);
            // A figure-six may name the junction twice. Index it once, not its visits.
            let mut seen = BTreeSet::new();
            for stop in line.order {
                if seen.insert(stop.id.clone()) {
                    ordered.push(available.remove(&stop.id).ok_or(WIRE)?);
                }
            }
            ordered.extend(available.into_values());
            lines.insert(line.id, ordered);
        }
        let trips: Vec<Timetable> = self.rows(timetables)?;
        if lines.is_empty() || trips.is_empty() || trips.iter().any(|t| !lines.contains_key(&t.line)) {
            return Err(WIRE);
        }
        Ok(StaticBundle {
            source: Source { host_tier: feed.tier.into(), issued: jst_date(self.clock.now_ms()).ok_or(WIRE)?, attribution_id: feed.attribution_id.clone() },
            stations: lines,
            trips,
            calendar: calendar.into(),
            dates: dates.into(),
            calendar_ids: self.config.calendar_ids.clone(),
            rollover_s: self.config.rollover_s,
        })
    }

    pub fn decode_live(&self, trains: &[u8], information: &[u8], skewed: bool) -> Result<LiveBundle, UpstreamError> {
        let feed = &self.config.entitlements[0];
        Ok(LiveBundle {
            tier: feed.tier,
            attribution_id: feed.attribution_id.clone(),
            trains: self.rows(trains)?,
            upstream: if skewed { UpstreamStatus::Degraded } else { UpstreamStatus::Ok },
            notices: self.rows::<Information>(information)?.into_iter().map(Information::notice).collect(),
        })
    }
}

#[async_trait]
impl TransitSource for OdptSource {
    async fn fetch_static(&self) -> Result<StaticBundle, UpstreamError> {
        let (railways, _) = self.get("Railway.json").await?;
        let (stations, _) = self.get("Station.json").await?;
        let (trips, _) = self.get("TrainTimetable.json").await?;
        let path = self.config.gtfs_path.clone();
        let (calendar, dates) = tokio::task::spawn_blocking(move || calendars(&path)).await.map_err(|_| GTFS)??;
        self.decode_static(&railways, &stations, &trips, &calendar, &dates)
    }

    async fn fetch_live(&self) -> Result<LiveBundle, UpstreamError> {
        let (trains, skewed) = self.get("Train").await?;
        let (info, info_skewed) = self.get("TrainInformation").await?;
        self.decode_live(&trains, &info, skewed || info_skewed)
    }
}

/// The request after a 302/303/307 is built from scratch, never by joining the signed
/// Location to a credential-bearing URL. A second redirect goes straight to check_status.
async fn fetch_response<F: std::future::Future<Output = Result<Response, UpstreamError>>>(
    endpoint: &str,
    url: Url,
    dump_host: &str,
    key: Option<&Secret>,
    mut send: impl FnMut(Request) -> F,
) -> Result<Response, UpstreamError> {
    let mut response = send(Request::new(Method::GET, url)).await?;
    let status = response.status();
    if matches!(endpoint, "Railway.json" | "Station.json" | "TrainTimetable.json")
        && matches!(status, StatusCode::FOUND | StatusCode::SEE_OTHER | StatusCode::TEMPORARY_REDIRECT)
    {
        let rejected = UpstreamError::Rejected(status.as_u16());
        let target = response.headers().get(header::LOCATION).and_then(|h| h.to_str().ok()).and_then(|s| Url::parse(s).ok()).ok_or_else(|| rejected.clone())?;
        if target.scheme() != "https"
            || target.host_str() != Some(dump_host)
            || target.port().is_some()
            || !target.username().is_empty()
            || target.password().is_some()
            || target.fragment().is_some()
            || key.is_some_and(|k| target.as_str().contains(k.expose()))
            || target.query_pairs().any(|(name, value)| name.eq_ignore_ascii_case("acl:consumerKey") || key.is_some_and(|k| value.contains(k.expose())))
        {
            return Err(rejected);
        }
        response = send(Request::new(Method::GET, target)).await?;
    }
    check_status(response.status())?;
    Ok(response)
}

fn endpoint_url(tier: HostTier, operator: &str, endpoint: &'static str, key: Option<&Secret>) -> Url {
    let host = match tier {
        HostTier::Public => "api-public.odpt.org",
        HostTier::Registered => "api.odpt.org",
        HostTier::Challenge => "api-challenge.odpt.org",
    };
    let mut url = Url::parse(&format!("https://{host}/api/v4/odpt:{endpoint}")).expect("fixed ODPT endpoint");
    url.query_pairs_mut().append_pair("odpt:operator", operator);
    if let Some(key) = key.filter(|_| tier != HostTier::Public) {
        url.query_pairs_mut().append_pair("acl:consumerKey", key.expose());
    }
    url
}

fn contains_key(row: &Value, key: &str) -> bool {
    match row {
        Value::String(s) => s.contains(key),
        Value::Array(a) => a.iter().any(|v| contains_key(v, key)),
        Value::Object(o) => o.values().any(|v| contains_key(v, key)),
        _ => false,
    }
}

fn check_status(status: StatusCode) -> Result<(), UpstreamError> {
    if status.is_success() {
        Ok(())
    } else if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
        Err(UpstreamError::Unavailable(status.as_u16()))
    } else {
        Err(UpstreamError::Rejected(status.as_u16()))
    }
}

fn clock_skew(date: Option<&str>, sent: i64, received: i64) -> bool {
    let sample = date.and_then(|d| httpdate::parse_http_date(d).ok()).and_then(|d| d.duration_since(UNIX_EPOCH).ok());
    sample.is_none_or(|d| (d.as_millis() as i64 + 500).abs_diff(sent.midpoint(received)) > 5_000)
}

fn calendars(path: &Path) -> Result<(String, String), UpstreamError> {
    let read = |name| std::fs::read_to_string(path.join(name)).map_err(|_| GTFS);
    if path.is_dir() {
        return Ok((read("calendar.txt")?, read("calendar_dates.txt")?));
    }
    let bytes = std::fs::read(path).map_err(|_| GTFS)?;
    calendar_zip(&bytes)
}

fn calendar_zip(bytes: &[u8]) -> Result<(String, String), UpstreamError> {
    let archive = ArchiveIndex::parse(bytes, ZipLimits::default()).map_err(|_| GTFS)?;
    let read = |name| {
        let data = archive.read(bytes, name, 4 << 20).map_err(|_| GTFS)?;
        String::from_utf8(data.into_owned()).map_err(|_| GTFS)
    };
    Ok((read("calendar.txt")?, read("calendar_dates.txt")?))
}

#[derive(Deserialize)]
struct Railway {
    #[serde(rename = "owl:sameAs")]
    id: RailwayId,
    #[serde(rename = "odpt:stationOrder", default)]
    order: Vec<OrderedStation>,
}

#[derive(Deserialize)]
struct OrderedStation {
    #[serde(rename = "odpt:index")]
    index: u32,
    #[serde(rename = "odpt:station")]
    id: StationRef,
}

#[derive(Deserialize)]
struct Station {
    #[serde(rename = "owl:sameAs")]
    id: StationRef,
    #[serde(rename = "odpt:railway")]
    line: RailwayId,
    #[serde(rename = "odpt:stationTitle")]
    title: Option<Label>,
    #[serde(rename = "dc:title")]
    name: Option<String>,
    #[serde(rename = "geo:long")]
    lon: f64,
    #[serde(rename = "geo:lat")]
    lat: f64,
}

#[derive(Clone, Deserialize)]
pub(super) struct Timetable {
    #[serde(rename = "odpt:railway")]
    pub line: RailwayId,
    #[serde(rename = "odpt:trainNumber")]
    pub number: TrainNumber,
    #[serde(rename = "odpt:railDirection")]
    pub direction: RailDirection,
    #[serde(rename = "odpt:calendar")]
    pub calendar: String,
    #[serde(rename = "odpt:trainType")]
    pub train_type: String,
    #[serde(rename = "odpt:destinationStation", default)]
    pub destination: Vec<StationRef>,
    #[serde(rename = "odpt:carComposition")]
    pub cars: Option<u8>,
    #[serde(rename = "odpt:trainTimetableObject")]
    pub stops: Vec<TimedStop>,
}

#[derive(Clone, Deserialize)]
pub(super) struct TimedStop {
    #[serde(rename = "odpt:arrivalStation")]
    pub arrival: Option<StationRef>,
    #[serde(rename = "odpt:departureStation")]
    pub departure: Option<StationRef>,
    #[serde(rename = "odpt:arrivalTime")]
    pub arrival_time: Option<String>,
    #[serde(rename = "odpt:departureTime")]
    pub departure_time: Option<String>,
}

#[derive(Clone, Deserialize)]
pub(super) struct Train {
    #[serde(rename = "odpt:railway")]
    pub line: RailwayId,
    #[serde(rename = "odpt:trainNumber")]
    pub number: TrainNumber,
    #[serde(rename = "odpt:railDirection")]
    pub direction: RailDirection,
    #[serde(rename = "odpt:fromStation")]
    pub from: Option<StationRef>,
    #[serde(rename = "odpt:toStation")]
    pub to: Option<StationRef>,
    #[serde(rename = "odpt:carComposition")]
    pub cars: Option<u8>,
    #[serde(rename = "odpt:delay")]
    pub delay: Option<i32>,
    #[serde(rename = "dc:date")]
    pub observed: String,
    #[serde(rename = "dct:valid")]
    pub valid: String,
}

/// Oedo numbers can omit a trailing 1/2 in one feed. Preserve the timetable key, and don't
/// resolve an ambiguous abbreviation or truncate a number that already matches.
pub(super) fn timetable_number(n: &Network, number: &TrainNumber, direction: Option<&RailDirection>) -> TrainNumber {
    if n.railway().as_str() == OEDO {
        let live = number.as_str();
        let mut matches = n.services().iter().filter(|s| {
            let scheduled = s.train_number.as_str();
            direction.is_none_or(|d| d == &s.direction)
                && (scheduled == live || scheduled.strip_suffix(['1', '2']) == Some(live) || live.strip_suffix(['1', '2']) == Some(scheduled))
        });
        if let (Some(s), None) = (matches.next(), matches.next()) {
            return s.train_number.clone();
        }
    }
    number.clone()
}

#[derive(Deserialize)]
struct Label {
    ja: String,
    en: Option<String>,
}
impl From<Label> for Name {
    fn from(l: Label) -> Self {
        Self { ja: l.ja, en: l.en }
    }
}

#[derive(Deserialize)]
struct Information {
    #[serde(rename = "odpt:railway")]
    line: Option<RailwayId>,
    #[serde(rename = "odpt:trainNumber")]
    number: Option<TrainNumber>,
    #[serde(rename = "odpt:trainInformationStatus")]
    status: Option<Label>,
    #[serde(rename = "odpt:trainInformationText")]
    text: Label,
}

impl Information {
    fn notice(self) -> (Option<RailwayId>, Notice) {
        let kind = match self.status.as_ref().map(|l| l.ja.as_str()) {
            Some("運転見合わせ" | "運転休止") => NoticeKind::Suspended,
            Some("運休") => NoticeKind::Cancelled,
            _ => NoticeKind::Info,
        };
        (self.line, Notice { kind, train_number: self.number, text: self.text.into() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use knz_core::testkit::{Compression, ZipWriter};

    #[test]
    fn requests_are_bound_to_the_reviewed_host() {
        let key = crate::config::Secret::new("planted&key");
        let operator = "odpt.Operator:Paper";
        for (tier, host) in [(HostTier::Public, "api-public.odpt.org"), (HostTier::Registered, "api.odpt.org"), (HostTier::Challenge, "api-challenge.odpt.org")]
        {
            for endpoint in ["Railway.json", "Station.json", "TrainTimetable.json", "Train", "TrainInformation"] {
                let url = endpoint_url(tier, operator, endpoint, Some(&key));
                assert_eq!(url.scheme(), "https");
                assert_eq!(url.host_str(), Some(host));
                assert_eq!(url.path(), format!("/api/v4/odpt:{endpoint}"));
                let pairs: BTreeMap<_, _> = url.query_pairs().collect();
                assert_eq!(pairs["odpt:operator"], operator);
                assert_eq!(pairs.get("acl:consumerKey").map(|s| s.as_ref()), (tier != HostTier::Public).then_some("planted&key"));
            }
        }
    }

    #[tokio::test]
    async fn static_dump_follows_one_clean_https_hop_only() {
        const SIGNED: &str = "https://dataodpt.blob.core.windows.net/files-open/dumps/example?sig=planted-signature%2B";
        #[derive(Clone, Default)]
        struct Capture(Arc<std::sync::Mutex<Vec<u8>>>);
        impl std::io::Write for Capture {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let logs = Capture::default();
        let sink = logs.clone();
        let _guard = tracing::subscriber::set_default(crate::logging::subscriber(Some("trace"), move || sink.clone(), false));
        let key = Secret::new("planted-key");
        let response = |code, location| Response::from(axum::http::Response::builder().status(code).header(header::LOCATION, location).body("").unwrap());
        for code in [302, 303, 307] {
            let first = endpoint_url(HostTier::Registered, "odpt.Operator:Paper", "Station.json", Some(&key));
            let mut requests = vec![];
            let result = fetch_response("Station.json", first, DUMP_HOST, Some(&key), |request| {
                requests.push(request);
                std::future::ready(Ok(response(if requests.len() == 1 { code } else { 200 }, SIGNED)))
            })
            .await;
            assert!(result.is_ok());
            assert_eq!(requests.len(), 2);
            assert!(requests[0].url().as_str().contains("planted-key"));
            assert!(requests[1].url().as_str() == SIGNED);
            assert!(requests[1].headers().is_empty());
        }
        for (endpoint, code, location, expected) in [
            ("Train", 302, SIGNED, 1),
            ("TrainInformation", 307, SIGNED, 1),
            ("Railway.json", 301, SIGNED, 1),
            ("Station.json", 302, "https://dataodpt.blob.core.windows.net.invalid/?sig=planted-signature", 1),
            ("Station.json", 302, "http://dataodpt.blob.core.windows.net/dump", 1),
            ("Station.json", 302, "https://user@dataodpt.blob.core.windows.net/dump", 1),
            ("Station.json", 302, "https://dataodpt.blob.core.windows.net:444/dump", 1),
            ("Station.json", 302, "https://dataodpt.blob.core.windows.net/dump?acl%3AconsumerKey=planted-key", 1),
            ("TrainTimetable.json", 302, SIGNED, 2),
        ] {
            let url = endpoint_url(HostTier::Registered, "odpt.Operator:Paper", endpoint, Some(&key));
            let mut calls = 0;
            let result = fetch_response(endpoint, url, DUMP_HOST, Some(&key), |_| {
                calls += 1;
                std::future::ready(Ok(response(code, location)))
            })
            .await;
            assert_eq!(calls, expected);
            let error = result.err().unwrap();
            assert_eq!(error, UpstreamError::Rejected(code));
            tracing::warn!(?error, %error, "dump rejected");
        }
        let logs = logs.0.lock().unwrap();
        let report = String::from_utf8_lossy(&logs);
        assert!(report.contains("dump rejected"));
        for secret in ["planted-key", "planted-signature", "https://", DUMP_HOST, "sig="] {
            assert!(!report.contains(secret));
        }
    }

    #[test]
    fn date_skew_uses_midpoint_and_strict_five_second_threshold() {
        let date = Some("Thu, 01 Jan 1970 00:00:10 GMT");
        assert!(!clock_skew(date, 5_300, 5_700));
        assert!(clock_skew(date, 5_299, 5_699));
        assert!(clock_skew(date, 15_301, 15_701));
        assert!(clock_skew(None, 10_300, 10_700));
    }

    #[test]
    fn retryable_statuses_signal_backoff_without_response_text() {
        for code in [429, 500, 503, 599] {
            assert_eq!(check_status(StatusCode::from_u16(code).unwrap()), Err(UpstreamError::Unavailable(code)));
        }
        assert_eq!(check_status(StatusCode::FOUND), Err(UpstreamError::Rejected(302)));
        assert_eq!(check_status(StatusCode::FORBIDDEN), Err(UpstreamError::Rejected(403)));
    }

    #[test]
    fn zip_reads_only_calendar_members() {
        let mut zip = ZipWriter::new();
        zip.add("calendar.txt", b"weekly", Compression::Deflate);
        zip.add("calendar_dates.txt", b"changes", Compression::Store);
        zip.add("other.txt", b"other", Compression::Deflate);
        assert_eq!(calendar_zip(&zip.finish()).unwrap(), ("weekly".into(), "changes".into()));
        assert_eq!(calendar_zip(b"broken"), Err(GTFS));
    }
}
