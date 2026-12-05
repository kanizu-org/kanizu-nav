//! ADR-04 / ADR-05: the `overlay.json` this gateway publishes is consumed by
//! `knz-core` as it stands. Every byte the session sees here was fetched
//! from the gateway's public CDN routes.

mod common;

use std::sync::Arc;

use common::{Harness, AOBA_NORTH, SAKURAMACHI_CENTRAL, SECOND_TOKEN};
use knz_core::package::{LoadedPackage, OpenOptions};
use knz_core::routing::overlay::{Freshness, OverlayError};
use knz_core::routing::{Profile, Route, RouteOutcome, RouteRequest};
use knz_core::session::NavSession;
use nav_gateway::clock::Clock;
use nav_gateway::signing::verify_catalog;
use serde_json::{json, Value};

/// Downloads a station's package the way a client does: catalog → verify → package by hash.
async fn download_package(h: &Harness, station_id: &str) -> Arc<LoadedPackage> {
    let catalog = verify_catalog(&h.get("/cdn/catalog.json").await.body, &h.trusted).expect("catalog verifies");
    let entry = common::find(&catalog["stations"], "station_id", station_id);
    let package = h.get(&format!("/cdn/{}", entry["package"]["url"].as_str().unwrap())).await;
    Arc::new(LoadedPackage::from_bytes(Arc::from(package.body), &OpenOptions::default()).expect("package opens"))
}

async fn overlay_bytes(h: &Harness, station_id: &str) -> Vec<u8> {
    let reply = h.get(&format!("/cdn/stations/{station_id}/overlay.json")).await;
    assert_eq!(reply.status, 200);
    reply.body
}

fn step_free(pkg: &LoadedPackage, from: u32, to: u32) -> RouteRequest {
    let node = |id| pkg.graph().node_index(id).expect("node");
    RouteRequest::new(node(from), node(to), Profile::StepFree)
}

fn assets_used(pkg: &LoadedPackage, route: &Route) -> Vec<String> {
    let graph = pkg.graph();
    let mut used: Vec<String> = Vec::new();
    for hop in &route.hops {
        let edge = graph.edge(hop.edge);
        if edge.connector.is_some() {
            let key = graph.asset(edge.asset).key.to_string();
            if used.last() != Some(&key) {
                used.push(key);
            }
        }
    }
    used
}

async fn put_out_of_service(h: &Harness, asset_id: &str, reason: &str) -> Value {
    let reply = h
        .admin(
            "POST",
            "/stations/sakuramachi-central/overrides",
            Some(json!({ "kind": "outage", "asset_id": asset_id, "status": "out_of_service", "reason": reason, "ttl_seconds": 3600 })),
        )
        .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    reply.json()
}

