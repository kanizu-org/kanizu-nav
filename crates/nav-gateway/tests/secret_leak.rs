//! ADR-04: the upstream caller id (`apiUserId`) and base URL exist only in
//! runtime configuration. This suite configures both as distinctive
//! sentinels, drives every route and every failure mode, and then searches
//! everything the gateway produced — responses, CDN artifacts, the audit
//! log, the database file and its own log output — for them.

mod common;

use std::io::Write;
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use common::rail::{self, Rail};
use common::{Harness, Options, AOBA_NORTH, SAKURAMACHI_CENTRAL, SENTINEL_API_USER_ID, SENTINEL_BASE_PATH, TOKEN};
use nav_gateway::config::{Secret, ServerConfig, V0200Config};
use nav_gateway::model::AuditFilter;
use nav_gateway::repo::SqliteRepository;
use nav_gateway::signing::CatalogSigner;
use nav_gateway::transit::{HostTier, TransitRunner};
use nav_gateway::upstream::mock::Fault;
use nav_gateway::upstream::{UpstreamError, UpstreamProvider};
use serde_json::json;
use tracing_subscriber::util::SubscriberInitExt;

/// A second caller id, one the mock upstream rejects (and echoes back).
const REJECTED_API_USER_ID: &str = "SENTINEL-REJECTED-c41f07ab93";

const ODPT_KEY: &str = "SENTINEL-ODPT-KEY-9be2d4f016";

static LOGS: Mutex<Vec<u8>> = Mutex::new(Vec::new());

struct Capture;

impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        LOGS.lock().expect("log buffer").extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Installs the server's own log subscriber, writing into [`LOGS`], at the
/// most verbose setting an operator could ask for — including directives
/// aimed straight at the HTTP client's connection logging.
fn capture_logs() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let directives = "trace,hyper_util=trace,hyper_util::client::legacy::pool=trace,hyper_util::client::legacy::connect=trace,reqwest=trace,hyper=trace";
        nav_gateway::logging::subscriber(Some(directives), || Capture, false).init();
    });
}

/// Panics, naming the place, if any needle occurs in `haystack` in any letter case.
fn assert_clean(place: &str, haystack: &[u8], needles: &[String]) {
    let haystack = String::from_utf8_lossy(haystack).to_lowercase();
    for needle in needles {
        assert!(!haystack.contains(&needle.to_lowercase()), "`{needle}` leaked into {place}");
    }
}

/// Every route a caller can reach, exercised once.
async fn drive(h: &Harness, station_ids: &[&str]) {
    for path in ["/healthz", "/cdn/catalog.json", "/cdn/world/index.json", "/no-such-route", "/api/admin/stations"] {
        h.get(path).await;
    }
    for path in ["/session", "/catalog", "/audit", "/audit?action=publish", "/stations", "/demo/upstream", "/no-such-route"] {
        h.admin("GET", path, None).await;
    }
    for id in station_ids {
        for path in [format!("/cdn/stations/{id}/directory.json"), format!("/cdn/stations/{id}/overlay.json")] {
            h.get(&path).await;
        }
        for path in
            [format!("/stations/{id}"), format!("/stations/{id}/alignment"), format!("/stations/{id}/overrides"), format!("/stations/{id}/calibrations")]
        {
            h.admin("GET", &path, None).await;
        }
        h.admin("POST", &format!("/stations/{id}/calibrations"), Some(json!({ "schema": "transit-calibration.v1" }))).await;
        h.admin("POST", &format!("/stations/{id}/calibrations/00/1/publish"), None).await;
        h.admin("POST", &format!("/stations/{id}/publish"), None).await;
    }
}

