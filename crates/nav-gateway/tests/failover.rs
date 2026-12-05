//! ADR-04: a simulated `v0200` outage. Whatever the upstream does — `503`,
//! or accepting the connection and never answering — the gateway keeps
//! serving the last-known-good catalog, directory and overlay, emergency
//! overrides keep working, and the upstream is reported degraded.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{Harness, Options, AOBA_NORTH, OPERATOR, SAKURAMACHI_CENTRAL};
use knz_core::package::{LoadedPackage, OpenOptions};
use knz_core::routing::{Profile, RouteOutcome, RouteRequest};
use knz_core::session::NavSession;
use nav_gateway::clock::Clock;
use nav_gateway::signing::verify_catalog;
use nav_gateway::upstream::mock::Fault;
use serde_json::{json, Value};

const CDN: [&str; 3] = ["/cdn/catalog.json", "/cdn/stations/sakuramachi-central/directory.json", "/cdn/stations/aoba-north/directory.json"];

async fn snapshot(h: &Harness) -> Vec<Vec<u8>> {
    let mut bodies = Vec::new();
    for path in CDN {
        let reply = h.get(path).await;
        assert_eq!(reply.status, 200, "{path}");
        bodies.push(reply.body);
    }
    bodies
}

async fn upstream_of(h: &Harness, station_id: &str) -> Value {
    let stations = h.admin("GET", "/stations", None).await.json();
    stations["stations"].as_array().unwrap().iter().find(|rollout| rollout["station"]["id"] == station_id).expect("the station is listed")["upstream"].clone()
}

