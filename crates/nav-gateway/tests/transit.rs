//! Hand-written ODPT rows. Even the stations used to test operator quirks are invented.
use std::sync::Arc;

use knz_core::{Fence, Profile};
use knz_transit::offers::{PlatformWalk, StationSide};
use knz_transit::{offers, EngineClock, LiveStatus, Network, OfferQuery};
use nav_gateway::clock::ManualClock;
use nav_gateway::config::{Secret, ServerConfig, TransitConfig};
use nav_gateway::transit::{
    compile_live, compile_static, CompileError, Dataset, FeedEntitlement, HostTier, MockTransitSource, OdptSource, TransitSource, NETWORK_TARGET_BYTES,
};
use serde_json::{json, Value};

// Wednesday 2030-01-02 09:00 JST.
const NOW: i64 = 1_893_542_400_000;
const LINE: &str = "odpt.Railway:Toei.Paper";
const OP: &str = "odpt.Operator:Toei";
const DIR: &str = "odpt.RailDirection:Toei.Sunward";
const KEY: &str = "planted-odpt-key-abcd1234";
const CALENDAR: &str = "\u{feff}service_id,monday,tuesday,wednesday,thursday,friday,saturday,sunday,start_date,end_date\r\n\
    \"work\",1,1,1,1,1,0,0,20290101,20301231\r\nrest,0,0,0,0,0,1,1,20290101,20301231\r\n";
const DATES: &str = "service_id,date,exception_type\n";

fn server(extra: &[(&str, &str)]) -> Result<ServerConfig, nav_gateway::config::ConfigError> {
    ServerConfig::from_lookup(|name| {
        extra.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string()).or_else(|| (name == "NAV_GATEWAY_DEMO").then(|| "1".into()))
    })
}

fn config(tier: HostTier) -> TransitConfig {
    TransitConfig {
        entitlements: Dataset::ALL
            .into_iter()
            .map(|dataset| FeedEntitlement {
                id: format!("paper-{dataset:?}"),
                tier,
                operator: OP.into(),
                dataset,
                licence: "test-only".into(),
                attribution_id: "paper".into(),
                may_redistribute_normalized: true,
                checked_on: "2029-01-01".into(),
            })
            .collect(),
        api_key: (tier != HostTier::Public).then(|| Secret::new(KEY)),
        gtfs_path: "paper-calendar.zip".into(),
        calendar_ids: [("work".into(), "odpt.Calendar:Weekday".into()), ("rest".into(), "odpt.Calendar:SaturdayHoliday".into())].into(),
        rollover_s: 3 * 3600,
    }
}

fn source() -> OdptSource {
    OdptSource::new(&server(&[]).unwrap(), config(HostTier::Public), Arc::new(ManualClock::new(NOW))).unwrap()
}

fn station(line: &str, suffix: &str) -> String {
    format!("{}.{suffix}", line.replace("Railway", "Station"))
}

fn timetable(line: &str, number: &str) -> Value {
    json!({"odpt:operator":OP,"odpt:railway":line,"odpt:railDirection":DIR,"odpt:trainNumber":number,
        "odpt:calendar":"odpt.Calendar:Weekday","odpt:trainType":"odpt.TrainType:Toei.Local",
        "odpt:destinationStation":[station(line,"B")],"odpt:trainTimetableObject":[
        {"odpt:departureStation":station(line,"A"),"odpt:departureTime":"09:03"},
        {"odpt:arrivalStation":station(line,"B"),"odpt:arrivalTime":"09:10"}]})
}

fn train(line: &str, number: &str) -> Value {
    json!({"odpt:operator":OP,"odpt:railway":line,"odpt:railDirection":DIR,"odpt:trainNumber":number,
        "odpt:fromStation":station(line,"A"),"odpt:delay":60,"dc:date":"2030-01-02T09:00:00+09:00","dct:valid":"2030-01-02T09:05:00+09:00"})
}

