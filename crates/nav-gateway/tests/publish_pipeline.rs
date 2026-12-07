//! The publish pipeline end to end, read back over HTTP exactly as a CDN
//! edge or a client would: signed catalog, content-addressed package,
//! normalised directory, cache headers.

mod common;

use std::sync::Arc;

use common::{find, Harness, AOBA_NORTH, SAKURAMACHI_CENTRAL};
use knz_core::package::{LoadedPackage, OpenOptions};
use knz_core::routing::overlay::Overlay;
use nav_gateway::sha256_hex;
use nav_gateway::signing::{verify_catalog, CatalogSigner, VerifyError};
use serde_json::Value;

#[tokio::test]
async fn publishes_a_signed_catalog_whose_every_link_resolves() {
    let h = Harness::start().await;
    let reply = h.get("/cdn/catalog.json").await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("content-type"), "application/json; charset=utf-8");
    assert_eq!(reply.header("cache-control"), "public, max-age=60, stale-while-revalidate=300, stale-if-error=86400");
    assert_eq!(reply.header("etag"), format!("\"{}\"", sha256_hex(&reply.body)));

    let catalog = verify_catalog(&reply.body, &h.trusted).expect("the catalog verifies under the gateway's key");
    let stations = catalog["stations"].as_array().expect("stations");
    assert_eq!(stations.iter().map(|s| s["station_id"].as_str().unwrap()).collect::<Vec<_>>(), [AOBA_NORTH, SAKURAMACHI_CENTRAL]);
    assert_eq!(find(&catalog["stations"], "station_id", SAKURAMACHI_CENTRAL)["name"], serde_json::json!({ "ja": "桜町中央", "en": "Sakuramachi Central" }));

    for station in stations {
        let station_id = station["station_id"].as_str().unwrap();
        let sha256 = station["package"]["sha256"].as_str().unwrap();
        assert_eq!(station["package"]["url"], format!("packages/{sha256}.knznav"));

        let package = h.get(&format!("/cdn/{}", station["package"]["url"].as_str().unwrap())).await;
        assert_eq!(package.status, 200);
        assert_eq!(sha256_hex(&package.body), sha256, "the package is served under its own hash");
        assert_eq!(package.body.len() as u64, station["package"]["size_bytes"].as_u64().unwrap());
        assert_eq!(package.header("cache-control"), "public, max-age=31536000, immutable");
        assert_eq!(package.header("etag"), format!("\"{sha256}\""));
        assert_eq!(package.header("content-type"), "application/vnd.kanizu.knznav+zip");
        let opened = LoadedPackage::from_bytes(Arc::from(package.body), &OpenOptions::default()).expect("knz-core opens what the gateway serves");
        assert_eq!(opened.manifest().station_id, station_id);

        let directory = h.get(&format!("/cdn/{}", station["directory_url"].as_str().unwrap())).await;
        assert_eq!(directory.status, 200);
        assert_eq!(directory.header("cache-control"), "public, max-age=300, stale-while-revalidate=600, stale-if-error=86400");
        assert_eq!(directory.json()["station_id"], station_id);

        let overlay = h.get(&format!("/cdn/{}", station["overlay_url"].as_str().unwrap())).await;
        assert_eq!(overlay.status, 200);
        // Outage data is never served stale on error.
        assert_eq!(overlay.header("cache-control"), "public, max-age=15, must-revalidate");
        assert_eq!(Overlay::parse(&overlay.body).expect("knz-core parses the overlay").station_id.as_deref(), Some(station_id));
    }
}

#[tokio::test]
async fn conditional_requests_are_answered_with_304() {
    let h = Harness::start().await;
    for path in ["/cdn/catalog.json", "/cdn/stations/sakuramachi-central/directory.json", "/cdn/stations/sakuramachi-central/overlay.json"] {
        let first = h.get(path).await;
        let etag = first.header("etag").to_owned();
        assert!(etag.starts_with('"') && etag.len() == 66, "{etag}");

        let again = h.request("GET", path, &[("if-none-match", &etag)], None).await;
        assert_eq!(again.status, 304, "{path}");
        assert!(again.body.is_empty());
        assert_eq!(again.header("etag"), etag);
        assert_eq!(again.header("cache-control"), first.header("cache-control"));

        let listed = h.request("GET", path, &[("if-none-match", &format!("\"other\", W/{etag}"))], None).await;
        assert_eq!(listed.status, 304, "{path}");
        let changed = h.request("GET", path, &[("if-none-match", "\"0000\"")], None).await;
        assert_eq!((changed.status, changed.body.len()), (200, first.body.len()), "{path}");
    }
}