async fn outage_survives(fault: Fault, expected_error: &str) {
    let h = Harness::start().await;
    let healthy = snapshot(&h).await;
    assert_eq!(h.get("/healthz").await.json(), json!({ "status": "ok", "upstream": "ok" }));
    let requests_before = h.mock.requests();

    // ---- the upstream goes down
    h.mock.set_fault(fault);
    h.clock.advance_ms(60_000);
    h.gateway.refresh_all().await;
    assert!(h.mock.requests() > requests_before, "the gateway really did ask the broken upstream");

    // The gateway itself is healthy, and says its upstream is not.
    assert_eq!(h.get("/healthz").await.json(), json!({ "status": "ok", "upstream": "degraded" }));
    let health = upstream_of(&h, SAKURAMACHI_CENTRAL).await;
    assert_eq!((&health["status"], &health["last_error"]), (&Value::from("degraded"), &Value::from(expected_error)), "{health}");
    assert!(health["consecutive_failures"].as_u64().unwrap() >= 1);
    assert_eq!(health["last_success_at_ms"], Value::from(h.clock.now_ms() - 60_000));

    // Last-known-good catalog and directories are served, byte for byte.
    assert_eq!(snapshot(&h).await, healthy);
    assert!(verify_catalog(&healthy[0], &h.trusted).is_ok());

    // The overlay keeps being regenerated — its freshness is the gateway's
    // own — and carries the last line status it saw, marked as such.
    let overlay = h.get("/cdn/stations/sakuramachi-central/overlay.json").await.json();
    assert_eq!(knz_core::time::parse_rfc3339(overlay["generated_at"].as_str().unwrap()).unwrap(), h.clock.now_ms());
    assert_eq!(overlay["upstream"]["banners"], "last_known_good");
    assert_eq!(overlay["operation_banners"].as_array().unwrap().len(), 2);

    // ---- an elevator fails while the upstream is still down
    let created = h
        .admin(
            "POST",
            "/stations/sakuramachi-central/overrides",
            Some(json!({ "kind": "outage", "asset_id": "ev-a", "status": "out_of_service", "reason": "Flooded pit" })),
        )
        .await;
    assert_eq!(created.status, 200, "an override needs nothing from the upstream: {}", created.text());
    let second = h
        .admin(
            "POST",
            "/stations/sakuramachi-central/overrides",
            Some(json!({ "kind": "outage", "asset_id": "ev-b", "status": "out_of_service", "reason": "Flooded pit" })),
        )
        .await;
    assert_eq!(second.status, 200);

    let overlay = h.get("/cdn/stations/sakuramachi-central/overlay.json").await;
    let outages = overlay.json()["outages"].clone();
    assert_eq!(outages.as_array().unwrap().iter().map(|o| o["asset_id"].as_str().unwrap()).collect::<Vec<_>>(), ["ev-a", "ev-b"]);

    // …and a client on the last-known-good package is protected at once.
    let catalog = verify_catalog(&h.get("/cdn/catalog.json").await.body, &h.trusted).unwrap();
    let url = common::find(&catalog["stations"], "station_id", SAKURAMACHI_CENTRAL)["package"]["url"].as_str().unwrap().to_owned();
    let pkg = Arc::new(LoadedPackage::from_bytes(Arc::from(h.get(&format!("/cdn/{url}")).await.body), &OpenOptions::default()).unwrap());
    let mut session = NavSession::new(pkg.clone());
    session.apply_overlay_json(&overlay.body).unwrap();
    let node = |id| pkg.graph().node_index(id).unwrap();
    let outcome = session.route(&RouteRequest::new(node(100), node(201), Profile::StepFree), h.clock.now_ms()).unwrap();
    assert!(matches!(outcome, RouteOutcome::StepFreeBlockedByOutage(_)), "{outcome:?}");

    // ---- an operator publishes during the outage
    h.clock.advance_ms(60_000);
    let published = h.admin("POST", "/stations/sakuramachi-central/publish", None).await;
    assert_eq!(published.status, 200, "publishing falls back to the last-known-good snapshot: {}", published.text());
    let report = published.json();
    assert_eq!(report["publication"]["upstream_stale"], true);
    assert_eq!(report["upstream"]["status"], "degraded");
    assert_eq!(report["catalog"]["signature_valid"], true);

    let directory = h.get("/cdn/stations/sakuramachi-central/directory.json").await.json();
    assert_eq!(directory["source"]["stale"], true, "the directory admits its data is the previous fetch");
    let before: Value = serde_json::from_slice(&healthy[1]).unwrap();
    assert_eq!(directory["source"]["as_of"], before["source"]["as_of"]);
    assert_eq!((&directory["facilities"], &directory["stores"]), (&before["facilities"], &before["stores"]), "same records as before the outage");
    assert!(verify_catalog(&h.get("/cdn/catalog.json").await.body, &h.trusted).is_ok(), "the re-signed catalog verifies");
    let audit = h.audit("?station_id=sakuramachi-central&action=publish.succeeded").await;
    assert_eq!((&audit[0]["detail"]["upstream"], &audit[0]["actor"]), (&Value::from("last_known_good"), &Value::from(OPERATOR)));
    // The overrides outlive the publish.
    assert_eq!(h.get("/cdn/stations/sakuramachi-central/overlay.json").await.json()["outages"].as_array().unwrap().len(), 2);

    // ---- the upstream comes back
    h.mock.set_fault(Fault::None);
    h.clock.advance_ms(60_000);
    h.gateway.refresh_all().await;
    assert_eq!(h.get("/healthz").await.json()["upstream"], "ok");
    let health = upstream_of(&h, AOBA_NORTH).await;
    assert_eq!((&health["status"], &health["consecutive_failures"]), (&Value::from("ok"), &Value::from(0)));
    let overlay = h.get("/cdn/stations/sakuramachi-central/overlay.json").await.json();
    assert_eq!(overlay["upstream"]["banners"], "live");
    assert_eq!(overlay["outages"].as_array().unwrap().len(), 2, "recovery does not clear an operator's override");
    let republished = h.admin("POST", "/stations/sakuramachi-central/publish", None).await.json();
    assert_eq!(republished["publication"]["upstream_stale"], false);
    assert_eq!(h.get("/cdn/stations/sakuramachi-central/directory.json").await.json()["source"]["stale"], false);
}