fn bundle(source: &OdptSource, lines: &[&str], trips: Vec<Value>, dates: &str) -> nav_gateway::transit::StaticBundle {
    let mut railways = vec![json!({"odpt:operator":"odpt.Operator:Other"})];
    let mut stations = Vec::new();
    for line in lines {
        railways.push(json!({"odpt:operator":OP,"owl:sameAs":line,"odpt:stationOrder":[
            {"odpt:index":2,"odpt:station":station(line,"B")},{"odpt:index":1,"odpt:station":station(line,"A")}]}));
        for (suffix, lon) in [("B", 150.01234567), ("A", 150.0)] {
            stations.push(json!({"odpt:operator":OP,"odpt:railway":line,"owl:sameAs":station(line,suffix),
                "odpt:stationTitle":{"ja":format!("架空{suffix}"),"en":suffix,"ko":"test"},"geo:long":lon,"geo:lat":30.0}));
        }
    }
    source
        .decode_static(&serde_json::to_vec(&railways).unwrap(), &serde_json::to_vec(&stations).unwrap(), &serde_json::to_vec(&trips).unwrap(), CALENDAR, dates)
        .unwrap()
}

fn network() -> Network {
    compile_static(&bundle(&source(), &[LINE], vec![timetable(LINE, "P1")], DATES), NOW).unwrap().remove(1).network
}

fn live(trains: Vec<Value>, n: &Network) -> Result<nav_gateway::transit::CompiledLive, CompileError> {
    let raw = source().decode_live(json!(trains).to_string().as_bytes(), b"[]", false).unwrap();
    compile_live(&raw, n, 42, NOW)
}

#[tokio::test]
async fn delay_is_applied_once() {
    let source = source();
    let mock = MockTransitSource {
        static_bundle: bundle(&source, &[LINE], vec![timetable(LINE, "P1")], DATES),
        live_bundle: source.decode_live(json!([train(LINE, "P1")]).to_string().as_bytes(), b"[]", false).unwrap(),
    };
    let networks = compile_static(&mock.fetch_static().await.unwrap(), NOW).unwrap();
    let n = &networks[1].network;
    let doc = compile_live(&mock.fetch_live().await.unwrap(), n, 42, NOW).unwrap().doc;
    let side = |i: usize| StationSide {
        station: &n.doc().stations[i].id,
        face: None,
        costs: None,
        fence: Fence { package_generation: 1, overlay_revision: 0 },
        outage: false,
        platform_walk: PlatformWalk::Ms(0),
    };
    let result = offers(&OfferQuery {
        clock: EngineClock::exact(NOW),
        profile: Profile::Fastest,
        assistance_lead_ms: 0,
        railway: n.railway(),
        direction: &n.services()[0].direction,
        a: side(0),
        b: side(1),
        networks: &[Arc::new(n.clone())],
        live: Some(&doc),
        locked_out: &[],
        active_walk: None,
        facility: &[],
        refused: &[],
    })
    .unwrap();
    let offer = &result.offers[0];
    assert_eq!(offer.live, LiveStatus::LiveMatched);
    assert_eq!(offer.scheduled_departure_a, NOW + 180_000);
    assert_eq!(offer.estimated_departure_a, NOW + 240_000);
    assert_eq!(offer.estimated_arrival_b, NOW + 660_000);
    assert_eq!(offer.catch.cutoff, NOW + 150_000);
}

#[test]
fn holiday_exceptions() {
    let mut holiday = timetable(LINE, "Holiday");
    holiday["odpt:calendar"] = json!("odpt.Calendar:SaturdayHoliday");
    let b = bundle(&source(), &[LINE], vec![timetable(LINE, "Normal"), holiday], &format!("{DATES}work,20300102,2\nrest,20300102,1\n"));
    let docs = compile_static(&b, NOW).unwrap();
    assert_eq!(docs.iter().map(|c| c.network.services()[0].train_number.as_str()).collect::<Vec<_>>(), ["Normal", "Holiday", "Normal"]);
    assert_eq!(docs[1].network.doc().stations[1].lon_e7, 1_500_123_457);
    assert_eq!(docs[1].network.doc().source.attribution_id, "paper");
}