#[tokio::test]
async fn published_overlay_blocks_step_free_routes_in_knz_core() {
    let h = Harness::start().await;
    let pkg = download_package(&h, SAKURAMACHI_CENTRAL).await;
    let now = h.clock.now_ms();
    let request = step_free(&pkg, 100, 201);

    // No overrides yet: the overlay is fresh and empty, and elevator A carries the route.
    let mut session = NavSession::new(pkg.clone());
    let report = session.apply_overlay_json(&overlay_bytes(&h, SAKURAMACHI_CENTRAL).await).expect("knz-core accepts the published overlay");
    assert!(report.applied && report.unknown_ids.is_empty() && report.outages_applied == 0);
    assert_eq!(session.overlay_status(now).freshness, Freshness::Fresh);
    let RouteOutcome::Route(route) = session.route(&request, now).unwrap() else { panic!("expected a route") };
    assert_eq!(assets_used(&pkg, &route), ["ev-a"]);
    assert!(!route.stale_overlay_warning);

    // One click in the console: elevator A is out. The route detours via elevator B.
    put_out_of_service(&h, "ev-a", "Door fault").await;
    h.clock.advance_ms(1_000);
    let report = session.apply_overlay_json(&overlay_bytes(&h, SAKURAMACHI_CENTRAL).await).unwrap();
    assert_eq!((report.applied, report.outages_applied, report.unknown_ids.len()), (true, 1, 0));
    let RouteOutcome::Route(detour) = session.route(&request, h.clock.now_ms()).unwrap() else { panic!("expected a detour") };
    assert_eq!(assets_used(&pkg, &detour), ["ev-b"]);
    assert!(detour.step_free);

    // Both elevators out: no step-free way up exists, and knz-core says so
    // rather than offering stairs.
    let second = put_out_of_service(&h, "ev-b", "Power cut").await;
    h.clock.advance_ms(1_000);
    let bytes = overlay_bytes(&h, SAKURAMACHI_CENTRAL).await;
    let report = session.apply_overlay_json(&bytes).unwrap();
    assert_eq!((report.applied, report.outages_applied), (true, 2));
    let outcome = session.route(&request, h.clock.now_ms()).unwrap();
    let RouteOutcome::StepFreeBlockedByOutage(blocked) = outcome else { panic!("expected StepFreeBlockedByOutage, got {outcome:?}") };
    assert_eq!(blocked.blocking_asset_ids, ["ev-a", "ev-b"]);
    assert!(!blocked.stale_overlay_warning, "the overlay is fresh: the block is a fact, not a precaution");

    // A session that starts cold from the same bytes reaches the same answer.
    let mut cold = NavSession::new(pkg.clone());
    cold.apply_overlay_json(&bytes).unwrap();
    assert!(matches!(cold.route(&request, h.clock.now_ms()).unwrap(), RouteOutcome::StepFreeBlockedByOutage(_)));

    // Clearing one override reopens the detour.
    let cleared = h.admin_as(SECOND_TOKEN, "DELETE", &format!("/stations/sakuramachi-central/overrides/{}", second["id"].as_str().unwrap()), None).await;
    assert_eq!(cleared.status, 200, "{}", cleared.text());
    assert_eq!(cleared.json()["cleared_by"], "ken");
    h.clock.advance_ms(1_000);
    session.apply_overlay_json(&overlay_bytes(&h, SAKURAMACHI_CENTRAL).await).unwrap();
    let RouteOutcome::Route(reopened) = session.route(&request, h.clock.now_ms()).unwrap() else { panic!("expected a route again") };
    assert_eq!(assets_used(&pkg, &reopened), ["ev-b"]);
}

#[tokio::test]
async fn overlay_carries_direction_flips_congestion_and_line_banners() {
    let h = Harness::start().await;
    let pkg = download_package(&h, SAKURAMACHI_CENTRAL).await;
    for body in [
        json!({ "kind": "direction", "asset_id": "esc-1", "direction": "reverse", "reason": "Evening rush: escalator runs down", "ttl_seconds": 7200 }),
        json!({ "kind": "congestion", "level_id": "level-2f", "multiplier": 1.8, "reason": "Event crowd on the upper concourse" }),
        json!({ "kind": "outage", "asset_id": "ev-a", "status": "out_of_service", "reason": "Inspection" }),
    ] {
        let reply = h.admin("POST", "/stations/sakuramachi-central/overrides", Some(body)).await;
        assert_eq!(reply.status, 200, "{}", reply.text());
    }

    let bytes = overlay_bytes(&h, SAKURAMACHI_CENTRAL).await;
    let overlay: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(overlay["station_id"], SAKURAMACHI_CENTRAL);
    assert_eq!(overlay["outages"][0]["asset_id"], "ev-a");
    assert_eq!(overlay["operation_banners"].as_array().unwrap().len(), 2);
    let delayed = common::find(&overlay["operation_banners"], "line_code", "MD");
    assert_eq!((&delayed["status"], &delayed["line_name"]["en"]), (&Value::from("delayed"), &Value::from("Midorigaoka Line")));
    assert_eq!(delayed["message"]["ja"], "信号確認のため 10分程度の遅れが出ています");
    assert_eq!(overlay["upstream"]["banners"], "live");

    let mut session = NavSession::new(pkg.clone());
    let report = session.apply_overlay_json(&bytes).expect("knz-core accepts every section");
    assert_eq!((report.outages_applied, report.directions_applied, report.congestion_applied), (1, 1, 1));
    assert!(report.unknown_ids.is_empty() && report.not_reversible.is_empty(), "{report:?}");
    let escalator = pkg.graph().resolve_asset("esc-1").unwrap();
    assert!(session.mask().is_flipped(escalator));
    assert!(session.mask().is_server_blocked(pkg.graph().resolve_asset("ev-a").unwrap()));
}