#[tokio::test]
async fn a_tampered_catalog_is_rejected() {
    let h = Harness::start().await;
    let served = h.get("/cdn/catalog.json").await.body;
    let text = String::from_utf8(served.clone()).unwrap();
    assert!(verify_catalog(&served, &h.trusted).is_ok());

    // Formatting is not part of what is signed; content is.
    let reformatted = serde_json::to_vec(&serde_json::from_slice::<Value>(&served).unwrap()).unwrap();
    assert!(verify_catalog(&reformatted, &h.trusted).is_ok(), "the signature covers the canonical form, not the whitespace");

    let renamed = text.replace("Sakuramachi Central", "Sakuramachi Centrel");
    assert_ne!(renamed, text);
    assert_eq!(verify_catalog(renamed.as_bytes(), &h.trusted).unwrap_err(), VerifyError::BadSignature);

    // Point one station at the other's package: the attack signing exists to stop.
    let envelope: Value = serde_json::from_slice(&served).unwrap();
    let hashes: Vec<&str> = envelope["catalog"]["stations"].as_array().unwrap().iter().map(|s| s["package"]["sha256"].as_str().unwrap()).collect();
    let swapped = text.replace(hashes[0], hashes[1]);
    assert_ne!(swapped, text);
    assert_eq!(verify_catalog(swapped.as_bytes(), &h.trusted).unwrap_err(), VerifyError::BadSignature);

    let signature = envelope["signature"]["value"].as_str().unwrap();
    let flipped = format!("{}{}", if signature.starts_with('0') { "1" } else { "0" }, &signature[1..]);
    assert_eq!(verify_catalog(text.replace(signature, &flipped).as_bytes(), &h.trusted).unwrap_err(), VerifyError::BadSignature);

    // A catalog signed by somebody else's key, however valid, is not ours.
    assert_eq!(verify_catalog(&served, &CatalogSigner::ephemeral().trusted_keys()).unwrap_err(), VerifyError::UnknownKey);
    let resigned = CatalogSigner::ephemeral().sign(&envelope["catalog"]).unwrap();
    assert_eq!(verify_catalog(&resigned, &h.trusted).unwrap_err(), VerifyError::UnknownKey);

    let mut unsigned = envelope.clone();
    unsigned.as_object_mut().unwrap().remove("signature");
    assert_eq!(verify_catalog(&serde_json::to_vec(&unsigned).unwrap(), &h.trusted).unwrap_err(), VerifyError::Malformed);
}

/// Field names and conventions of the `v0200` wire format. None may survive
/// into a published document.
const WIRE_TOKENS: [&str; 18] = [
    "symbol_id",
    "rflag",
    "time_week",
    "time_open",
    "time_close",
    "nodeid",
    "is_map_link",
    "is_show_detail",
    "delete_flg",
    "category_restaurant",
    "category_bento",
    "store_hp",
    "link_hp",
    "area_name",
    "floor_detail",
    "lin_cd",
    "ope_nm",
    "<br>",
];

#[tokio::test]
async fn the_directory_is_normalised_and_bilingual() {
    let h = Harness::start().await;
    for station_id in [SAKURAMACHI_CENTRAL, AOBA_NORTH] {
        let reply = h.get(&format!("/cdn/stations/{station_id}/directory.json")).await;
        let text = reply.text();
        for token in WIRE_TOKENS {
            assert!(!text.contains(token), "{station_id}: `{token}` leaked from the wire format");
        }
        let directory = reply.json();
        let feed = &h.station(station_id).upstream;
        assert_eq!(directory["facilities"].as_array().unwrap().len(), feed.facilities.len());
        assert_eq!(directory["stores"].as_array().unwrap().len(), feed.stores.iter().filter(|store| !store.deleted).count());
        for entity in directory["facilities"].as_array().unwrap().iter().chain(directory["stores"].as_array().unwrap()) {
            for language in ["ja", "en"] {
                assert!(!entity["name"][language].as_str().unwrap().is_empty(), "{entity}");
            }
            assert!(
                !entity["categories"].as_array().unwrap().is_empty() || entity["outside_station"] == true || entity["id"].as_str().unwrap().starts_with("SHP"),
                "{entity}"
            );
            assert!(["unpaid", "paid", "gate", "unknown"].contains(&entity["fare_area"].as_str().unwrap()));
        }
        for category in directory["categories"].as_array().unwrap() {
            assert!(!category["name"]["ja"].as_str().unwrap().is_empty() && !category["name"]["en"].as_str().unwrap().is_empty());
        }
        assert_eq!(directory["source"]["stale"], false);
    }

    let directory = h.get("/cdn/stations/sakuramachi-central/directory.json").await.json();
    let (facilities, stores) = (&directory["facilities"], &directory["stores"]);
    assert_eq!(directory["name"], serde_json::json!({ "ja": "桜町中央", "en": "Sakuramachi Central" }));

    // Markup in a label never reaches a client.
    assert_eq!(find(facilities, "id", "FAC-9004")["name"], serde_json::json!({ "ja": "北口 ベビー休憩室", "en": "North Exit Baby Care Room" }));
    // A record the upstream marks deleted is gone.
    assert!(!stores.as_array().unwrap().iter().any(|store| store["id"] == "SHP-9004"));
    // A place outside the station keeps its own coordinate and gets no indoor frame.
    let gallery = find(stores, "id", "SHP-9003");
    assert_eq!((&gallery["outside_station"], &gallery["placement"], &gallery["level_id"]), (&Value::Bool(true), &Value::from("external"), &Value::Null));
    assert!(gallery["position"]["lon"].is_f64() && gallery["position"]["east_m"].is_null());

    // Floors are package level ids, fare flags are words, hours are structured.
    let cafe = stores.as_array().unwrap().iter().find(|store| store["name"]["en"] == "Cafe Midori").expect("the cafe");
    assert_eq!((&cafe["level_id"], &cafe["floor"], &cafe["fare_area"]), (&Value::from("level-2f"), &Value::from("2F"), &Value::from("unpaid")));
    assert_eq!(
        cafe["hours"][0],
        serde_json::json!({ "days": ["mon", "tue", "wed", "thu", "fri"], "label": { "ja": "平日", "en": "Weekdays" }, "opens": "07:00", "closes": "22:00", "closes_next_day": false, "all_day": false })
    );
    assert_eq!(cafe["hours"][1]["label"]["en"], "Sat, Sun & Holidays");
    assert!(cafe["website"].as_str().unwrap().starts_with("https://shops.example.invalid/"));
    let platform = facilities.as_array().unwrap().iter().find(|f| f["name"]["en"] == "Platform 1").expect("the platform");
    assert_eq!((&platform["fare_area"], &platform["categories"][0]), (&Value::from("paid"), &Value::from("platform")));
    let gate = facilities.as_array().unwrap().iter().find(|f| f["name"]["en"] == "Central Gate").expect("the gate");
    assert_eq!(gate["fare_area"], "gate");
    let deli = find(stores, "id", "SHP-9001");
    assert_eq!((&deli["fare_area"], &deli["fare_zone_id"]), (&Value::from("paid"), &Value::from("zone-b")));
}