#[test]
fn local_and_express_have_bilingual_display_names() {
    let cases = [
        ("Local", "各停", "Local"),
        ("Express", "急行", "Express"),
        ("AirportLimitedExpress", "エアポート快特", "Airport Limited Express"),
        ("AirportRapidLimitedExpress", "エアポート快特", "Airport Rapid Limited Express"),
        ("RapidLimitedExpress", "快特", "Rapid Limited Express"),
        ("UnlistedService", "不明", "Unknown"),
    ];
    let trips = cases
        .iter()
        .map(|(kind, _, _)| {
            let mut t = timetable(LINE, kind);
            t["odpt:trainType"] = json!(format!("odpt.TrainType:Toei.{kind}"));
            t
        })
        .collect();
    let docs = compile_static(&bundle(&source(), &[LINE], trips, DATES), NOW).unwrap();
    for (service, (kind, ja, en)) in docs[1].network.services().iter().zip(cases) {
        let name = &service.train_type;
        assert_eq!((name.ja.as_str(), name.en.as_deref()), (ja, Some(en)));
        // knz-ffi/src/transit/frame.rs::express recognises these three labels.
        assert_eq!(matches!(name.ja.as_str(), "各停" | "各駅停車" | "普通"), kind == "Local");
    }
}

#[test]
fn through_destination_is_not_the_last_local_stop() {
    let other = "odpt.Railway:Toei.Ink";
    let other_stop = station(other, "A");
    let cases = [
        (other_stop.as_str(), "架空A", "A"),
        ("odpt.Station:Keikyu.Airport.HanedaAirportTerminal1and2", "羽田空港第1・第2ターミナル", "Haneda Airport Terminal 1 & 2"),
        ("odpt.Station:Keio.Sagamihara.Hashimoto", "橋本", "Hashimoto"),
        ("odpt.Station:Keisei.Main.NaritaAirport", "成田空港", "Narita Airport Terminal 1"),
        ("odpt.Station:Hokuso.Hokuso.ImbaNihonIdai", "印旛日本医大", "Imba-Nihon-Idai"),
        ("odpt.Station:Paper.Unknown.Hashimoto", "不明", "Unknown"),
    ];
    let trips = cases
        .iter()
        .enumerate()
        .map(|(i, (id, _, _))| {
            let mut t = timetable(LINE, &format!("X{i}"));
            t["odpt:destinationStation"] = json!([id]);
            t
        })
        .collect();
    let docs = compile_static(&bundle(&source(), &[LINE, other], trips, DATES), NOW).unwrap();
    let services = docs.iter().find(|doc| doc.network.railway().as_str() == LINE).unwrap().network.services();
    assert_eq!(services.len(), cases.len());
    for (service, (_, ja, en)) in services.iter().zip(cases) {
        assert_eq!((service.destination.ja.as_str(), service.destination.en.as_deref()), (ja, Some(en)));
        assert_eq!(service.stops.last().unwrap().station, 1);
    }
}

#[test]
fn after_midnight() {
    let mut t = timetable(LINE, "Night");
    t["odpt:trainTimetableObject"][0]["odpt:departureTime"] = json!("23:58");
    t["odpt:trainTimetableObject"][1]["odpt:arrivalTime"] = json!("00:03");
    let b = bundle(&source(), &[LINE], vec![t], DATES);
    let midnight = NOW + 15 * 3_600_000;
    let docs = compile_static(&b, midnight).unwrap();
    let n = &docs[1].network;
    let s = &n.services()[0];
    assert_eq!(n.key(s).service_date.to_string(), "2030-01-02");
    assert_eq!(s.stops[1].arrival_s, Some(86_580));
    assert_eq!(n.doc().valid_until_unix_ms, midnight + 3 * 3_600_000);
    assert_eq!(compile_static(&b, midnight + 3 * 3_600_000).unwrap()[1].network.service_date().to_string(), "2030-01-03");
}

