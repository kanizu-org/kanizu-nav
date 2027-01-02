//! ADR-04 / ADR-05: the public surface is twelve read-only routes. Routing is
//! computed on the device, so there is nothing for a client to upload — and
//! no endpoint that would accept a position if one tried.

mod common;

use common::rail::{runner, Rail};
use common::{Harness, TOKEN};
use nav_gateway::http::public;
use nav_gateway::sha256_hex;
use nav_gateway::store::ArtifactKey;
use serde_json::json;

/// Stands in for a base map and a tile; the gateway serves both as opaque bytes.
const WORLD_FILE: &[u8] = b"synthetic world file";

const MUTATING: [&str; 4] = ["POST", "PUT", "PATCH", "DELETE"];

/// One path per route, in the order of [`public::ROUTES`], with what each may be cached for.
async fn public_paths(h: &Harness) -> Vec<(String, &'static str)> {
    let catalog = h.get("/cdn/catalog.json").await.json();
    let package = catalog["catalog"]["stations"][0]["package"]["url"].as_str().unwrap().to_owned();
    let sha256 = sha256_hex(WORLD_FILE);
    for key in [ArtifactKey::world_base(&sha256), ArtifactKey::world_tile(&sha256)] {
        h.store.put(&key.unwrap(), WORLD_FILE.into()).await.unwrap();
    }
    let rail = runner(&h.gateway, &Rail::public(h.clock.clone()));
    rail.refresh_static().await.unwrap();
    rail.poll_live().await;
    let index = h.get("/cdn/transit/index.json").await.json();
    let (slug, date) = (index["railways"][0]["slug"].as_str().unwrap(), index["railways"][0]["service_dates"][0].as_str().unwrap());
    h.store.put(&ArtifactKey::transit_calibration(&sha256).unwrap(), "{}".into()).await.unwrap();
    const IMMUTABLE: &str = "public, max-age=31536000, immutable";
    vec![
        ("/healthz".to_owned(), "no-store"),
        ("/cdn/catalog.json".to_owned(), "public, max-age=60, stale-while-revalidate=300, stale-if-error=86400"),
        ("/cdn/stations/sakuramachi-central/directory.json".to_owned(), "public, max-age=300, stale-while-revalidate=600, stale-if-error=86400"),
        ("/cdn/stations/sakuramachi-central/overlay.json".to_owned(), "public, max-age=15, must-revalidate"),
        (format!("/cdn/{package}"), IMMUTABLE),
        ("/cdn/world/index.json".to_owned(), "public, max-age=300, must-revalidate"),
        (format!("/cdn/world/base/{sha256}"), IMMUTABLE),
        (format!("/cdn/world/tiles/{sha256}"), IMMUTABLE),
        ("/cdn/transit/index.json".to_owned(), "public, max-age=300"),
        (format!("/cdn/transit/calibration/{sha256}.json"), "public, max-age=300, must-revalidate"),
        (format!("/cdn/transit/network/{slug}/{date}.json"), "public, max-age=3600"),
        (format!("/cdn/transit/live/{slug}.json"), "public, max-age=10, must-revalidate"),
    ]
}

#[tokio::test]
async fn the_public_surface_is_twelve_read_only_routes() {
    assert_eq!(
        public::ROUTES,
        [
            "/healthz",
            "/cdn/catalog.json",
            "/cdn/stations/{station_id}/directory.json",
            "/cdn/stations/{station_id}/overlay.json",
            "/cdn/packages/{file}",
            "/cdn/world/index.json",
            "/cdn/world/base/{sha256}",
            "/cdn/world/tiles/{sha256}",
            "/cdn/transit/index.json",
            "/cdn/transit/calibration/{file}",
            "/cdn/transit/network/{railway}/{file}",
            "/cdn/transit/live/{file}",
        ]
    );
    let h = Harness::start().await;
    let position = json!({ "lat": 45.0001, "lon": 10.0002, "level_id": "level-1f", "accuracy_m": 4.0, "device_id": "d-1" });
    let paths = public_paths(&h).await;
    assert_eq!(paths.len(), public::ROUTES.len());
    for (path, cache_control) in paths {
        let read = h.get(&path).await;
        assert_eq!((read.status, read.header("cache-control")), (200, cache_control), "{path}");
        assert!(!path.contains("/live/") || !read.header("cache-control").contains("stale"), "an old sighting must not outlive a dead origin");
        if path.starts_with("/cdn/") {
            assert_eq!(read.header("etag"), format!("\"{}\"", sha256_hex(&read.body)), "{path}");
            let again = h.request("GET", &path, &[("if-none-match", read.header("etag"))], None).await;
            assert_eq!((again.status, again.body.len(), again.header("cache-control")), (304, 0, cache_control), "{path}");
        }
        for method in MUTATING {
            let reply = h.request(method, &path, &[], Some(("application/json", serde_json::to_vec(&position).unwrap()))).await;
            assert_eq!(reply.status, 405, "{method} {path} must not be accepted");
            // An operator's token does not change what the CDN routes are.
            let reply = h.request(method, &path, &[("authorization", &format!("Bearer {TOKEN}"))], Some(("application/json", b"{}".to_vec()))).await;
            assert_eq!(reply.status, 405, "{method} {path}");
        }
        // A query string is not an input channel either: same bytes, same tag.
        let with_query = h.get(&format!("{path}?lat=45.0001&lon=10.0002&user=u-1")).await;
        assert_eq!((with_query.status, with_query.header("etag"), &with_query.body), (200, read.header("etag"), &read.body), "{path}");
    }
}