#[tokio::test]
async fn the_caller_id_and_base_url_never_leave_runtime_configuration() {
    capture_logs();
    let db = std::env::temp_dir().join(format!("nav-gateway-secret-leak-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&db);
    let h = Harness::start_with(Options { repo: Arc::new(SqliteRepository::open(&db).expect("sqlite")), ..Options::default() }).await;
    let upstream_origin = h.mock_address.to_string();
    let needles = [SENTINEL_API_USER_ID.to_owned(), SENTINEL_BASE_PATH.to_owned(), REJECTED_API_USER_ID.to_owned(), upstream_origin.clone()];
    let stations = [SAKURAMACHI_CENTRAL, AOBA_NORTH];

    // The sentinels are really in use: the mock refuses any other caller id,
    // and the stations rolled out with data fetched through it.
    assert!(h.mock.requests() > 50, "the provider called the upstream with the sentinel credentials");
    assert!(!h.get("/cdn/stations/sakuramachi-central/directory.json").await.json()["stores"].as_array().unwrap().is_empty());

    // ---- healthy
    drive(&h, &stations).await;
    let points = &h.station(SAKURAMACHI_CENTRAL).control_points;
    h.admin("POST", "/stations/sakuramachi-central/alignment/test", Some(json!({ "control_points": points }))).await;
    h.admin("PUT", "/stations/sakuramachi-central/alignment", Some(json!({ "control_points": points }))).await;
    h.admin("PUT", "/stations/sakuramachi-central/alignment", Some(json!({ "control_points": points.iter().map(|p| json!({ "id": p.id, "source_x": p.source_x + 40.0 * f64::from(p.id.ends_with('3')), "source_y": p.source_y, "target_lon": p.target_lon, "target_lat": p.target_lat })).collect::<Vec<_>>() }))).await;
    h.admin("PUT", "/stations/sakuramachi-central/maps", Some(json!({ "floor_map": { "F1": "level-1f" } }))).await;
    let created = h
        .admin(
            "POST",
            "/stations/sakuramachi-central/overrides",
            Some(json!({ "kind": "outage", "asset_id": "ev-a", "status": "out_of_service", "reason": "Door fault" })),
        )
        .await;
    h.admin("DELETE", &format!("/stations/sakuramachi-central/overrides/{}", created.json()["id"].as_str().unwrap()), None).await;
    // Malformed and unauthenticated requests.
    h.request(
        "POST",
        "/api/admin/stations/sakuramachi-central/overrides",
        &[("authorization", &format!("Bearer {TOKEN}"))],
        Some(("application/json", b"{not json".to_vec())),
    )
    .await;
    h.request("POST", "/api/admin/stations/sakuramachi-central/publish", &[("authorization", "Bearer wrong-token-000000")], None).await;
    h.admin("GET", "/audit?limit=abc", None).await;
    h.admin("GET", "/stations/no-such-station", None).await;

    // ---- every way the upstream can fail
    // 503 with an error page that quotes the caller id back.
    h.mock.set_fault(Fault::Unavailable);
    h.gateway.refresh_all().await;
    drive(&h, &stations).await;
    h.admin("PUT", "/demo/upstream", Some(json!({ "fault": "unavailable" }))).await;
    // Accepts the request, never answers.
    h.mock.set_fault(Fault::Hang);
    h.gateway.refresh_all().await;
    drive(&h, &stations).await;
    h.mock.set_fault(Fault::None);
    // A caller id the upstream rejects; its 403 body names the id.
    let rejected = common::provider(h.mock_address, SAKURAMACHI_CENTRAL, REJECTED_API_USER_ID, Duration::from_millis(400));
    assert_eq!(rejected.fetch().await.unwrap_err(), UpstreamError::Rejected(403));
    h.gateway.set_upstream(SAKURAMACHI_CENTRAL, Arc::new(rejected));
    h.gateway.refresh_all().await;
    drive(&h, &stations).await;
    assert_eq!(h.gateway.upstream_health(SAKURAMACHI_CENTRAL).last_error, Some("rejected"));
    // Nothing listening at all, and a base URL that is not a URL.
    let closed = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap();
    h.gateway.set_upstream(SAKURAMACHI_CENTRAL, Arc::new(common::provider(closed, SAKURAMACHI_CENTRAL, SENTINEL_API_USER_ID, Duration::from_millis(400))));
    h.gateway.set_upstream(
        AOBA_NORTH,
        Arc::new(nav_gateway::upstream::v0200::V0200Provider::new(V0200Config::new(
            Secret::new(format!("not a url {SENTINEL_BASE_PATH}")),
            Secret::new(SENTINEL_API_USER_ID),
        ))),
    );
    h.gateway.refresh_all().await;
    drive(&h, &stations).await;

    // ---- a first publish refused for want of upstream data (the 503 path)
    let cold = Harness::start_with(Options { roll_out: false, ..Options::default() }).await;
    let station = cold.station(AOBA_NORTH);
    cold.request(
        "PUT",
        "/api/admin/stations/aoba-north/package",
        &[("authorization", &format!("Bearer {TOKEN}"))],
        Some(("application/octet-stream", station.package.clone())),
    )
    .await;
    cold.admin("PUT", "/stations/aoba-north/alignment", Some(json!({ "control_points": station.control_points }))).await;
    cold.mock.set_fault(Fault::Unavailable);
    let refused = cold.admin("POST", "/stations/aoba-north/publish", None).await;
    assert_eq!(refused.error_code(), "no_upstream_data");
    drive(&cold, &[AOBA_NORTH]).await;
    let cold_needles = [SENTINEL_API_USER_ID.to_owned(), SENTINEL_BASE_PATH.to_owned(), cold.mock_address.to_string()];

    // ---- search everything
    let mut responses = 0;
    for (harness, needles) in [(&h, &needles[..]), (&cold, &cold_needles[..])] {
        for (request, raw) in harness.transcript.lock().unwrap().iter() {
            assert_clean(&format!("the response to `{request}`"), raw, needles);
            assert!(!raw.starts_with(b"500"), "`{request}` failed inside the gateway: {}", String::from_utf8_lossy(raw));
            responses += 1;
        }
    }
    assert!(responses > 120, "only {responses} responses were examined");

    // What is persisted: the audit trail, the last-known-good snapshots, the database file.
    let audit = h.repo.audit(&AuditFilter::default()).await.unwrap();
    let actions: Vec<&str> = audit.iter().map(|entry| entry.action.as_str()).collect();
    for action in
        ["package.ingested", "alignment.saved", "alignment.rejected", "override.created", "override.cleared", "publish.succeeded", "station.maps_updated"]
    {
        assert!(actions.contains(&action), "the run never audited `{action}`: {actions:?}");
    }
    assert!(actions.iter().filter(|action| **action == "publish.succeeded").count() >= 10, "{actions:?}");
    assert_clean("the audit log", &serde_json::to_vec(&audit).unwrap(), &needles);
    for id in stations {
        let snapshot = h.repo.upstream_snapshot(id).await.unwrap().expect("a last-known-good snapshot");
        assert_clean("a persisted upstream snapshot", &serde_json::to_vec(&snapshot).unwrap(), &needles);
        assert_clean("a station row", &serde_json::to_vec(&h.repo.station(id).await.unwrap()).unwrap(), &needles);
        assert_clean("upstream health", format!("{:?}", h.gateway.upstream_health(id)).as_bytes(), &needles);
    }
    let mut database_bytes = 0;
    for suffix in ["", "-wal", "-journal"] {
        if let Ok(bytes) = std::fs::read(format!("{}{suffix}", db.display())) {
            assert_clean("the SQLite database file", &bytes, &needles);
            database_bytes += bytes.len();
        }
    }
    assert!(database_bytes > 16_384, "the database on disk really holds the state ({database_bytes} bytes)");

    // What is logged, at TRACE and up, failures included. Two probes show
    // the subscriber is as verbose as claimed, and where it is not.
    tracing::trace!("verbosity probe");
    tracing::trace!(target: "hyper_util::client::legacy::pool", "connection probe");
    tracing::warn!(target: "hyper_util::client::legacy::pool", "warning probe");
    let logs = LOGS.lock().unwrap().clone();
    let text = String::from_utf8_lossy(&logs);
    assert!(text.contains("upstream request failed") && text.contains("published"), "the capture saw the gateway's log lines");
    assert!(text.contains("verbosity probe") && text.contains("warning probe"), "the capture runs at TRACE, and still hears the HTTP client's warnings");
    assert!(!text.contains("connection probe"), "the HTTP client's connection logging is capped whatever RUST_LOG asks for");
    assert_clean("the process log", &logs, &needles);
    assert_clean("the process log", &logs, &cold_needles);

    for suffix in ["", "-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
    }
}

/// A Challenge deployment's own store, database and key, in `dir`.
fn challenge_server(dir: &std::path::Path) -> ServerConfig {
    let seed = "55".repeat(32);
    std::fs::write(dir.join(".nav-gateway-challenge-key-id"), CatalogSigner::from_seed_hex(&seed).unwrap().public_key().key_id).unwrap();
    ServerConfig::from_lookup(|name| {
        Some(match name {
            "NAV_GATEWAY_DEMO" => "1".to_owned(),
            "NAV_GATEWAY_TRANSIT_TIER" | "NAV_GATEWAY_TRANSIT_AUDIENCE" => "challenge".to_owned(),
            "NAV_GATEWAY_CHALLENGE_DB" => "memory".to_owned(),
            "NAV_GATEWAY_CHALLENGE_DATA_DIR" => dir.display().to_string(),
            "NAV_GATEWAY_CHALLENGE_SIGNING_KEY" => seed.clone(),
            "NAV_GATEWAY_PRODUCTION_KEY_ID" => "0123456789abcdef".to_owned(),
            "NAV_GATEWAY_ODPT_KEY" => ODPT_KEY.to_owned(),
            _ => return None,
        })
    })
    .unwrap()
}

/// The ODPT consumer key of a keyed feed, when all goes well and when the
/// operator echoes it back, is in nothing the rail jobs publish, log or store.
#[tokio::test]
async fn the_odpt_key_never_leaves_runtime_configuration() {
    capture_logs();
    let dir = std::env::temp_dir().join(format!("nav-gateway-odpt-key-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let needles = [ODPT_KEY.to_owned(), "consumerKey".to_owned(), "api.odpt.org".to_owned(), "api-challenge.odpt.org".to_owned()];
    for (tier, server) in [(HostTier::Registered, rail::demo_server()), (HostTier::Challenge, challenge_server(&dir))] {
        let db = common::TempDb::new(&format!("odpt-key-{tier:?}"));
        let h = Harness::start_with(Options { repo: Arc::new(SqliteRepository::open(&db.0).expect("sqlite")), ..Options::default() }).await;
        let feed = rail::config(tier, Some(ODPT_KEY));
        tracing::trace!(?feed, ?server, "configuration");
        let entitlement = feed.entitlements[0].clone();
        let source = Rail::new(&server, feed, h.clock.clone());
        let runner = TransitRunner::new(h.gateway.clone(), source.clone(), &entitlement);
        runner.restore().await.unwrap();
        runner.refresh_static().await.unwrap();
        runner.poll_live().await;
        // The operator quotes the key in a row, and then only fails.
        let echo = source.train(rail::PAPER, ODPT_KEY);
        assert_eq!(source.set_trains(vec![echo]), Err(UpstreamError::Decode("ODPT")));
        runner.poll_live().await;
        for error in [UpstreamError::Unavailable(429), UpstreamError::Rejected(403), UpstreamError::Timeout] {
            source.fail_live(error.clone());
            source.fail_static(error);
            runner.poll_live().await;
            let error = runner.refresh_static().await.unwrap_err();
            tracing::error!(%error, ?error, "timetables failed");
        }

        let files = h.store.rail_feed_keys().await.unwrap();
        assert_eq!(files.len(), 9, "two railways, three days, and the index");
        for key in &files {
            assert_eq!(h.get(&format!("/cdn/{}", key.path())).await.status, 200, "{}", key.path());
        }
        assert_eq!(h.get(rail::PAPER_LIVE).await.json()["trains"].as_array().unwrap().len(), 1, "the last good sighting");
        h.get("/cdn/transit/live/no-such-line.json").await;
        let ledger = h.store.get(&nav_gateway::store::ArtifactKey::TransitRecord("toei-paper".into())).await.unwrap().expect("a ledger");
        assert_clean("a railway's ledger", &ledger.bytes, &needles);
        drive(&h, &[SAKURAMACHI_CENTRAL]).await;
        for (request, raw) in h.transcript.lock().unwrap().iter() {
            assert_clean(&format!("the response to `{request}`"), raw, &needles);
        }
        assert_clean("the audit log", &serde_json::to_vec(&h.repo.audit(&AuditFilter::default()).await.unwrap()).unwrap(), &needles);
        for suffix in ["", "-wal"] {
            assert_clean("the SQLite database file", &std::fs::read(format!("{}{suffix}", db.0.display())).unwrap_or_default(), &needles);
        }
    }
    let logs = LOGS.lock().unwrap().clone();
    let text = String::from_utf8_lossy(&logs);
    assert!(text.contains("live trains could not be fetched") && text.contains("timetables failed") && text.contains("configuration"));
    assert_clean("the process log", &logs, &needles);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The types that hold the secrets cannot print them.
#[test]
fn secrets_are_redacted_wherever_they_could_be_formatted() {
    let config = V0200Config::new(Secret::new(format!("https://api.example.invalid/{SENTINEL_BASE_PATH}/")), Secret::new(SENTINEL_API_USER_ID));
    let needles = [SENTINEL_API_USER_ID.to_owned(), SENTINEL_BASE_PATH.to_owned(), "example.invalid".to_owned()];
    assert_clean("Debug of the upstream config", format!("{config:?} {config:#?}").as_bytes(), &needles);
    assert_clean("Debug of a secret", format!("{:?}", Secret::new(SENTINEL_API_USER_ID)).as_bytes(), &needles);
    for error in [
        UpstreamError::Timeout,
        UpstreamError::Unreachable,
        UpstreamError::Unavailable(503),
        UpstreamError::Rejected(403),
        UpstreamError::Decode("FacilityList/getStoreList"),
        UpstreamError::NotConfigured,
    ] {
        assert_clean("an upstream error", format!("{error} {error:?} {}", error.code()).as_bytes(), &needles);
    }
}