#[test]
fn duplicate_train_number_on_two_lines() {
    let other = "odpt.Railway:Toei.Ink";
    let b = bundle(&source(), &[LINE, other], vec![timetable(LINE, "P1"), timetable(other, "P1")], DATES);
    let docs = compile_static(&b, NOW).unwrap();
    assert_eq!(docs.len(), 6);
    let keys: std::collections::BTreeSet<_> = docs.iter().map(|d| d.network.key(&d.network.services()[0])).collect();
    assert_eq!(keys.len(), 6);
    for d in docs {
        let out = live(vec![train(LINE, "P1"), train(other, "P1")], &d.network).unwrap();
        assert_eq!((out.doc.trains.len(), out.dropped), (1, 0));
    }
}

#[test]
fn oedo_number_without_last_digit() {
    let line = "odpt.Railway:Toei.Oedo";
    for suffix in [1, 2] {
        let mut t = timetable(line, &format!("P42{suffix}"));
        t["odpt:trainTimetableObject"][1]["odpt:departureTime"] = json!("09:11");
        t["odpt:trainTimetableObject"].as_array_mut().unwrap().push(json!({"odpt:arrivalStation":station(line,"A"),"odpt:arrivalTime":"09:20"}));
        let docs = compile_static(&bundle(&source(), &[line], vec![t], DATES), NOW).unwrap();
        let n = &docs[1].network;
        let doc = live(vec![train(line, "P42")], n).unwrap().doc;
        assert_eq!(doc.trains[0].train_number, n.services()[0].train_number);
        assert_eq!(n.services()[0].stops.iter().map(|s| s.station).collect::<Vec<_>>(), [0, 1, 0]);
    }
    // With both suffixes possible, leave the sighting unmatched rather than guessing.
    let docs = compile_static(&bundle(&source(), &[line], vec![timetable(line, "P421"), timetable(line, "P422")], DATES), NOW).unwrap();
    let doc = live(vec![train(line, "P42")], &docs[1].network).unwrap().doc;
    assert_eq!(doc.trains[0].train_number.as_str(), "P42");
    assert_eq!(live(vec![train(LINE, "P")], &network()).unwrap().doc.trains[0].train_number.as_str(), "P");
}

#[test]
fn null_to_station_is_near_not_at() {
    let mut t = train(LINE, "P1");
    let n = network();
    for _ in 0..2 {
        assert_eq!(live(vec![t.clone()], &n).unwrap().doc.trains[0].to, None);
        t["odpt:toStation"] = Value::Null;
    }
}

#[test]
fn missing_delay_is_unknown_not_zero() {
    let mut t = train(LINE, "P1");
    t.as_object_mut().unwrap().remove("odpt:delay");
    assert_eq!(live(vec![t], &network()).unwrap().doc.trains[0].delay_s, None);
}

#[test]
fn half_bad_document_is_refused() {
    let n = network();
    let mut good = train(LINE, "P1");
    good["dc:date"] = json!("2030-01-02T09:00:30+09:00");
    let mut bad = vec![];
    for (field, value) in
        [("odpt:fromStation", "unknown"), ("odpt:toStation", "unknown"), ("odpt:toStation", &station(LINE, "A")), ("dc:date", "2030-01-02T09:00:30.001+09:00")]
    {
        let mut t = good.clone();
        t[field] = json!(value);
        bad.push(t);
    }
    let mut rows = bad;
    rows.extend(vec![good; 4]);
    let previous = live(rows.clone(), &n).unwrap();
    assert_eq!((previous.dropped, previous.doc.trains.len()), (4, 4));
    rows.pop();
    assert_eq!(live(rows, &n).unwrap_err(), CompileError::TooManyDropped { dropped: 4, total: 7 });
    assert_eq!(previous.doc.trains[0].observed_at_unix_ms, NOW + 30_000);
}