#[tokio::test]
async fn there_is_no_location_route_or_telemetry_endpoint() {
    let h = Harness::start().await;
    let body = json!({ "lat": 45.0001, "lon": 10.0002, "level_id": "level-1f" });
    let guesses = [
        "/location",
        "/locations",
        "/api/location",
        "/api/locations",
        "/api/v1/location",
        "/api/v1/positions",
        "/api/users/me/location",
        "/api/telemetry",
        "/api/track",
        "/api/route",
        "/api/routes",
        "/cdn/location",
        "/cdn/route",
        "/cdn/stations/sakuramachi-central/location",
        "/cdn/stations/sakuramachi-central/positions.json",
        "/cdn/stations/sakuramachi-central/route",
        "/cdn/world/search",
        "/cdn/world/location",
        "/cdn/transit/search",
        "/cdn/transit/journey",
        "/Route/getRouteByPoint",
        "/api/admin/location",
        "/api/admin/stations/sakuramachi-central/location",
        "/api/admin/stations/sakuramachi-central/route",
    ];
    for path in guesses {
        for method in ["GET", "POST", "PUT"] {
            let anonymous = h.request(method, path, &[], Some(("application/json", serde_json::to_vec(&body).unwrap()))).await;
            let expected = if path.starts_with("/api/admin/") { 401 } else { 404 };
            assert_eq!(anonymous.status, expected, "{method} {path}");
            let operator =
                h.request(method, path, &[("authorization", &format!("Bearer {TOKEN}"))], Some(("application/json", serde_json::to_vec(&body).unwrap()))).await;
            assert_eq!(operator.status, 404, "{method} {path} exists for an operator");
        }
    }
    // Nothing a client sent was written anywhere an operator can see.
    assert!(!h.admin("GET", "/audit", None).await.text().contains("45.0001"));
}

const ADMIN_ROUTES: [(&str, &str); 21] = [
    ("GET", "/session"),
    ("GET", "/catalog"),
    ("GET", "/audit"),
    ("GET", "/stations"),
    ("GET", "/stations/sakuramachi-central"),
    ("PUT", "/stations/sakuramachi-central/package"),
    ("PUT", "/stations/sakuramachi-central/maps"),
    ("GET", "/stations/sakuramachi-central/alignment"),
    ("PUT", "/stations/sakuramachi-central/alignment"),
    ("POST", "/stations/sakuramachi-central/alignment/test"),
    ("GET", "/stations/sakuramachi-central/overrides"),
    ("POST", "/stations/sakuramachi-central/overrides"),
    ("DELETE", "/stations/sakuramachi-central/overrides/ovr-000000000000"),
    ("GET", "/stations/sakuramachi-central/calibrations"),
    ("POST", "/stations/sakuramachi-central/calibrations"),
    ("GET", "/stations/sakuramachi-central/calibrations/00/1"),
    ("POST", "/stations/sakuramachi-central/calibrations/00/1/publish"),
    ("POST", "/stations/sakuramachi-central/calibrations/00/1/withdraw"),
    ("POST", "/stations/sakuramachi-central/publish"),
    ("POST", "/stations/sakuramachi-central/withdraw"),
    ("PUT", "/demo/upstream"),
];

#[tokio::test]
async fn admin_routes_require_a_known_bearer_token() {
    let h = Harness::start().await;
    let audit_before = h.audit("").await.len();
    for (method, path) in ADMIN_ROUTES {
        let full = format!("/api/admin{path}");
        let anonymous = h.request(method, &full, &[], None).await;
        assert_eq!((anonymous.status, anonymous.header("www-authenticate")), (401, "Bearer"), "{method} {path}");
        assert_eq!(anonymous.error_code(), "unauthorized");
        for header in [
            "Bearer wrong-token-0000000000",
            "Bearer ",
            "Basic bWlrYTp0ZXN0",
            TOKEN,
            &format!("bearer {TOKEN}"),
            &format!("Bearer {TOKEN}x"),
            &format!("Bearer {}", &TOKEN[..TOKEN.len() - 1]),
        ] {
            let reply = h.request(method, &full, &[("authorization", header)], None).await;
            assert_eq!(reply.status, 401, "{method} {path} accepted `{header}`");
        }
        // A token in the URL is not a credential.
        let in_query = h.request(method, &format!("{full}?token={TOKEN}&access_token={TOKEN}"), &[], None).await;
        assert_eq!(in_query.status, 401, "{method} {path}");
    }
    assert_eq!(h.audit("").await.len(), audit_before, "an unauthenticated request changes nothing and writes nothing");
    assert_eq!(h.get("/cdn/stations/sakuramachi-central/overlay.json").await.json()["outages"].as_array().unwrap().len(), 0);

    let session = h.admin("GET", "/session", None).await;
    assert_eq!(session.status, 200);
    assert_eq!(session.json()["actor"], "mika");
    assert_eq!(session.json()["signing_key"]["algorithm"], "ed25519");
}