/// The alignment, proven on the output: every record the upstream drew
/// through its skewed floor plan comes out within a metre of where the
/// package has the same place.
#[tokio::test]
async fn aligned_positions_land_within_a_metre_of_the_package() {
    let h = Harness::start().await;
    for (station_id, at_least) in [(SAKURAMACHI_CENTRAL, 15), (AOBA_NORTH, 8)] {
        let directory = h.get(&format!("/cdn/stations/{station_id}/directory.json")).await.json();
        let package = LoadedPackage::from_bytes(Arc::from(h.station(station_id).package.clone()), &OpenOptions::default()).unwrap();
        let mut checked = 0;
        for entity in directory["facilities"].as_array().unwrap().iter().chain(directory["stores"].as_array().unwrap()).filter(|e| e["placement"] == "helmert")
        {
            let (east, north) = (entity["position"]["east_m"].as_f64().unwrap(), entity["position"]["north_m"].as_f64().unwrap());
            // Several POIs can share a name (two restrooms); the nearest one is the same place.
            let nearest = package
                .pois()
                .all()
                .iter()
                .filter(|poi| poi.name.ja() == entity["name"]["ja"].as_str().unwrap())
                .map(|poi| (f64::from(poi.xyz[0]) - east).hypot(f64::from(poi.xyz[1]) - north))
                .fold(f64::INFINITY, f64::min);
            if nearest.is_finite() {
                assert!(nearest < 1.0, "{station_id}: {} is {nearest:.2} m from its place in the package", entity["name"]["en"]);
                checked += 1;
            }
        }
        assert!(checked >= at_least, "{station_id}: only {checked} records were checked");

        // Without the transform the same records are metres out: the test bites.
        let station = h.station(station_id);
        assert!(station.drawing.tx_m.hypot(station.drawing.ty_m) > 3.0);
    }
}

#[tokio::test]
async fn publishing_is_idempotent_and_audited() {
    let h = Harness::start().await;
    let before = h.get("/cdn/stations/aoba-north/directory.json").await;
    let report = h.admin("POST", "/stations/aoba-north/publish", None).await;
    assert_eq!(report.status, 200, "{}", report.text());
    let report = report.json();
    assert_eq!(report["publication"]["upstream_stale"], false);
    assert_eq!(report["catalog"]["signature_valid"], true);
    assert_eq!(report["catalog"]["station_count"], 2);
    // Same inputs at the same instant: byte-identical output.
    assert_eq!(h.get("/cdn/stations/aoba-north/directory.json").await.body, before.body);

    let audit = h.audit("?station_id=aoba-north&action=publish").await;
    assert_eq!(audit.len(), 2);
    assert_eq!((&audit[0]["action"], &audit[0]["actor"]), (&Value::from("publish.succeeded"), &Value::from("mika")));
    assert_eq!(audit[0]["detail"]["upstream"], "live");
    assert!(audit[0]["detail"]["rms_mm"].as_i64().unwrap() < 1_000);
}