#[test]
fn challenge_tier_refuses_production_store() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("challenge-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let key = "55".repeat(32);
    let id = nav_gateway::signing::CatalogSigner::from_seed_hex(&key).unwrap().public_key().key_id;
    let db_path = dir.with_extension("sqlite");
    let db = format!("sqlite:{}", db_path.display());
    let challenge = [
        ("NAV_GATEWAY_TRANSIT_TIER", "challenge"),
        ("NAV_GATEWAY_CHALLENGE_DB", db.as_str()),
        ("NAV_GATEWAY_TRANSIT_AUDIENCE", "challenge"),
        ("NAV_GATEWAY_CHALLENGE_SIGNING_KEY", key.as_str()),
        ("NAV_GATEWAY_CHALLENGE_DATA_DIR", dir.to_str().unwrap()),
        ("NAV_GATEWAY_PRODUCTION_KEY_ID", "0123456789abcdef"),
    ];
    // Provision the SQLite marker independently from the store marker.
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute_batch("PRAGMA application_id = 0x4b4e5a43").unwrap();
    assert!(server(&challenge).is_err());
    std::fs::write(dir.join(".nav-gateway-challenge-key-id"), &id).unwrap();
    assert!(server(&challenge).is_ok());
    for tier in ["public", "registered"] {
        assert!(server(&[("NAV_GATEWAY_TRANSIT_TIER", tier), ("NAV_GATEWAY_DB", db.as_str())]).is_err());
    }
    assert!(server(&[("NAV_GATEWAY_DB", db.as_str())]).is_err());
    conn.execute_batch("PRAGMA application_id = 0").unwrap();
    assert!(server(&[("NAV_GATEWAY_DB", db.as_str())]).is_ok());
    assert!(server(&challenge).is_err(), "an unmarked production DB must not pass under the Challenge variable");
    conn.execute_batch("PRAGMA application_id = 0x4b4e5a43").unwrap();
    drop(conn);
    for item in [
        ("NAV_GATEWAY_DATA_DIR", "production"),
        ("NAV_GATEWAY_DB", "sqlite:production.db"),
        ("NAV_GATEWAY_SIGNING_KEY", "shared"),
        ("NAV_GATEWAY_TRANSIT_AUDIENCE", "public"),
        ("NAV_GATEWAY_PRODUCTION_KEY_ID", id.as_str()),
    ] {
        let v = [vec![item], challenge.to_vec()].concat();
        assert!(server(&v).is_err());
    }
    assert!(server(&[("NAV_GATEWAY_DATA_DIR", dir.to_str().unwrap())]).is_err());
    let clock = Arc::new(ManualClock::new(NOW));
    assert!(OdptSource::new(&server(&[]).unwrap(), config(HostTier::Challenge), clock.clone()).is_err());
    assert!(OdptSource::new(&server(&challenge).unwrap(), config(HostTier::Challenge), clock).is_ok());
    std::fs::remove_file(db_path).unwrap();
    std::fs::remove_file(dir.join(".nav-gateway-challenge-key-id")).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn every_dataset_needs_a_reviewed_entitlement() {
    let refused = |c| assert!(OdptSource::new(&server(&[]).unwrap(), c, Arc::new(ManualClock::new(NOW))).is_err());
    for i in 0..Dataset::ALL.len() {
        let mut c = config(HostTier::Public);
        c.entitlements[i].may_redistribute_normalized = false;
        refused(c.clone());
        c.entitlements.remove(i);
        refused(c);
    }
    let mut c = config(HostTier::Public);
    c.entitlements[1].tier = HostTier::Registered;
    refused(c);
    let mut c = config(HostTier::Registered);
    c.api_key = None;
    refused(c);
}

#[test]
fn secret_leak() {
    let logs = Arc::new(std::sync::Mutex::new(Vec::new()));
    struct Capture(Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Capture {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let sink = logs.clone();
    let subscriber = nav_gateway::logging::subscriber(Some("trace"), move || Capture(sink.clone()), false);
    let _guard = tracing::subscriber::set_default(subscriber);
    let c = config(HostTier::Registered);
    tracing::trace!(?c, "config");
    let source = OdptSource::new(&server(&[]).unwrap(), c, Arc::new(ManualClock::new(NOW))).unwrap();
    let echo = format!("https://example.invalid/?signature={KEY}");
    let error = source.decode_live(echo.as_bytes(), b"[]", false).err().unwrap();
    tracing::warn!(?error,%error,"fetch failed");
    let mut t = train(LINE, "P1");
    t["odpt:trainNumber"] = json!(KEY);
    assert!(source.decode_live(json!([t]).to_string().as_bytes(), b"[]", false).is_err());
    let docs = compile_static(&bundle(&source, &[LINE], vec![timetable(LINE, "P1")], DATES), NOW).unwrap();
    let raw = source.decode_live(json!([train(LINE, "P1")]).to_string().as_bytes(), b"[]", false).unwrap();
    let n = &docs[1].network;
    let out = compile_live(&raw, n, 1, NOW).unwrap();
    let text = format!("{} {} {}", json!(n.doc()), json!(out.doc), String::from_utf8_lossy(&logs.lock().unwrap()));
    assert!(text.contains("fetch failed"));
    for needle in [KEY, "example.invalid", "signature=", "api.odpt.org"] {
        assert!(!text.contains(needle));
    }
}

#[test]
fn degraded_and_notices_are_scoped_to_the_railway() {
    let notices = json!([
        {"odpt:operator":OP,"odpt:railway":LINE,"odpt:trainInformationStatus":{"ja":"運転見合わせ"},"odpt:trainInformationText":{"ja":"試験"}},
        {"odpt:operator":OP,"odpt:railway":"odpt.Railway:Toei.Ink","odpt:trainInformationText":{"ja":"他"}}
    ]);
    let b = source().decode_live(b"[]", notices.to_string().as_bytes(), true).unwrap();
    let doc = compile_live(&b, &network(), 11, NOW).unwrap().doc;
    assert_eq!(doc.upstream, knz_transit::live::UpstreamStatus::Degraded);
    assert_eq!(doc.notices.len(), 1);
    assert!(doc.suspended());
}

#[test]
fn backwards_daytime_is_not_midnight() {
    let mut trip = timetable(LINE, "X");
    trip["odpt:trainTimetableObject"][1]["odpt:arrivalTime"] = json!("09:01");
    let b = bundle(&source(), &[LINE], vec![trip], DATES);
    assert_eq!(compile_static(&b, NOW).unwrap_err(), CompileError::Timetable);
}

#[test]
fn compressed_size_by_line_and_date() {
    // 1,000 departures a minute apart, with twenty distinct stops on each run.
    let stations: Vec<_> = (0..20)
        .map(|i| {
            json!({"odpt:operator":OP,"odpt:railway":LINE,"owl:sameAs":station(LINE,&format!("P{i:02}")),
        "dc:title":format!("架空{i}"),"geo:long":150.0 + f64::from(i)*0.01,"geo:lat":30.0})
        })
        .collect();
    let time = |minutes: i32| format!("{:02}:{:02}", 5 + minutes / 60, minutes % 60);
    let trips: Vec<_> = (0..1000)
        .map(|i| {
            let mut trip = timetable(LINE, &format!("X{i}"));
            let mut stops = Vec::new();
            for (j, station) in stations.iter().enumerate() {
                let t = i + 3 * j as i32;
                stops.push(json!({"odpt:arrivalStation":station["owl:sameAs"],"odpt:arrivalTime":time(t),
                "odpt:departureStation":station["owl:sameAs"],"odpt:departureTime":time(t+1)}));
            }
            trip["odpt:destinationStation"] = json!([stations[19]["owl:sameAs"]]);
            trip["odpt:trainTimetableObject"] = Value::Array(stops);
            trip
        })
        .collect();
    let b = source()
        .decode_static(
            &serde_json::to_vec(&json!([{"odpt:operator":OP,"owl:sameAs":LINE}])).unwrap(),
            &serde_json::to_vec(&stations).unwrap(),
            &serde_json::to_vec(&trips).unwrap(),
            CALENDAR,
            DATES,
        )
        .unwrap();
    for d in compile_static(&b, NOW).unwrap() {
        eprintln!("{} {}: {} compressed bytes / {}", d.network.railway(), d.network.service_date(), d.compressed_bytes, NETWORK_TARGET_BYTES);
        assert!((1..=NETWORK_TARGET_BYTES).contains(&d.compressed_bytes));
    }
}