#[tokio::test]
async fn serves_last_known_good_through_an_upstream_503() {
    outage_survives(Fault::Unavailable, "unavailable").await;
}

#[tokio::test]
async fn serves_last_known_good_through_an_upstream_timeout() {
    outage_survives(Fault::Hang, "timeout").await;
}

#[tokio::test]
async fn serves_last_known_good_when_the_upstream_is_unreachable() {
    let h = Harness::start().await;
    let healthy = snapshot(&h).await;
    // Nothing listens here: the connection itself is refused.
    let closed = {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.local_addr().unwrap()
    };
    h.gateway
        .set_upstream(SAKURAMACHI_CENTRAL, Arc::new(common::provider(closed, SAKURAMACHI_CENTRAL, common::SENTINEL_API_USER_ID, Duration::from_millis(400))));
    let published = h.admin("POST", "/stations/sakuramachi-central/publish", None).await;
    assert_eq!(published.status, 200, "{}", published.text());
    assert_eq!(published.json()["publication"]["upstream_stale"], true);
    assert_eq!(upstream_of(&h, SAKURAMACHI_CENTRAL).await["last_error"], "unreachable");
    assert_eq!(upstream_of(&h, AOBA_NORTH).await["status"], "ok", "one station's upstream does not taint another's");
    let after = snapshot(&h).await;
    assert_eq!(after[2], healthy[2]);
    assert!(verify_catalog(&after[0], &h.trusted).is_ok());
}

/// With no earlier snapshot there is nothing honest to publish: the gateway
/// refuses rather than roll out a station with an empty directory.
#[tokio::test]
async fn a_first_publish_during_an_outage_is_refused() {
    let h = Harness::start_with(Options { roll_out: false, ..Options::default() }).await;
    let station = h.station(AOBA_NORTH);
    let uploaded = h
        .request(
            "PUT",
            "/api/admin/stations/aoba-north/package?name_ja=青葉北&name_en=Aoba%20North",
            &[("authorization", &format!("Bearer {}", common::TOKEN))],
            Some(("application/octet-stream", station.package.clone())),
        )
        .await;
    assert_eq!(uploaded.status, 200, "{}", uploaded.text());
    assert_eq!(uploaded.json()["name"], json!({ "ja": "青葉北", "en": "Aoba North" }));
    let saved = h.admin("PUT", "/stations/aoba-north/alignment", Some(json!({ "control_points": station.control_points }))).await;
    assert_eq!(saved.status, 200, "{}", saved.text());

    h.mock.set_fault(Fault::Unavailable);
    let refused = h.admin("POST", "/stations/aoba-north/publish", None).await;
    assert_eq!((refused.status, refused.error_code().as_str()), (503, "no_upstream_data"), "{}", refused.text());
    assert_eq!(h.get("/cdn/stations/aoba-north/directory.json").await.status, 404);
    assert_eq!(h.get("/cdn/catalog.json").await.status, 404, "nothing was ever published");
    let audit = h.audit("?action=publish").await;
    assert_eq!((&audit[0]["action"], &audit[0]["detail"]["code"]), (&Value::from("publish.refused"), &Value::from("no_upstream_data")));

    // An override still works for a station that has a package but no publication.
    let created = h
        .admin(
            "POST",
            "/stations/aoba-north/overrides",
            Some(json!({ "kind": "outage", "asset_id": "shaft-0", "status": "out_of_service", "reason": "Reported by staff" })),
        )
        .await;
    assert_eq!(created.status, 200, "{}", created.text());
    assert_eq!(h.get("/cdn/stations/aoba-north/overlay.json").await.json()["outages"][0]["asset_id"], "shaft-0");

    h.mock.set_fault(Fault::None);
    let published = h.admin("POST", "/stations/aoba-north/publish", None).await;
    assert_eq!(published.status, 200, "{}", published.text());
    assert_eq!(verify_catalog(&h.get("/cdn/catalog.json").await.body, &h.trusted).unwrap()["stations"].as_array().unwrap().len(), 1);
}