#[tokio::test]
async fn overlay_is_bound_to_its_station_and_its_ttl() {
    let h = Harness::start().await;
    let pkg = download_package(&h, SAKURAMACHI_CENTRAL).await;
    let mut session = NavSession::new(pkg.clone());

    // Another station's overlay is refused outright.
    let foreign = overlay_bytes(&h, AOBA_NORTH).await;
    assert!(matches!(session.apply_overlay_json(&foreign), Err(OverlayError::StationMismatch { .. })));

    put_out_of_service(&h, "ev-a", "Door fault").await;
    let bytes = overlay_bytes(&h, SAKURAMACHI_CENTRAL).await;
    let overlay: Value = serde_json::from_slice(&bytes).unwrap();
    let (generated, valid_until) = (
        knz_core::time::parse_rfc3339(overlay["generated_at"].as_str().unwrap()).unwrap(),
        knz_core::time::parse_rfc3339(overlay["valid_until"].as_str().unwrap()).unwrap(),
    );
    assert!((h.clock.now_ms()..h.clock.now_ms() + 100).contains(&generated), "stamped now, nudged past earlier publishes in the same millisecond");
    assert!(valid_until - generated <= knz_core::routing::overlay::STALE_AFTER_MS, "the gateway never claims validity past knz-core's own staleness limit");

    session.apply_overlay_json(&bytes).unwrap();
    assert_eq!(session.overlay_status(h.clock.now_ms()).freshness, Freshness::Fresh);
    // If the gateway dies and the client keeps the last overlay, it goes stale on schedule.
    assert_eq!(session.overlay_status(valid_until + 1).freshness, Freshness::Expired);
    let RouteOutcome::Route(route) = session.route(&step_free(&pkg, 100, 201), valid_until + 1).unwrap() else { panic!("expected a route") };
    assert!(route.stale_overlay_warning);

    // The refresh tick keeps `generated_at` moving and drops an override when its TTL lapses.
    h.clock.advance_ms(30 * 60 * 1_000);
    h.gateway.refresh_all().await;
    let later: Value = serde_json::from_slice(&overlay_bytes(&h, SAKURAMACHI_CENTRAL).await).unwrap();
    assert_eq!(knz_core::time::parse_rfc3339(later["generated_at"].as_str().unwrap()).unwrap(), h.clock.now_ms());
    assert_eq!(later["outages"].as_array().unwrap().len(), 1, "a one-hour override is still in force after thirty minutes");
    h.clock.advance_ms(31 * 60 * 1_000);
    h.gateway.refresh_all().await;
    let expired: Value = serde_json::from_slice(&overlay_bytes(&h, SAKURAMACHI_CENTRAL).await).unwrap();
    assert!(expired["outages"].as_array().unwrap().is_empty(), "the override lapsed with its TTL");
}

/// S-1: overlays published within the same millisecond still order, and a
/// client handed them out of order keeps the newer one.
#[tokio::test]
async fn overlays_published_in_the_same_instant_never_let_the_older_one_win() {
    let h = Harness::start().await;
    let pkg = download_package(&h, SAKURAMACHI_CENTRAL).await;
    let stamp = |doc: &Value| (knz_core::time::parse_rfc3339(doc["generated_at"].as_str().unwrap()).unwrap(), doc["overlay_seq"].as_u64().unwrap());

    // The clock does not move between the two publishes.
    let older_bytes = overlay_bytes(&h, SAKURAMACHI_CENTRAL).await;
    put_out_of_service(&h, "ev-a", "Door fault").await;
    let newer_bytes = overlay_bytes(&h, SAKURAMACHI_CENTRAL).await;
    let (older, newer): (Value, Value) = (serde_json::from_slice(&older_bytes).unwrap(), serde_json::from_slice(&newer_bytes).unwrap());
    let (older_at, older_seq) = stamp(&older);
    let (newer_at, newer_seq) = stamp(&newer);
    assert!(newer_at > older_at && newer_seq > older_seq, "{older_at}/{older_seq} then {newer_at}/{newer_seq}");
    assert!(older["generated_at"].as_str().unwrap().ends_with('Z') && older["generated_at"].as_str().unwrap().contains('.'), "milliseconds are published");

    let ev_a = pkg.graph().resolve_asset("ev-a").unwrap();
    let mut session = NavSession::new(pkg.clone());
    assert!(session.apply_overlay_json(&newer_bytes).unwrap().applied);
    assert!(!session.apply_overlay_json(&older_bytes).unwrap().applied, "the CDN served the older overlay last");
    assert!(session.mask().is_server_blocked(ev_a));

    // A gateway restarted on the same store continues the sequence.
    let restarted = nav_gateway::gateway::Gateway::new(
        h.repo.clone(),
        h.store.clone(),
        nav_gateway::signing::CatalogSigner::ephemeral(),
        h.clock.clone(),
        nav_gateway::config::PipelineConfig::default(),
    );
    let after_restart = restarted.republish_overlay(SAKURAMACHI_CENTRAL).await.unwrap();
    let after_at = knz_core::time::parse_rfc3339(&after_restart.generated_at).unwrap();
    assert!(after_at > newer_at && after_restart.overlay_seq > Some(newer_seq));
    assert!(session.apply_overlay_json(&serde_json::to_vec(&after_restart).unwrap()).unwrap().applied);
}