#[tokio::test]
async fn browsers_may_read_the_cdn_from_anywhere_and_the_admin_api_only_from_the_console() {
    let h = &Harness::start().await;
    let public = h.request("GET", "/cdn/catalog.json", &[("origin", "https://anywhere.example.invalid")], None).await;
    assert_eq!(public.header("access-control-allow-origin"), "*");
    // A page needs both to tell how far its own clock is off.
    let exposed = public.header("access-control-expose-headers").to_lowercase();
    assert!(exposed.contains("date") && exposed.contains("age") && !public.header("date").is_empty(), "{exposed}");

    let preflight = |origin: &'static str| async move {
        let headers = [("origin", origin), ("access-control-request-method", "GET"), ("access-control-request-headers", "authorization")];
        h.request("OPTIONS", "/api/admin/stations", &headers, None).await
    };
    let console = preflight("http://localhost:3000").await;
    assert_eq!(console.header("access-control-allow-origin"), "http://localhost:3000");
    assert!(console.header("access-control-allow-headers").to_lowercase().contains("authorization"));
    let stranger = preflight("https://evil.example.invalid").await;
    assert_eq!(stranger.header("access-control-allow-origin"), "", "no other origin may script the admin API");
}

#[tokio::test]
async fn artifact_paths_cannot_name_anything_but_an_artifact() {
    let h = Harness::start().await;
    public_paths(&h).await;
    let sha = "0".repeat(64);
    for path in [
        "/cdn/stations/..%2F..%2Fcatalog.json/overlay.json".to_owned(),
        "/cdn/stations/SAKURAMACHI-CENTRAL/overlay.json".to_owned(),
        "/cdn/stations/sakuramachi-central%00/overlay.json".to_owned(),
        "/cdn/stations/sakuramachi-central/directory.json/extra".to_owned(),
        "/cdn/stations/no-such-station/directory.json".to_owned(),
        "/cdn/packages/abc.knznav".to_owned(),
        "/cdn/packages/..%2Fcatalog.json".to_owned(),
        format!("/cdn/packages/{sha}.knznav"),
        format!("/cdn/packages/{sha}.zip"),
        format!("/cdn/packages/{}.knznav", sha.replace('0', "G")),
        "/cdn/catalog.json.bak".to_owned(),
        "/cdn/world".to_owned(),
        "/cdn/world/index.json.bak".to_owned(),
        "/cdn/transit".to_owned(),
        "/cdn/transit/live".to_owned(),
        "/cdn/transit/live/toei-paper".to_owned(),
        "/cdn/transit/live/TOEI-PAPER.json".to_owned(),
        "/cdn/transit/live/toei_paper.json".to_owned(),
        "/cdn/transit/live/odpt.Railway:Toei.Paper.json".to_owned(),
        "/cdn/transit/live/..%2Findex.json".to_owned(),
        "/cdn/transit/live/toei-paper%00.json".to_owned(),
        "/cdn/transit/live/.json".to_owned(),
        "/cdn/transit/network/toei-paper".to_owned(),
        "/cdn/transit/network/toei-paper/1999-01-01.json".to_owned(),
        "/cdn/transit/network/toei-paper/2030-02-30.json".to_owned(),
        "/cdn/transit/network/toei-paper/..%2F..%2Findex.json".to_owned(),
        "/cdn/transit/network/..%2Flive/toei-paper.json".to_owned(),
        "/cdn/transit/network/odpt.Railway:Toei.Paper/2030-01-01.json".to_owned(),
        format!("/cdn/transit/calibration/{sha}.json"),
        format!("/cdn/transit/calibration/{sha}"),
        format!("/cdn/transit/calibration/{}.json", sha256_hex(WORLD_FILE).to_uppercase()),
        "/cdn/transit/calibration/abc.json".to_owned(),
        // The gateway's own record of a railway, which is in the same store.
        "/cdn/private/transit/toei-paper.json".to_owned(),
        "/cdn/private/transit-owner.json".to_owned(),
        "/cdn/transit/live/..%2F..%2Fprivate%2Ftransit%2Ftoei-paper.json".to_owned(),
        "/cdn/".to_owned(),
    ] {
        let reply = h.get(&path).await;
        assert_eq!(reply.status, 404, "{path}");
        assert_eq!(reply.error_code(), "not_found", "{path}");
    }
}