/// S-1: the overlay order lives in the repository, not only in the snapshot
/// store. A gateway restarted on the same SQLite database but a brand-new,
/// empty store continues `overlay_seq` instead of restarting it at 1, so a
/// client already holding the last overlay accepts the next one.
#[tokio::test]
async fn overlay_seq_survives_a_restart_onto_an_empty_store() {
    let path = std::env::temp_dir().join(format!("nav-gateway-overlay-restart-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let repo: Arc<dyn nav_gateway::repo::Repository> = Arc::new(nav_gateway::repo::SqliteRepository::open(&path).unwrap());
    let h = Harness::start_with(common::Options { repo, ..common::Options::default() }).await;
    let pkg = download_package(&h, SAKURAMACHI_CENTRAL).await;
    let ev_a = pkg.graph().resolve_asset("ev-a").unwrap();

    put_out_of_service(&h, "ev-a", "Door fault").await;
    h.clock.advance_ms(1_000);
    let before = h.gateway.republish_overlay(SAKURAMACHI_CENTRAL).await.unwrap();
    let before_seq = before.overlay_seq.expect("seq is published");
    assert!(before_seq > 1, "rollout and the override already published overlays");
    let mut session = NavSession::new(pkg.clone());
    assert!(session.apply_overlay_json(&serde_json::to_vec(&before).unwrap()).unwrap().applied);
    assert!(session.mask().is_server_blocked(ev_a));

    // Restart: the process, its in-memory stamps and its object store are
    // gone; only the database file remains (reopened through a new
    // connection). The clock has even stepped back.
    let reopened: Arc<dyn nav_gateway::repo::Repository> = Arc::new(nav_gateway::repo::SqliteRepository::open(&path).unwrap());
    let fresh_store = Arc::new(nav_gateway::store::MemoryStore::new());
    let clock = Arc::new(nav_gateway::clock::ManualClock::new(h.clock.now_ms() - 5_000));
    let restarted = nav_gateway::gateway::Gateway::new(
        reopened.clone(),
        fresh_store.clone(),
        nav_gateway::signing::CatalogSigner::ephemeral(),
        clock,
        nav_gateway::config::PipelineConfig::default(),
    );
    let after = restarted.republish_overlay(SAKURAMACHI_CENTRAL).await.unwrap();
    assert_eq!(after.overlay_seq, Some(before_seq + 1), "the sequence continues N -> N+1");
    let (before_at, after_at) = (knz_core::time::parse_rfc3339(&before.generated_at).unwrap(), knz_core::time::parse_rfc3339(&after.generated_at).unwrap());
    assert!(after_at > before_at, "generated_at keeps moving forward across the restart");
    assert_eq!(reopened.overlay_stamp(SAKURAMACHI_CENTRAL).await.unwrap().map(|s| s.seq), Some(before_seq + 1), "the new stamp is persisted");

    // The live session takes the post-restart overlay: the override, read
    // back from the database, still blocks ev-a.
    let report = session.apply_overlay_json(&serde_json::to_vec(&after).unwrap()).unwrap();
    assert!(report.applied, "a session holding seq {before_seq} accepts seq {}", before_seq + 1);
    assert!(session.mask().is_server_blocked(ev_a));
    let _ = std::fs::remove_file(&path);
}

/// S-1: after the clock steps back by more than an override's TTL, the
/// overlay's `generated_at` stays ahead of the wall clock to keep the order,
/// but a fresh override is still judged against the wall clock: an elevator
/// reported out of service a moment ago is in the published overlay.
#[tokio::test]
async fn an_override_created_after_a_backward_clock_step_is_published() {
    let h = Harness::start().await;
    let pkg = download_package(&h, SAKURAMACHI_CENTRAL).await;
    let before: Value = serde_json::from_slice(&overlay_bytes(&h, SAKURAMACHI_CENTRAL).await).unwrap();
    let before_at = knz_core::time::parse_rfc3339(before["generated_at"].as_str().unwrap()).unwrap();
    let before_seq = before["overlay_seq"].as_u64().unwrap();

    // Two hours back: further than the override's one-hour TTL.
    h.clock.advance_ms(-2 * 60 * 60 * 1_000);
    let now = h.clock.now_ms();
    put_out_of_service(&h, "ev-a", "Door fault").await;

    let bytes = overlay_bytes(&h, SAKURAMACHI_CENTRAL).await;
    let after: Value = serde_json::from_slice(&bytes).unwrap();
    let outages = after["outages"].as_array().unwrap();
    assert_eq!(outages.len(), 1, "the new override is in force: {after}");
    assert_eq!(outages[0]["asset_id"], "ev-a");
    assert_eq!(outages[0]["status"], "out_of_service");
    assert!(after["overlay_seq"].as_u64().unwrap() > before_seq, "overlay_seq still increments");
    assert!(knz_core::time::parse_rfc3339(after["generated_at"].as_str().unwrap()).unwrap() > before_at, "generated_at still moves forward");
    let valid_until = knz_core::time::parse_rfc3339(after["valid_until"].as_str().unwrap()).unwrap();
    let ttl_ms = nav_gateway::config::PipelineConfig::default().overlay_ttl.as_millis() as i64;
    assert_eq!(valid_until, now + ttl_ms, "validity runs from the wall clock, not the nudged stamp");

    let mut session = NavSession::new(pkg.clone());
    assert!(session.apply_overlay_json(&bytes).unwrap().applied);
    assert!(session.mask().is_server_blocked(pkg.graph().resolve_asset("ev-a").unwrap()));
}

#[tokio::test]
async fn overrides_are_validated_against_the_package() {
    let h = Harness::start().await;
    let post = |body: Value| h.admin("POST", "/stations/sakuramachi-central/overrides", Some(body));
    for (body, why) in [
        (json!({ "kind": "outage", "asset_id": "ev-zz", "status": "out_of_service", "reason": "x" }), "unknown asset"),
        (json!({ "kind": "direction", "asset_id": "ev-a", "direction": "reverse", "reason": "x" }), "an elevator has no direction"),
        (json!({ "kind": "congestion", "level_id": "level-9f", "multiplier": 2.0, "reason": "x" }), "unknown level"),
        (json!({ "kind": "congestion", "level_id": "level-2f", "multiplier": 0.0, "reason": "x" }), "multiplier below knz-core's range"),
        (json!({ "kind": "congestion", "level_id": "level-2f", "multiplier": 1000.0, "reason": "x" }), "multiplier above knz-core's range"),
        (json!({ "kind": "outage", "asset_id": "ev-a", "status": "out_of_service", "reason": "  " }), "blank reason"),
        (json!({ "kind": "outage", "asset_id": "ev-a", "status": "out_of_service", "reason": "x", "ttl_seconds": 5 }), "ttl too short"),
        (json!({ "kind": "outage", "asset_id": "ev-a", "status": "out_of_service", "reason": "x", "ttl_seconds": 99_999_999 }), "ttl too long"),
    ] {
        let reply = post(body).await;
        assert_eq!((reply.status, reply.error_code().as_str()), (422, "invalid_request"), "{why}: {}", reply.text());
    }
    let overlay: Value = serde_json::from_slice(&overlay_bytes(&h, SAKURAMACHI_CENTRAL).await).unwrap();
    assert!(overlay["outages"].as_array().unwrap().is_empty() && overlay["directions"].as_array().unwrap().is_empty());
    assert!(h.audit("?action=override").await.is_empty(), "a refused override leaves no override on record");

    // The audit entry is written with the override, by the operator the token belongs to.
    let created = post(json!({ "kind": "outage", "asset_id": "ev-a", "status": "out_of_service", "reason": "Door fault", "actor": "somebody-else" })).await;
    assert_eq!(created.status, 200, "{}", created.text());
    assert_eq!(created.json()["actor"], "mika", "the actor is the token's, never the request's");
    let audit = h.audit("?action=override.created").await;
    assert_eq!(audit.len(), 1);
    assert_eq!(
        (&audit[0]["actor"], &audit[0]["detail"]["asset_id"], &audit[0]["detail"]["reason"]),
        (&Value::from("mika"), &Value::from("ev-a"), &Value::from("Door fault"))
    );
}
