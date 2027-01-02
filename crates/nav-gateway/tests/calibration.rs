//! A platform calibration from upload to phone: checked against the package it
//! names, reviewed, signed, promised by the world index, corrected and taken
//! back. The package is the testkit's; the railway and its trains are invented.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{
    find, provider, FaultyStore, Harness, Options, Reply, TempDb, AOBA_NORTH, PATIENT, SAKURAMACHI_CENTRAL, SECOND_TOKEN, SENTINEL_API_USER_ID, TOKEN,
};
use knz_core::package::{LoadedPackage, OpenOptions};
use knz_core::testkit::{demo_station, DemoOptions};
use knz_transit::calibration::{validate, OpenPackage};
use knz_transit::{CalibrationDoc, DataMode};
use nav_gateway::artifacts::world_index::{self, WorldConfig};
use nav_gateway::config::PipelineConfig;
use nav_gateway::demo;
use nav_gateway::repo::{MemoryRepository, Repository, SqliteRepository};
use nav_gateway::sha256_hex;
use nav_gateway::signing::{verify_catalog, verify_in, CatalogSigner, SigningDomain, VerifyError};
use nav_gateway::store::{ArtifactKey, LocalFsStore, SnapshotStore};
use nav_gateway::upstream::{UpstreamData, UpstreamError, UpstreamOperation, UpstreamProvider};
use serde_json::{json, Value};
use tokio::sync::Notify;

const INDEX: &str = "/cdn/world/index.json";
const CATALOG: &str = "/cdn/catalog.json";

fn package_sha(h: &Harness) -> String {
    sha256_hex(&h.station(SAKURAMACHI_CENTRAL).package)
}

fn cdn(package_sha256: &str) -> String {
    format!("/cdn/transit/calibration/{package_sha256}.json")
}

/// Four 20 m cars along the 80 m concourse of 2F, whose nodes 200 to 204 stand every 20 m.
fn calibration(package_sha256: &str, seq: u64) -> Value {
    json!({
        "schema": "transit-calibration.v1", "station_id": SAKURAMACHI_CENTRAL, "package_sha256": package_sha256, "calibration_seq": seq,
        "faces": [{
            "face_id": "2f-1", "level_id": "level-2f", "platform_number": "1",
            "railway": "odpt.Railway:Toei.Paper", "station": "odpt.Station:Toei.Paper.A", "rail_directions": ["odpt.RailDirection:Toei.Sunward"],
            "axis_mm": [[0, 0, 5000], [80000, 0, 5000]], "track_mm": [[-20000, 3000, 5000], [100000, 3000, 5000]],
            "formations": [{
                "formation_id": "paper-4", "cars": 4, "car_pitch_mm": 20000, "nose_s_mm": 80000, "travel_sign": 1,
                "numbers_front_to_back": [4, 3, 2, 1], "wheelchair_k": [1], "stop_evidence": "field_survey", "numbering_evidence": "operator_diagram" }],
            "access": [
                { "node_id": 201, "s_mm": 20000, "clear_mm": [0, 40000] },
                { "node_id": 203, "s_mm": 60000, "clear_mm": [40000, 80000] }]
        }]
    })
}

fn with(mut document: Value, changes: &[(&str, Value)]) -> Value {
    for (path, value) in changes {
        *document.pointer_mut(path).unwrap_or_else(|| panic!("{path}")) = value.clone();
    }
    document
}

fn calibrations(station_id: &str) -> String {
    format!("/stations/{station_id}/calibrations")
}

async fn upload(h: &Harness, document: &Value) -> Reply {
    h.admin("POST", &calibrations(SAKURAMACHI_CENTRAL), Some(document.clone())).await
}

async fn change(h: &Harness, package_sha256: &str, seq: u64, operation: &str) -> Reply {
    h.admin("POST", &format!("{}/{package_sha256}/{seq}/{operation}", calibrations(SAKURAMACHI_CENTRAL)), None).await
}

fn ok(reply: Reply) -> Value {
    assert_eq!(reply.status, 200, "{}", reply.text());
    reply.json()
}

fn refused(reply: &Reply) -> (u16, String) {
    (reply.status, reply.error_code())
}

async fn upload_and_publish(h: &Harness, document: &Value) -> Value {
    ok(upload(h, document).await);
    ok(change(h, document["package_sha256"].as_str().unwrap(), document["calibration_seq"].as_u64().unwrap(), "publish").await)
}

/// Every calibration on record, newest first.
async fn statuses(h: &Harness) -> Vec<(u64, String)> {
    let listed = ok(h.admin("GET", &calibrations(SAKURAMACHI_CENTRAL), None).await);
    let rows = listed["calibrations"].as_array().unwrap();
    rows.iter().map(|c| (c["calibration_seq"].as_u64().unwrap(), c["status"].as_str().unwrap().to_owned())).collect()
}

/// Whether the map promises car advice. Panics unless the catalog and the index are one release.
async fn car_advice(h: &Harness, station_id: &str) -> bool {
    let index = world_index::verify(&h.get(INDEX).await.body, &h.trusted, None).unwrap();
    let catalog = verify_catalog(&h.get(CATALOG).await.body, &h.trusted).unwrap();
    assert_eq!(catalog["generated_at"], index.catalog_generated_at.as_str());
    index.stations.iter().find(|station| station.station_id == station_id).expect("on the map").car_advice
}

/// The served document, checked as a phone with `package` open does.
async fn served(h: &Harness, package: &[u8]) -> CalibrationDoc {
    let sha256 = sha256_hex(package);
    let reply = h.get(&cdn(&sha256)).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let document = serde_json::to_vec(&verify_in(SigningDomain::Transit, &reply.body, &h.trusted).unwrap()).unwrap();
    let doc = CalibrationDoc::parse(&document).unwrap();
    let package = LoadedPackage::from_slice(package, &OpenOptions::default()).unwrap();
    let valid = validate(doc.clone(), OpenPackage { package: &package, sha256: &sha256 }, DataMode::Production).unwrap();
    assert!(valid.rejected.is_empty() && !valid.faces.is_empty(), "{:?}", valid.rejected);
    doc
}

/// Another export of the same station.
fn new_export() -> Vec<u8> {
    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.manifest["station_id"] = json!(SAKURAMACHI_CENTRAL);
    fixture.build()
}

async fn upload_station(h: &Harness, package: Vec<u8>) {
    let bearer = format!("Bearer {TOKEN}");
    let path = format!("/api/admin/stations/{SAKURAMACHI_CENTRAL}/package");
    ok(h.request("PUT", &path, &[("authorization", &bearer)], Some(("application/octet-stream", package))).await);
}

async fn publish_station(h: &Harness, package: Vec<u8>) {
    upload_station(h, package).await;
    ok(h.admin("POST", &format!("/stations/{SAKURAMACHI_CENTRAL}/publish"), None).await);
}

#[tokio::test]
async fn a_calibration_goes_from_upload_through_review_to_phones() {
    let h = Harness::start().await;
    let sha256 = package_sha(&h);
    let document = calibration(&sha256, 1);
    assert_eq!(h.get(&cdn(&sha256)).await.status, 404);
    let index_before = h.get(INDEX).await.body;

    let staged = ok(upload(&h, &document).await);
    assert_eq!((&staged["calibration"]["status"], &staged["calibration"]["uploaded_by"]), (&json!("staged"), &json!("mika")));
    assert_eq!(
        (&staged["summary"]["tier"], &staged["summary"]["car_advice"], &staged["summary"]["warnings"]),
        (&json!("calibrated_fused"), &json!(true), &json!([]))
    );
    let formation = json!({ "formation_id": "paper-4", "cars": 4, "tier": "calibrated_fused", "reachable_cars": 4 });
    assert_eq!((&staged["summary"]["faces"][0]["face_id"], &staged["summary"]["faces"][0]["formations"]), (&json!("2f-1"), &json!([formation])));

    // Nothing is public before the review.
    assert_eq!((h.get(&cdn(&sha256)).await.status, h.get(INDEX).await.body), (404, index_before));
    let listed = ok(h.admin("GET", &calibrations(SAKURAMACHI_CENTRAL), None).await);
    assert_eq!(listed["calibrations"], json!([staged["calibration"]]));
    let review = ok(h.admin_as(SECOND_TOKEN, "GET", &format!("{}/{sha256}/1", calibrations(SAKURAMACHI_CENTRAL)), None).await);
    assert_eq!(review, staged);
    assert_eq!(review["document"], document);

    h.clock.advance_ms(60_000);
    let publish = format!("{}/{sha256}/1/publish", calibrations(SAKURAMACHI_CENTRAL));
    let report = ok(h.admin_as(SECOND_TOKEN, "POST", &publish, None).await);
    assert_eq!((&report["calibration"]["status"], &report["calibration"]["published_by"]), (&json!("published"), &json!("ken")));
    assert_eq!((&report["car_advice"], &report["catalog"]["signature_valid"]), (&json!(true), &json!(true)));
    assert!(car_advice(&h, SAKURAMACHI_CENTRAL).await && !car_advice(&h, AOBA_NORTH).await);

    let reply = h.get(&cdn(&sha256)).await;
    assert_eq!((reply.status, reply.header("cache-control")), (200, "public, max-age=300, must-revalidate"));
    assert_eq!((reply.header("etag"), reply.header("content-type")), (&*format!("\"{}\"", sha256_hex(&reply.body)), "application/json; charset=utf-8"));
    assert_eq!(h.request("GET", &cdn(&sha256), &[("if-none-match", reply.header("etag"))], None).await.status, 304);
    assert_eq!(reply.json().as_object().unwrap().keys().collect::<Vec<_>>(), ["signature", "transit"]);
    let signed = verify_in(SigningDomain::Transit, &reply.body, &h.trusted).unwrap();
    assert_eq!(signed, document);
    let schema: Value = serde_json::from_str(include_str!("../../../schemas/transit-calibration.v1.schema.json")).unwrap();
    assert!(jsonschema::validator_for(&schema).unwrap().is_valid(&signed));
    assert_eq!(served(&h, &h.station(SAKURAMACHI_CENTRAL).package).await.calibration_seq, 1);

    // Good in its own domain only, and only as it was signed.
    assert_eq!(verify_in(SigningDomain::World, &reply.body, &h.trusted), Err(VerifyError::Malformed));
    let moved = with(reply.json(), &[("/transit/faces/0/formations/0/nose_s_mm", json!(79_999))]);
    assert_eq!(verify_in(SigningDomain::Transit, &serde_json::to_vec(&moved).unwrap(), &h.trusted), Err(VerifyError::BadSignature));

    let trail = h.audit("?action=calibration").await;
    assert_eq!(
        trail.iter().map(|e| (e["action"].as_str().unwrap(), e["actor"].as_str().unwrap())).collect::<Vec<_>>(),
        [("calibration.published", "ken"), ("calibration.uploaded", "mika")]
    );
    assert_eq!(trail[0]["detail"], json!({ "package_sha256": sha256, "calibration_seq": 1, "tier": "calibrated_fused", "car_advice": true }));
    assert_eq!(trail[0]["station_id"], SAKURAMACHI_CENTRAL);
    assert_eq!(ok(h.admin("GET", "/audit", None).await)["chain_intact"], true);

    // Another station's releases keep the promise.
    ok(h.admin("POST", &format!("/stations/{AOBA_NORTH}/withdraw"), None).await);
    assert!(car_advice(&h, SAKURAMACHI_CENTRAL).await);
}

#[tokio::test]
async fn a_new_package_has_no_car_advice_until_it_is_calibrated_itself() {
    let h = Harness::start().await;
    let (old, new) = (h.station(SAKURAMACHI_CENTRAL).package.clone(), new_export());
    let (old_sha, new_sha) = (sha256_hex(&old), sha256_hex(&new));
    upload_and_publish(&h, &calibration(&old_sha, 7)).await;
    assert!(car_advice(&h, SAKURAMACHI_CENTRAL).await);

    publish_station(&h, new.clone()).await;
    assert!(!car_advice(&h, SAKURAMACHI_CENTRAL).await, "the calibration is for other bytes");
    assert_eq!(served(&h, &old).await.calibration_seq, 7, "phones that still have the old package open keep it");
    assert_eq!(h.get(&cdn(&new_sha)).await.status, 404);

    // Its own calibration counts from wherever it likes.
    assert_eq!(upload_and_publish(&h, &calibration(&new_sha, 1)).await["car_advice"], true);
    assert!(car_advice(&h, SAKURAMACHI_CENTRAL).await);
    // The old package's can be taken back without touching that.
    assert_eq!(ok(change(&h, &old_sha, 7, "withdraw").await)["car_advice"], true);
    assert_eq!((h.get(&cdn(&old_sha)).await.status, h.get(&cdn(&new_sha)).await.status), (404, 200));
    assert!(car_advice(&h, SAKURAMACHI_CENTRAL).await);

    // Back to the old export, whose calibration is gone.
    publish_station(&h, old).await;
    assert!(!car_advice(&h, SAKURAMACHI_CENTRAL).await);
}

#[tokio::test]
async fn a_calibration_published_ahead_of_its_package_waits_for_it() {
    let h = Harness::start().await;
    let (new, bearer) = (new_export(), format!("Bearer {TOKEN}"));
    let path = format!("/api/admin/stations/{SAKURAMACHI_CENTRAL}/package");
    ok(h.request("PUT", &path, &[("authorization", &bearer)], Some(("application/octet-stream", new.clone()))).await);
    let report = upload_and_publish(&h, &calibration(&sha256_hex(&new), 1)).await;
    assert_eq!(report["car_advice"], false);
    assert!(!car_advice(&h, SAKURAMACHI_CENTRAL).await, "clients still open the package without one");
    assert_eq!(served(&h, &new).await.calibration_seq, 1);
    ok(h.admin("POST", &format!("/stations/{SAKURAMACHI_CENTRAL}/publish"), None).await);
    assert!(car_advice(&h, SAKURAMACHI_CENTRAL).await);
}

#[tokio::test]
async fn a_withdrawn_calibration_leaves_no_file_and_no_promise() {
    let db = TempDb::new("calibration-withdrawn");
    let repos: [Arc<dyn Repository>; 2] = [Arc::new(MemoryRepository::new()), Arc::new(SqliteRepository::open(&db.0).unwrap())];
    for repo in repos {
        let h = Harness::start_with(Options { repo, ..Options::default() }).await;
        let sha256 = package_sha(&h);
        ok(upload(&h, &calibration(&sha256, 1)).await);
        assert_eq!(refused(&change(&h, &sha256, 1, "withdraw").await), (409, "calibration_not_published".into()), "only staged");
        ok(change(&h, &sha256, 1, "publish").await);

        h.clock.advance_ms(60_000);
        let report = ok(change(&h, &sha256, 1, "withdraw").await);
        assert_eq!(
            (&report["calibration"]["status"], &report["calibration"]["withdrawn_by"], &report["car_advice"]),
            (&json!("withdrawn"), &json!("mika"), &json!(false))
        );
        assert_eq!(h.get(&cdn(&sha256)).await.status, 404);
        assert!(!car_advice(&h, SAKURAMACHI_CENTRAL).await);
        assert_eq!(h.audit("?action=calibration.withdrawn").await.len(), 1);
        assert_eq!(refused(&change(&h, &sha256, 1, "withdraw").await), (409, "calibration_not_published".into()));
        // No later release brings it back.
        ok(h.admin("POST", &format!("/stations/{SAKURAMACHI_CENTRAL}/publish"), None).await);
        assert_eq!((h.get(&cdn(&sha256)).await.status, car_advice(&h, SAKURAMACHI_CENTRAL).await), (404, false));
        // Taken back by mistake: the same document may return.
        ok(change(&h, &sha256, 1, "publish").await);
        assert_eq!((h.get(&cdn(&sha256)).await.status, car_advice(&h, SAKURAMACHI_CENTRAL).await), (200, true));
    }
}

#[tokio::test]
async fn a_lost_package_does_not_keep_its_calibration_public() {
    let h = Harness::start_with(Options { signer: signer(), ..Options::default() }).await;
    let sha256 = package_sha(&h);
    upload_and_publish(&h, &calibration(&sha256, 1)).await;
    h.store.remove(&ArtifactKey::package(&sha256).unwrap()).await.unwrap();
    // A restart, so the package is not open either.
    let h = Harness::start_with(Options { repo: h.repo.clone(), store: h.store.clone(), signer: signer(), roll_out: false, ..Options::default() }).await;
    assert_eq!(refused(&change(&h, &sha256, 1, "publish").await), (422, "unknown_package".into()));
    assert_eq!(ok(change(&h, &sha256, 1, "withdraw").await)["car_advice"], false);
    assert_eq!(h.get(&cdn(&sha256)).await.status, 404);
}

#[tokio::test]
async fn a_survey_correction_replaces_the_calibration_and_never_goes_back() {
    let db = TempDb::new("calibration-seq");
    let repos: [Arc<dyn Repository>; 2] = [Arc::new(MemoryRepository::new()), Arc::new(SqliteRepository::open(&db.0).unwrap())];
    for repo in repos {
        let h = Harness::start_with(Options { repo, ..Options::default() }).await;
        let (sha256, package) = (package_sha(&h), h.station(SAKURAMACHI_CENTRAL).package.clone());
        upload_and_publish(&h, &calibration(&sha256, 1)).await;
        let first = h.get(&cdn(&sha256)).await;

        let corrected = with(calibration(&sha256, 2), &[("/faces/0/formations/0/nose_s_mm", json!(79_000))]);
        ok(upload(&h, &corrected).await);
        assert_eq!(served(&h, &package).await.calibration_seq, 1, "until the correction is reviewed");
        ok(change(&h, &sha256, 2, "publish").await);
        let now = served(&h, &package).await;
        assert_eq!((now.calibration_seq, now.faces[0].formations[0].nose_s_mm), (2, Some(79_000)));
        assert_ne!(h.get(&cdn(&sha256)).await.header("etag"), first.header("etag"));
        assert!(car_advice(&h, SAKURAMACHI_CENTRAL).await);

        for seq in [0, 1, 2] {
            assert_eq!(refused(&upload(&h, &calibration(&sha256, seq)).await), (409, "calibration_stale".into()), "{seq}");
        }
        assert_eq!(refused(&change(&h, &sha256, 1, "publish").await), (409, "calibration_stale".into()));
        assert_eq!(served(&h, &package).await.calibration_seq, 2);
        assert_eq!(statuses(&h).await, [(2, "published".to_owned()), (1, "superseded".to_owned())]);

        // Withdrawing the correction does not open the way back either.
        ok(change(&h, &sha256, 2, "withdraw").await);
        assert_eq!(refused(&change(&h, &sha256, 1, "publish").await), (409, "calibration_stale".into()));
        assert_eq!(h.audit("?action=calibration.refused").await[0]["detail"], json!({ "operation": "publish", "code": "calibration_stale" }));
        upload_and_publish(&h, &calibration(&sha256, 3)).await;
        assert_eq!(served(&h, &package).await.calibration_seq, 3);
    }
}

#[tokio::test]
async fn a_lost_repository_does_not_take_phones_back() {
    let h = Harness::start_with(Options { signer: signer(), ..Options::default() }).await;
    let sha256 = package_sha(&h);
    let document = calibration(&sha256, 5);
    upload_and_publish(&h, &document).await;
    let fresh = Harness::start_with(Options { store: h.store.clone(), signer: signer(), ..Options::default() }).await;
    for behind in [calibration(&sha256, 4), document.clone(), with(document.clone(), &[("/faces/0/formations/0/nose_s_mm", json!(79_000))])] {
        assert_eq!(refused(&upload(&fresh, &behind).await), (409, "calibration_stale".into()));
    }
    // What was public stays so, and is on record again.
    assert!(car_advice(&fresh, SAKURAMACHI_CENTRAL).await);
    assert_eq!(statuses(&fresh).await, [(5, "published".to_owned())]);
    assert_eq!(fresh.audit("?action=calibration.restored").await.len(), 1);
    ok(change(&fresh, &sha256, 5, "withdraw").await);
    assert_eq!(fresh.get(&cdn(&sha256)).await.status, 404);
}

#[tokio::test]
async fn every_load_time_check_refuses_the_upload() {
    let h = Harness::start().await;
    let sha256 = package_sha(&h);
    let good = || calibration(&sha256, 1);
    let before = (h.get(INDEX).await.body, h.get(CATALOG).await.body);
    const AXIS: &str = "/faces/0/axis_mm";
    const NODE: &str = "/faces/0/access/0/node_id";
    const S: &str = "/faces/0/access/0/s_mm";
    const NUMBERS: &str = "/faces/0/formations/0/numbers_front_to_back";
    const WHEELCHAIR: &str = "/faces/0/formations/0/wheelchair_k";
    const NOSE: &str = "/faces/0/formations/0/nose_s_mm";

    // 1: the package and the station.
    let aoba = sha256_hex(&h.station(AOBA_NORTH).package);
    for (document, code) in [
        (calibration(&"ab".repeat(32), 1), "unknown_package"),
        (calibration(&aoba, 1), "calibration_refused"),
        (with(good(), &[("/station_id", json!(AOBA_NORTH))]), "calibration_refused"),
        (with(good(), &[("/station_id", json!(AOBA_NORTH)), ("/package_sha256", json!(aoba))]), "calibration_refused"),
    ] {
        assert_eq!(refused(&upload(&h, &document).await), (422, code.into()), "{document}");
    }
    assert_eq!(refused(&h.admin("POST", &calibrations("no-such-station"), Some(good())).await), (404, "unknown_station".into()));

    // 2 to 6, and synthetic evidence in production: the face and the fault are named.
    let node = |id: u32| json!(id);
    for (changes, fault, at) in [
        (vec![(NODE, node(99_999))], "missing_node", json!({ "node_id": 99_999 })),
        (vec![(NODE, node(101))], "wrong_level", json!({ "node_id": 101 })),
        (vec![("/faces/0/level_id", json!("level-9f"))], "unknown_level", json!({})),
        (vec![(S, json!(23_001))], "off_axis", json!({ "node_id": 201 })),
        (vec![(NODE, node(211))], "unsafe_waiting_node", json!({ "node_id": 211 })),
        (vec![(NODE, node(240))], "unsafe_waiting_node", json!({ "node_id": 240 })),
        (vec![(NODE, node(220))], "unsafe_waiting_node", json!({ "node_id": 220 })),
        // Around the corner and through the gate, from the free concourse to the paid platform.
        (
            vec![
                (AXIS, json!([[0, 0, 5000], [40000, 0, 5000], [40000, -20000, 5000], [80000, -20000, 5000]])),
                ("/faces/0/access/1", json!({ "node_id": 241, "s_mm": 60000, "clear_mm": [40000, 80000] })),
            ],
            "mixed_fare_zones",
            json!({}),
        ),
        (vec![(NUMBERS, json!([4, 3, 2, 2]))], "bad_numbers", json!({ "formation_id": "paper-4" })),
        (vec![(NUMBERS, json!([3, 2, 1]))], "bad_numbers", json!({ "formation_id": "paper-4" })),
        (vec![(WHEELCHAIR, json!([4]))], "bad_wheelchair_cars", json!({ "formation_id": "paper-4" })),
        (vec![(NOSE, json!(90_001))], "car_off_axis", json!({ "formation_id": "paper-4", "k": 0 })),
        (vec![(NOSE, json!(69_999))], "car_off_axis", json!({ "formation_id": "paper-4", "k": 3 })),
        (vec![("/faces/0/formations/0/stop_evidence", json!("synthetic"))], "synthetic_evidence", json!({})),
        (vec![("/faces/0/formations/0/numbering_evidence", json!("synthetic"))], "synthetic_evidence", json!({})),
        (vec![("/faces/0/railway", json!("odpt.Railway:Synthetic.Demo"))], "synthetic_evidence", json!({})),
    ] {
        let reply = upload(&h, &with(good(), &changes)).await;
        assert_eq!(refused(&reply), (422, "calibration_refused".into()), "{changes:?}");
        let mut expected = at;
        expected["face_id"] = json!("2f-1");
        expected["fault"] = json!(fault);
        assert_eq!(reply.json()["error"]["detail"]["rejected"], json!([expected]), "{changes:?}");
    }
    // One bad face among good ones is enough.
    let mut twice = good();
    let face = twice["faces"][0].clone();
    twice["faces"].as_array_mut().unwrap().push(face);
    assert_eq!(upload(&h, &twice).await.json()["error"]["detail"]["rejected"][0]["fault"], "duplicate_face");

    // The format: integers only, every field, no other field, and no number a browser would round.
    for (path, bad) in [
        (S, json!(20_000.5)),
        (S, json!(20_000.0)),
        ("/calibration_seq", json!(1.0)),
        ("/calibration_seq", json!(-1)),
        ("/calibration_seq", json!(9_007_199_254_740_992_u64)),
        ("/schema", json!("transit-calibration.v2")),
        ("/package_sha256", json!(sha256.to_uppercase())),
        ("/faces/0/platform_number", json!("")),
        ("/faces/0/rail_directions", json!(["odpt.RailDirection:Toei.Sunward", "odpt.RailDirection:Toei.Sunward"])),
        ("/faces/0/formations/0", json!({ "formation_id": "paper-4" })),
    ] {
        assert_eq!(refused(&upload(&h, &with(good(), &[(path, bad.clone())])).await), (422, "calibration_refused".into()), "{path}: {bad}");
    }
    let mut extra = good();
    extra["note"] = json!("hello");
    assert_eq!(refused(&upload(&h, &extra).await), (422, "calibration_refused".into()));
    let bearer = format!("Bearer {TOKEN}");
    let text = good().to_string();
    for raw in [text.replace("\"s_mm\":20000", "\"s_mm\":2e4"), text.replacen('{', "{\"calibration_seq\":9,", 1), format!("{text}{text}"), String::new()] {
        let path = format!("/api/admin{}", calibrations(SAKURAMACHI_CENTRAL));
        let reply = h.request("POST", &path, &[("authorization", &bearer)], Some(("application/json", raw.clone().into_bytes()))).await;
        assert_eq!(refused(&reply), (422, "calibration_refused".into()), "{raw}");
    }

    // None of it was kept or shown, and each refusal is on record.
    assert_eq!(ok(h.admin("GET", &calibrations(SAKURAMACHI_CENTRAL), None).await)["calibrations"], json!([]));
    assert_eq!((h.get(INDEX).await.body, h.get(CATALOG).await.body), before);
    assert_eq!(h.audit("?action=calibration.uploaded").await.len(), 0);
    assert_eq!(h.audit("?action=calibration.refused").await.len(), 4 + 16 + 1 + 10 + 1 + 4);
    // Right at every limit it is accepted.
    let edge = with(good(), &[(S, json!(23_000)), (NOSE, json!(90_000)), (WHEELCHAIR, json!([3])), ("/calibration_seq", json!(9_007_199_254_740_991_u64))]);
    ok(upload(&h, &edge).await);
}

#[tokio::test]
async fn the_review_says_how_sure_the_advice_is() {
    let h = Harness::start().await;
    let sha256 = package_sha(&h);
    const FORMATION: &str = "/faces/0/formations/0";
    let at = |field: &str| format!("{FORMATION}/{field}");
    let (nose, numbers, stop, numbering, wheelchair) =
        (at("nose_s_mm"), at("numbers_front_to_back"), at("stop_evidence"), at("numbering_evidence"), at("wheelchair_k"));
    for (seq, (changes, tier, warning)) in (1..).zip([
        (vec![(&*numbers, json!(null)), (&*numbering, json!("unknown"))], "geometric_only", "counted from the front"),
        (vec![(&*stop, json!("geometry_only"))], "geometric_only", "counted from the front"),
        (vec![(&*wheelchair, json!(null))], "calibrated_fused", "wheelchair spaces are not known"),
        (vec![("/faces/0/access/0/clear_mm", json!([20_000, 20_000]))], "calibrated_fused", "reach 2 of 4 cars"),
        (vec![(&*nose, json!(null)), (&*stop, json!("unknown"))], "uncalibrated", "stop position is not known"),
        (vec![("/faces/0/access", json!([]))], "uncalibrated", "no access point reaches any car"),
        (vec![("/faces/0/rail_directions", json!([]))], "uncalibrated", "no rail direction"),
        (vec![("/faces/0/formations", json!([]))], "uncalibrated", "no formation"),
        (vec![("/faces", json!([]))], "uncalibrated", "no faces"),
    ]) {
        let document = with(calibration(&sha256, seq), &changes);
        let summary = ok(upload(&h, &document).await)["summary"].clone();
        let advice = tier != "uncalibrated";
        assert_eq!((&summary["tier"], &summary["car_advice"]), (&json!(tier), &json!(advice)), "{changes:?}");
        assert!(summary["warnings"].to_string().contains(warning), "{summary}");
        // The world index promises as much as the review did, and no more.
        assert_eq!(ok(change(&h, &sha256, seq, "publish").await)["car_advice"], advice, "{changes:?}");
        assert_eq!(car_advice(&h, SAKURAMACHI_CENTRAL).await, advice, "{changes:?}");
    }

    // Two faces that claim the same trains leave clients without either.
    let mut both = calibration(&sha256, 20);
    let mut other = both["faces"][0].clone();
    other["face_id"] = json!("2f-2");
    both["faces"].as_array_mut().unwrap().push(other);
    let summary = ok(upload(&h, &both).await)["summary"].clone();
    assert_eq!((&summary["tier"], &summary["car_advice"]), (&json!("uncalibrated"), &json!(false)), "{summary}");
    assert!(summary["warnings"].to_string().contains("another face serves"), "{summary}");
}

#[tokio::test]
async fn synthetic_evidence_stays_in_a_demo() {
    let demo = PipelineConfig { data_mode: DataMode::Demo, ..PipelineConfig::default() };
    let h = Harness::start_with(Options { config: demo, signer: signer(), ..Options::default() }).await;
    let sha256 = package_sha(&h);
    let synthetic = with(calibration(&sha256, 1), &[("/faces/0/formations/0/stop_evidence", json!("synthetic"))]);
    assert_eq!(upload_and_publish(&h, &synthetic).await["car_advice"], true);

    assert_eq!(h.get(&cdn(&sha256)).await.status, 200);

    // The same database, store and key in production: not served for a moment,
    // and gone from the store and the map at the first look.
    let options = || Options { repo: h.repo.clone(), store: h.store.clone(), signer: signer(), roll_out: false, ..Options::default() };
    let production = Harness::start_with(options()).await;
    assert_eq!(production.get(&cdn(&sha256)).await.status, 404);
    let etag_free = production.request("GET", &cdn(&sha256), &[("if-none-match", "*")], None).await;
    assert_eq!(etag_free.status, 404);
    production.gateway.finish_release().await;
    assert!(!car_advice(&production, SAKURAMACHI_CENTRAL).await);
    assert!(h.store.get(&ArtifactKey::transit_calibration(&sha256).unwrap()).await.unwrap().is_none(), "a CDN that copies the store has none either");
    assert_eq!(refused(&change(&production, &sha256, 1, "publish").await), (422, "calibration_refused".into()));
    ok(production.admin("POST", &format!("/stations/{SAKURAMACHI_CENTRAL}/publish"), None).await);
    assert_eq!((production.get(&cdn(&sha256)).await.status, car_advice(&production, SAKURAMACHI_CENTRAL).await), (404, false));
    // Once seen, it is left alone.
    let settled = production.get(CATALOG).await.body;
    production.clock.advance_ms(60_000);
    production.gateway.refresh_all().await;
    assert_eq!(production.get(CATALOG).await.body, settled);
    // A real survey takes its place.
    upload_and_publish(&production, &calibration(&sha256, 2)).await;
    assert_eq!((production.get(&cdn(&sha256)).await.status, car_advice(&production, SAKURAMACHI_CENTRAL).await), (200, true));
}

/// What clients and operators can see of a calibration's release.
async fn everything(h: &Harness) -> impl PartialEq + std::fmt::Debug {
    let mut files = Vec::new();
    for path in [CATALOG, INDEX, &cdn(&package_sha(h))] {
        let reply = h.get(path).await;
        files.push((reply.status, reply.text()));
    }
    (files, h.repo.calibrations(SAKURAMACHI_CENTRAL).await.unwrap(), h.audit("").await)
}

#[tokio::test]
async fn a_failed_write_or_audit_entry_changes_nothing() {
    let (db, store) = (TempDb::new("calibration-atomic"), Arc::new(FaultyStore::default()));
    let h = Harness::start_with(Options { repo: Arc::new(SqliteRepository::open(&db.0).unwrap()), store: store.clone(), ..Options::default() }).await;
    let sql = rusqlite::Connection::open(&db.0).unwrap();
    let sha256 = package_sha(&h);
    let (file, record) = (format!("transit/calibration/{sha256}.json"), format!("private/calibration/{sha256}.json"));

    let break_audit = || sql.execute_batch("CREATE TRIGGER broken BEFORE INSERT ON audit_log BEGIN SELECT RAISE(ABORT, 'injected'); END").unwrap();
    let mend_audit = || sql.execute_batch("DROP TRIGGER broken").unwrap();
    let before = everything(&h).await;
    break_audit();
    assert_eq!(upload(&h, &calibration(&sha256, 1)).await.status, 500);
    mend_audit();
    assert_eq!(everything(&h).await, before);
    ok(upload(&h, &calibration(&sha256, 1)).await);

    for (operation, files) in
        [("publish", vec![&*record, &file, "world/index.json", "catalog.json"]), ("withdraw", vec![&*record, "world/index.json", "catalog.json"])]
    {
        let before = everything(&h).await;
        for broken in files {
            *store.unwritable.lock().unwrap() = Some(broken.to_owned());
            assert_eq!(change(&h, &sha256, 1, operation).await.status, 500, "{operation}, {broken}");
            *store.unwritable.lock().unwrap() = None;
            assert_eq!(everything(&h).await, before, "{operation}, {broken}");
        }
        break_audit();
        assert_eq!(change(&h, &sha256, 1, operation).await.status, 500, "{operation}");
        mend_audit();
        assert_eq!(everything(&h).await, before, "{operation}: no audit entry, no change");
        ok(change(&h, &sha256, 1, operation).await);
        assert_eq!(car_advice(&h, SAKURAMACHI_CENTRAL).await, operation == "publish");
    }
}

#[tokio::test]
async fn a_release_interrupted_after_it_was_recorded_is_finished_later() {
    for overtaken in [false, true] {
        for stuck in ["private/calibration", "transit/calibration", "world/index.json", "catalog.json"] {
            let store = Arc::new(FaultyStore::default());
            let h = Harness::start_with(Options { store: store.clone(), ..Options::default() }).await;
            let sha256 = package_sha(&h);
            let path = if stuck.ends_with("calibration") { format!("{stuck}/{sha256}.json") } else { stuck.to_owned() };
            ok(upload(&h, &calibration(&sha256, 1)).await);
            for (operation, status) in [("publish", 200), ("withdraw", 404)] {
                h.clock.advance_ms(60_000);
                *store.stuck.lock().unwrap() = Some(path.clone());
                assert_eq!(change(&h, &sha256, 1, operation).await.status, 500, "{operation}, {stuck}");
                *store.stuck.lock().unwrap() = None;
                if overtaken {
                    ok(h.admin("POST", &format!("/stations/{AOBA_NORTH}/publish"), None).await);
                } else {
                    h.gateway.refresh_all().await;
                }
                assert_eq!(h.get(&cdn(&sha256)).await.status, status, "{operation}, {stuck}");
                assert_eq!(car_advice(&h, SAKURAMACHI_CENTRAL).await, operation == "publish", "{operation}, {stuck}");
                // Finished once, and then left alone.
                let settled = h.get(CATALOG).await.body;
                h.clock.advance_ms(60_000);
                h.gateway.refresh_all().await;
                assert_eq!(h.get(CATALOG).await.body, settled);
            }
        }
    }
}

#[tokio::test]
async fn a_restarted_gateway_keeps_its_calibrations() {
    let db = TempDb::new("calibration-restart");
    let open = || Arc::new(SqliteRepository::open(&db.0).unwrap());
    let h = Harness::start_with(Options { repo: open(), signer: signer(), ..Options::default() }).await;
    let sha256 = package_sha(&h);
    upload_and_publish(&h, &calibration(&sha256, 1)).await;
    let store: Arc<dyn SnapshotStore> = h.store.clone();
    drop(h);
    let h = Harness::start_with(Options { repo: open(), store, signer: signer(), roll_out: false, ..Options::default() }).await;
    assert_eq!(refused(&upload(&h, &calibration(&sha256, 1)).await), (409, "calibration_stale".into()));
    ok(h.admin("POST", &format!("/stations/{SAKURAMACHI_CENTRAL}/publish"), None).await);
    assert!(car_advice(&h, SAKURAMACHI_CENTRAL).await);
    assert_eq!(served(&h, &h.station(SAKURAMACHI_CENTRAL).package).await.calibration_seq, 1);
}

#[tokio::test]
async fn paths_that_name_no_calibration_are_not_found() {
    let h = Harness::start().await;
    let sha256 = package_sha(&h);
    ok(upload(&h, &calibration(&sha256, 1)).await);
    let base = calibrations(SAKURAMACHI_CENTRAL);
    for path in [format!("{base}/{sha256}/2"), format!("{base}/{}/1", "ab".repeat(32)), format!("{base}/abc/1"), format!("{base}/{sha256}/{}", u64::MAX)] {
        assert_eq!(refused(&h.admin("GET", &path, None).await), (404, "unknown_calibration".into()), "{path}");
        assert_eq!(refused(&h.admin("POST", &format!("{path}/publish"), None).await), (404, "unknown_calibration".into()), "{path}");
    }
    assert_eq!(refused(&h.admin("GET", &format!("{}/{sha256}/1", calibrations(AOBA_NORTH)), None).await), (404, "unknown_calibration".into()));
    assert_eq!(refused(&h.admin("GET", &calibrations("no-such-station"), None).await), (404, "unknown_station".into()));
    assert_eq!(refused(&h.admin("GET", &format!("{base}/{sha256}/one"), None).await), (400, "invalid_request".into()));
    // Without a token nothing is even looked up.
    for (method, path) in [("POST", base.clone()), ("POST", format!("{base}/{sha256}/1/publish")), ("POST", format!("{base}/{sha256}/1/withdraw"))] {
        let reply = h.request(method, &format!("/api/admin{path}"), &[], Some(("application/json", calibration(&sha256, 2).to_string().into_bytes()))).await;
        assert_eq!(refused(&reply), (401, "unauthorized".into()), "{path}");
    }
    let listed = ok(h.admin("GET", &base, None).await);
    assert_eq!(find(&listed["calibrations"], "package_sha256", &sha256)["status"], "staged");
    assert_eq!(listed["calibrations"].as_array().unwrap().len(), 1);
}

fn signer() -> CatalogSigner {
    CatalogSigner::from_seed_hex(&"5a".repeat(32)).unwrap()
}

/// A data directory and a database, both gone when the test is.
struct Disk {
    data: std::path::PathBuf,
    db: TempDb,
}

impl Disk {
    fn new(name: &str) -> Self {
        let data = std::env::temp_dir().join(format!("nav-gateway-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        Self { data, db: TempDb::new(name) }
    }

    /// As another process would open them.
    fn options(&self) -> Options {
        let (repo, store) = (Arc::new(SqliteRepository::open(&self.db.0).unwrap()), Arc::new(LocalFsStore::new(&self.data)));
        Options { repo, store, signer: signer(), roll_out: false, ..Options::default() }
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.data);
    }
}

#[tokio::test]
async fn a_slow_release_does_not_bring_back_what_another_gateway_replaced() {
    let disk = Disk::new("calibration-two-gateways");
    let slow = Arc::new(FaultyStore::over(Arc::new(LocalFsStore::new(&disk.data))));
    let a = Harness::start_with(Options { store: slow.clone(), roll_out: true, ..disk.options() }).await;
    let b = Harness::start_with(disk.options()).await;
    let (sha256, package) = (package_sha(&a), a.station(SAKURAMACHI_CENTRAL).package.clone());
    upload_and_publish(&a, &calibration(&sha256, 1)).await;
    let publish_station = format!("/stations/{SAKURAMACHI_CENTRAL}/publish");

    // A waits for its upstream while B corrects the survey. B does not wait for A.
    ok(upload(&b, &calibration(&sha256, 2)).await);
    let (late, corrected) = publish_during(&a, change(&b, &sha256, 2, "publish")).await;
    ok(corrected);
    ok(late);
    for h in [&a, &b] {
        assert_eq!(served(h, &package).await.calibration_seq, 2);
        assert!(car_advice(h, SAKURAMACHI_CENTRAL).await);
    }

    // A is putting seq 2 back, which was lost, and is slow to write it. Nobody
    // looks after them: the files have to be right as they are left.
    ok(upload(&b, &calibration(&sha256, 3)).await);
    slow.remove(&ArtifactKey::transit_calibration(&sha256).unwrap()).await.unwrap();
    *slow.delay.lock().unwrap() = Duration::from_millis(150);
    let correct = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        ok(change(&b, &sha256, 3, "publish").await)
    };
    let (published, _) = tokio::join!(a.admin("POST", &publish_station, None), correct);
    ok(published);
    *slow.delay.lock().unwrap() = Duration::ZERO;
    for h in [&a, &b] {
        assert_eq!(served(h, &package).await.calibration_seq, 3);
        assert!(car_advice(h, SAKURAMACHI_CENTRAL).await);
    }

    // Nor does one that goes on from a withdrawn calibration.
    ok(change(&b, &sha256, 3, "withdraw").await);
    ok(a.admin("POST", &publish_station, None).await);
    a.gateway.refresh_all().await;
    assert_eq!((a.get(&cdn(&sha256)).await.status, car_advice(&a, SAKURAMACHI_CENTRAL).await), (404, false));
}

#[tokio::test]
async fn a_restored_backup_does_not_take_phones_back() {
    for withdrawn in [false, true] {
        let disk = Disk::new(if withdrawn { "calibration-backup-withdrawn" } else { "calibration-backup" });
        let h = Harness::start_with(Options { roll_out: true, ..disk.options() }).await;
        let (sha256, package) = (package_sha(&h), h.station(SAKURAMACHI_CENTRAL).package.clone());
        upload_and_publish(&h, &calibration(&sha256, 1)).await;
        let corrected = with(calibration(&sha256, 2), &[("/faces/0/formations/0/nose_s_mm", json!(79_000))]);
        ok(upload(&h, &corrected).await);
        if withdrawn {
            // The backup says it is published, and so it was.
            ok(change(&h, &sha256, 2, "publish").await);
        }
        let backup = TempDb::new(if withdrawn { "calibration-backup-copy-withdrawn" } else { "calibration-backup-copy" });
        rusqlite::Connection::open(&disk.db.0).unwrap().execute("VACUUM INTO ?1", [backup.0.to_str().unwrap()]).unwrap();
        ok(change(&h, &sha256, 2, if withdrawn { "withdraw" } else { "publish" }).await);
        drop(h);

        for first in ["refresh", "station publish", "calibration publish"] {
            let copy = TempDb::new(&format!("calibration-backup-{withdrawn}-{}", first.replace(' ', "-")));
            std::fs::copy(&backup.0, &copy.0).unwrap();
            let h = Harness::start_with(Options { repo: Arc::new(SqliteRepository::open(&copy.0).unwrap()), ..disk.options() }).await;
            match first {
                "refresh" => h.gateway.refresh_all().await,
                "station publish" => drop(ok(h.admin("POST", &format!("/stations/{SAKURAMACHI_CENTRAL}/publish"), None).await)),
                _ => assert_eq!(refused(&change(&h, &sha256, 1, "publish").await), (409, "calibration_stale".into())),
            }
            let status = if withdrawn { "withdrawn" } else { "published" };
            assert_eq!(statuses(&h).await, [(2, status.to_owned()), (1, "superseded".to_owned())], "{first}");
            assert_eq!(h.audit("?action=calibration.restored").await.len(), 1, "{first}");
            h.gateway.refresh_all().await;
            assert_eq!(car_advice(&h, SAKURAMACHI_CENTRAL).await, !withdrawn, "{first}");
            if withdrawn {
                assert_eq!(h.get(&cdn(&sha256)).await.status, 404, "{first}");
            } else {
                assert_eq!(served(&h, &package).await.faces[0].formations[0].nose_s_mm, Some(79_000), "{first}");
            }
            assert_eq!(refused(&change(&h, &sha256, 1, "publish").await), (409, "calibration_stale".into()), "{first}");
            assert_eq!(ok(h.admin("GET", "/audit", None).await)["chain_intact"], true);
        }
    }
}

#[tokio::test]
async fn a_withdrawn_seq_is_spent_even_without_a_database() {
    let disk = Disk::new("calibration-floor");
    let without_database = || Options { repo: Arc::new(MemoryRepository::new()), roll_out: true, ..disk.options() };
    let h = Harness::start_with(without_database()).await;
    let sha256 = package_sha(&h);
    upload_and_publish(&h, &calibration(&sha256, 7)).await;
    ok(change(&h, &sha256, 7, "withdraw").await);
    drop(h);

    let h = Harness::start_with(without_database()).await;
    for seq in [1, 6, 7] {
        assert_eq!(refused(&upload(&h, &calibration(&sha256, seq)).await), (409, "calibration_stale".into()), "{seq}");
    }
    for seq in [1, 6] {
        assert_eq!(refused(&change(&h, &sha256, seq, "publish").await), (409, "calibration_stale".into()), "{seq}");
    }
    assert_eq!((h.get(&cdn(&sha256)).await.status, car_advice(&h, SAKURAMACHI_CENTRAL).await), (404, false));
    upload_and_publish(&h, &calibration(&sha256, 8)).await;
    assert!(car_advice(&h, SAKURAMACHI_CENTRAL).await);

    // The record is the gateway's own.
    let record = ArtifactKey::calibration_record(&sha256).unwrap();
    assert!(h.store.exists(&record).await.unwrap());
    for path in [format!("/cdn/{}", record.path()), format!("/cdn/transit/{}", record.path()), format!("/cdn/transit/calibration/..%2F..%2F{}", record.path())]
    {
        assert_eq!(h.get(&path).await.status, 404, "{path}");
    }
    assert!(h.gateway.public_artifact(&record).await.unwrap().is_none());
}

#[tokio::test]
async fn a_withdrawal_is_finished_although_another_station_lost_its_package() {
    for stuck in ["transit/calibration", "world/index.json"] {
        let db = TempDb::new(&format!("calibration-cleanup-{}", stuck.replace('/', "-")));
        let store = Arc::new(FaultyStore::default());
        let options = || Options { repo: Arc::new(SqliteRepository::open(&db.0).unwrap()), store: store.clone(), signer: signer(), ..Options::default() };
        let h = Harness::start_with(options()).await;
        let sha256 = package_sha(&h);
        upload_and_publish(&h, &calibration(&sha256, 1)).await;
        *store.stuck.lock().unwrap() = Some(if stuck.ends_with("calibration") { format!("{stuck}/{sha256}.json") } else { stuck.to_owned() });
        assert_eq!(change(&h, &sha256, 1, "withdraw").await.status, 500);
        *store.stuck.lock().unwrap() = None;
        store.remove(&ArtifactKey::package(&sha256_hex(&h.station(AOBA_NORTH).package)).unwrap()).await.unwrap();

        let h = Harness::start_with(Options { roll_out: false, ..options() }).await;
        h.gateway.finish_release().await;
        assert_eq!((h.get(&cdn(&sha256)).await.status, car_advice(&h, SAKURAMACHI_CENTRAL).await), (404, false), "{stuck}");
        // Finished once, and then left alone.
        let settled = h.get(CATALOG).await.body;
        h.clock.advance_ms(60_000);
        h.gateway.refresh_all().await;
        assert_eq!(h.get(CATALOG).await.body, settled);
    }
}

#[tokio::test]
async fn a_lost_or_changed_calibration_file_comes_back() {
    let h = Harness::start().await;
    let (sha256, package) = (package_sha(&h), h.station(SAKURAMACHI_CENTRAL).package.clone());
    upload_and_publish(&h, &calibration(&sha256, 1)).await;
    let (file, record) = (ArtifactKey::transit_calibration(&sha256).unwrap(), ArtifactKey::calibration_record(&sha256).unwrap());
    let before = (h.get(&cdn(&sha256)).await.body, h.get(CATALOG).await.body);
    for lost in [&file, &record] {
        h.store.remove(lost).await.unwrap();
        h.gateway.refresh_all().await;
        assert!(h.store.exists(lost).await.unwrap(), "{lost:?}");
    }
    h.store.put(&file, "{}".into()).await.unwrap();
    h.gateway.refresh_all().await;
    assert_eq!(served(&h, &package).await.calibration_seq, 1);
    assert_eq!((h.get(&cdn(&sha256)).await.body, h.get(CATALOG).await.body), before, "the index said so all along");
    assert!(car_advice(&h, SAKURAMACHI_CENTRAL).await);
}

#[tokio::test]
async fn a_package_deleted_from_the_store_is_not_calibrated_from_memory() {
    let h = Harness::start().await;
    let (sha256, package) = (package_sha(&h), h.station(SAKURAMACHI_CENTRAL).package.clone());
    ok(upload(&h, &calibration(&sha256, 1)).await);
    let archive = ArtifactKey::package(&sha256).unwrap();
    h.store.remove(&archive).await.unwrap();
    // The same gateway, which has had the package open all along.
    assert_eq!(refused(&change(&h, &sha256, 1, "publish").await), (422, "unknown_package".into()));
    assert_eq!(refused(&upload(&h, &calibration(&sha256, 2)).await), (422, "unknown_package".into()));
    assert_eq!((h.get(&cdn(&sha256)).await.status, statuses(&h).await), (404, vec![(1, "staged".to_owned())]));
    h.store.put(&archive, package.into()).await.unwrap();
    assert_eq!(ok(change(&h, &sha256, 1, "publish").await)["car_advice"], true);
}

/// `(station, package)` of everything in the catalog. Panics unless the world
/// index belongs to the same release.
async fn listed(h: &Harness) -> Vec<(String, String)> {
    let catalog = verify_catalog(&h.get(CATALOG).await.body, &h.trusted).unwrap();
    let index = world_index::verify(&h.get(INDEX).await.body, &h.trusted, None).unwrap();
    assert_eq!(catalog["generated_at"], index.catalog_generated_at.as_str());
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    catalog["stations"].as_array().unwrap().iter().map(|s| (text(&s["station_id"]), text(&s["package"]["sha256"]))).collect()
}

async fn public_files(h: &Harness) -> Vec<(u16, Vec<u8>)> {
    let mut files = Vec::new();
    for path in [CATALOG, INDEX, "/cdn/stations/sakuramachi-central/directory.json", &cdn(&package_sha(h))] {
        let reply = h.get(path).await;
        files.push((reply.status, reply.body));
    }
    files
}

/// An upstream that answers, with a failure, only when it is told to.
#[derive(Default)]
struct Paused {
    asked: Notify,
    answer: Notify,
}

#[async_trait::async_trait]
impl UpstreamProvider for Paused {
    fn kind(&self) -> &'static str {
        "paused"
    }

    async fn fetch(&self) -> Result<UpstreamData, UpstreamError> {
        self.asked.notify_one();
        self.answer.notified().await;
        Err(UpstreamError::Timeout)
    }

    async fn fetch_operations(&self) -> Result<Vec<UpstreamOperation>, UpstreamError> {
        Err(UpstreamError::Timeout)
    }
}

/// Publishes Sakuramachi, and runs `meanwhile` exactly while the upstream is being fetched.
async fn publish_during<T>(h: &Harness, meanwhile: impl std::future::Future<Output = T>) -> (Reply, T) {
    let paused = Arc::new(Paused::default());
    h.gateway.set_upstream(SAKURAMACHI_CENTRAL, paused.clone());
    let path = format!("/stations/{SAKURAMACHI_CENTRAL}/publish");
    let other = async {
        tokio::time::timeout(Duration::from_secs(60), paused.asked.notified()).await.expect("the publish gets as far as its upstream");
        let outcome = meanwhile.await;
        paused.answer.notify_one();
        outcome
    };
    let outcome = tokio::join!(h.admin("POST", &path, None), other);
    h.gateway.set_upstream(SAKURAMACHI_CENTRAL, Arc::new(provider(h.mock_address, SAKURAMACHI_CENTRAL, SENTINEL_API_USER_ID, PATIENT)));
    outcome
}

/// Startup and two refreshes, of which the last may change nothing.
async fn recover(h: &Harness) {
    h.gateway.finish_release().await;
    h.gateway.refresh_all().await;
    let settled = public_files(h).await;
    h.clock.advance_ms(60_000);
    h.gateway.refresh_all().await;
    assert!(public_files(h).await == settled, "finished once, and then left alone");
}

#[tokio::test]
async fn a_station_publish_that_was_overtaken_is_refused() {
    let disk = Disk::new("station-overtaken");
    let a = Harness::start_with(Options { roll_out: true, ..disk.options() }).await;
    let b = Harness::start_with(disk.options()).await;
    let (old_sha, new_sha) = (package_sha(&a), sha256_hex(&new_export()));
    upload_and_publish(&a, &calibration(&old_sha, 1)).await;
    let publish = format!("/stations/{SAKURAMACHI_CENTRAL}/publish");
    let aoba = (AOBA_NORTH.to_owned(), sha256_hex(&a.station(AOBA_NORTH).package));

    for meanwhile in ["new package", "withdrawal", "upload", "alignment"] {
        let uploaded = Some(("application/octet-stream", a.station(SAKURAMACHI_CENTRAL).package.clone()));
        let before = listed(&a).await;
        let other = async {
            match meanwhile {
                "new package" => publish_station(&b, new_export()).await,
                "withdrawal" => drop(ok(b.admin("POST", &format!("/stations/{SAKURAMACHI_CENTRAL}/withdraw"), None).await)),
                "upload" => {
                    let path = format!("/api/admin/stations/{SAKURAMACHI_CENTRAL}/package");
                    drop(ok(b.request("PUT", &path, &[("authorization", &format!("Bearer {TOKEN}"))], uploaded).await));
                }
                _ => {
                    let points = json!({ "control_points": b.station(SAKURAMACHI_CENTRAL).control_points });
                    drop(ok(b.admin("PUT", &format!("/stations/{SAKURAMACHI_CENTRAL}/alignment"), Some(points)).await));
                }
            }
            public_files(&b).await
        };
        let (late, released) = publish_during(&a, other).await;
        assert_eq!(refused(&late), (409, "publish_overtaken".into()), "{meanwhile}");
        assert_eq!(a.audit("?action=publish.refused").await[0]["detail"]["code"], "publish_overtaken");
        recover(&a).await;
        assert!(public_files(&a).await == released, "{meanwhile}: what the other gateway released stands");
        let now = listed(&a).await;
        match meanwhile {
            "new package" => {
                assert_eq!(now, [aoba.clone(), (SAKURAMACHI_CENTRAL.to_owned(), new_sha.clone())]);
                assert!(!car_advice(&a, SAKURAMACHI_CENTRAL).await);
            }
            "withdrawal" => assert_eq!(now, std::slice::from_ref(&aoba)),
            _ => assert_eq!(now, before, "{meanwhile}"),
        }
        // Asked again, it publishes what is there now.
        ok(a.admin("POST", &publish, None).await);
        let current = if matches!(meanwhile, "upload" | "alignment") { &old_sha } else { &new_sha };
        assert_eq!(listed(&a).await, [aoba.clone(), (SAKURAMACHI_CENTRAL.to_owned(), current.clone())], "{meanwhile}");
    }
}

#[tokio::test]
async fn a_station_publish_is_overtaken_by_a_gateway_with_its_own_repository() {
    let store: Arc<dyn SnapshotStore> = Arc::new(FaultyStore::default());
    let options = || Options { store: store.clone(), signer: signer(), ..Options::default() };
    let a = Harness::start_with(Options { ..options() }).await;
    let b = Harness::start_with(options()).await;
    let old_sha = package_sha(&a);
    upload_and_publish(&a, &calibration(&old_sha, 1)).await;
    // An upload replaces what there was at that time, and not what comes later.
    publish_station(&a, a.station(SAKURAMACHI_CENTRAL).package.clone()).await;
    let publish = format!("/stations/{SAKURAMACHI_CENTRAL}/publish");

    let other = async {
        publish_station(&b, new_export()).await;
        public_files(&b).await
    };
    let (late, released) = publish_during(&a, other).await;
    // Nor when asked again: this repository never heard of the new package.
    for reply in [late, a.admin("POST", &publish, None).await] {
        assert_eq!(refused(&reply), (409, "publish_overtaken".into()));
    }
    recover(&a).await;
    assert!(public_files(&a).await == released);
    assert!(!car_advice(&a, SAKURAMACHI_CENTRAL).await);
}

#[tokio::test]
async fn a_restored_backup_does_not_bring_back_an_old_release() {
    for change_after in ["new package", "same package", "withdrawal"] {
        for has_record in [true, false] {
            let name = format!("station-backup-{}-{has_record}", change_after.replace(' ', "-"));
            let (disk, backup) = (Disk::new(&name), TempDb::new(&format!("{name}-copy")));
            let h = Harness::start_with(Options { roll_out: true, ..disk.options() }).await;
            let old_sha = package_sha(&h);
            upload_and_publish(&h, &calibration(&old_sha, 1)).await;
            rusqlite::Connection::open(&disk.db.0).unwrap().execute("VACUUM INTO ?1", [backup.0.to_str().unwrap()]).unwrap();
            h.clock.advance_ms(60_000);
            match change_after {
                "new package" => publish_station(&h, new_export()).await,
                "same package" => drop(ok(h.admin("POST", &format!("/stations/{SAKURAMACHI_CENTRAL}/publish"), None).await)),
                _ => drop(ok(h.admin("POST", &format!("/stations/{SAKURAMACHI_CENTRAL}/withdraw"), None).await)),
            }
            let (released, stations) = (public_files(&h).await, listed(&h).await);
            drop(h);

            if !has_record {
                // As a gateway from before there was one left it.
                std::fs::remove_file(disk.data.join("private/release.json")).unwrap();
            }
            let h = Harness::start_with(Options { repo: Arc::new(SqliteRepository::open(&backup.0).unwrap()), ..disk.options() }).await;
            recover(&h).await;
            assert!(public_files(&h).await == released, "{name}: nothing was newer in the backup");

            // Nor does a release of something else bring it back.
            ok(h.admin("POST", &format!("/stations/{AOBA_NORTH}/publish"), None).await);
            assert_eq!(listed(&h).await, stations, "{name}");
            assert!(public_files(&h).await[2..] == released[2..], "{name}: the directory and the calibration");
            if change_after == "new package" {
                assert!(!car_advice(&h, SAKURAMACHI_CENTRAL).await);
                // The backup's package is not news. Uploaded again, it is meant.
                let publish = h.admin("POST", &format!("/stations/{SAKURAMACHI_CENTRAL}/publish"), None).await;
                assert_eq!(refused(&publish), (409, "publish_overtaken".into()));
                assert_eq!(listed(&h).await, stations);
                h.clock.advance_ms(-3_600_000);
                publish_station(&h, h.station(SAKURAMACHI_CENTRAL).package.clone()).await;
                assert_eq!(listed(&h).await[1].1, old_sha, "also when the clock steps back");
                assert!(car_advice(&h, SAKURAMACHI_CENTRAL).await);
            }
        }
    }
}

#[tokio::test]
async fn a_damaged_record_does_not_let_a_seq_go_back() {
    for withdrawn in [false, true] {
        // Two gateways on one store, each with a repository of its own.
        let store: Arc<dyn SnapshotStore> = Arc::new(FaultyStore::default());
        let options = || Options { store: store.clone(), signer: signer(), ..Options::default() };
        let a = Harness::start_with(options()).await;
        let (sha256, package) = (package_sha(&a), a.station(SAKURAMACHI_CENTRAL).package.clone());
        upload_and_publish(&a, &calibration(&sha256, 1)).await;
        let b = Harness::start_with(options()).await;
        upload_and_publish(&b, &calibration(&sha256, 2)).await;
        if withdrawn {
            ok(change(&b, &sha256, 2, "withdraw").await);
        }
        assert_eq!(statuses(&a).await, [(1, "published".to_owned())], "nobody told it");
        let record = ArtifactKey::calibration_record(&sha256).unwrap();
        store.put(&record, "{}".into()).await.unwrap();

        recover(&a).await;
        if withdrawn {
            // Nothing says which seqs are spent, so none is released.
            assert_eq!(store.get(&record).await.unwrap().unwrap().bytes.as_ref(), b"{}", "left for whoever can restore it");
            for reply in [upload(&a, &calibration(&sha256, 3)).await, change(&a, &sha256, 1, "publish").await, change(&a, &sha256, 1, "withdraw").await] {
                assert_eq!(refused(&reply), (500, "internal".into()));
            }
            // Other releases go on.
            for station_id in [AOBA_NORTH, SAKURAMACHI_CENTRAL] {
                ok(a.admin("POST", &format!("/stations/{station_id}/publish"), None).await);
            }
            assert_eq!((a.get(&cdn(&sha256)).await.status, car_advice(&a, SAKURAMACHI_CENTRAL).await), (404, false));
        } else {
            // The signed file does.
            assert_eq!(served(&a, &package).await.calibration_seq, 2);
            assert!(car_advice(&a, SAKURAMACHI_CENTRAL).await);
            assert_eq!(statuses(&a).await.iter().find(|(seq, _)| *seq == 1).unwrap().1, "superseded");
            assert_eq!(refused(&change(&a, &sha256, 1, "publish").await), (409, "calibration_stale".into()));
            assert_ne!(store.get(&record).await.unwrap().unwrap().bytes.as_ref(), b"{}", "written again");
            upload_and_publish(&a, &calibration(&sha256, 3)).await;
        }
    }
}

#[tokio::test]
async fn an_empty_repository_finishes_an_interrupted_withdrawal() {
    for stuck in ["transit/calibration", "private/release.json", "world/index.json", "catalog.json"] {
        let disk = Disk::new(&format!("empty-withdrawal-{}", stuck.replace('/', "-")));
        let store = Arc::new(FaultyStore::over(Arc::new(LocalFsStore::new(&disk.data))));
        let empty = || Arc::new(MemoryRepository::new());
        let h = Harness::start_with(Options { repo: empty(), store: store.clone(), roll_out: true, ..disk.options() }).await;
        let sha256 = package_sha(&h);
        upload_and_publish(&h, &calibration(&sha256, 1)).await;
        let stations = listed(&h).await;
        *store.stuck.lock().unwrap() = Some(if stuck.ends_with("calibration") { format!("{stuck}/{sha256}.json") } else { stuck.to_owned() });
        assert_eq!(change(&h, &sha256, 1, "withdraw").await.status, 500);
        drop(h);

        let h = Harness::start_with(Options { repo: empty(), ..disk.options() }).await;
        recover(&h).await;
        assert_eq!((h.get(&cdn(&sha256)).await.status, car_advice(&h, SAKURAMACHI_CENTRAL).await), (404, false), "{stuck}");
        assert_eq!(listed(&h).await, stations, "{stuck}: no station is lost with the repository");
        assert_eq!(h.get("/cdn/private/release.json").await.status, 404);
        // Nor by the first release that it makes.
        demo::roll_out(&h.gateway, h.station(AOBA_NORTH), common::OPERATOR).await.unwrap();
        assert_eq!(listed(&h).await, stations, "{stuck}");
    }
}

#[tokio::test]
async fn an_empty_repository_clears_what_a_demo_left() {
    for same_key in [true, false] {
        let disk = Disk::new(&format!("empty-demo-{same_key}"));
        let config = PipelineConfig { data_mode: DataMode::Demo, ..PipelineConfig::default() };
        let demo = Harness::start_with(Options { repo: Arc::new(MemoryRepository::new()), config, roll_out: true, ..disk.options() }).await;
        let sha256 = package_sha(&demo);
        let synthetic = with(calibration(&sha256, 1), &[("/faces/0/railway", json!("odpt.Railway:Synthetic.Demo"))]);
        upload_and_publish(&demo, &synthetic).await;
        let file = disk.data.join(format!("transit/calibration/{sha256}.json"));
        assert!(file.exists() && car_advice(&demo, SAKURAMACHI_CENTRAL).await);
        let index = demo.get(INDEX).await.body;
        drop(demo);

        let signer = if same_key { signer() } else { CatalogSigner::ephemeral() };
        let h = Harness::start_with(Options { repo: Arc::new(MemoryRepository::new()), signer, ..disk.options() }).await;
        recover(&h).await;
        assert!(!file.exists());
        assert_eq!(h.get(&cdn(&sha256)).await.status, 404);
        if same_key {
            assert!(!car_advice(&h, SAKURAMACHI_CENTRAL).await);
            assert_eq!(listed(&h).await.len(), 2);
        } else {
            assert_eq!(h.get(INDEX).await.body, index, "no client of this gateway trusts it, and it is not ours to change");
        }
    }
}

#[tokio::test]
async fn a_synthetic_file_without_a_record_is_cleared_too() {
    let h = Harness::start().await;
    let sha256 = package_sha(&h);
    let synthetic = with(calibration(&sha256, 1), &[("/faces/0/railway", json!("odpt.Railway:Synthetic.Demo"))]);
    let foreign = CatalogSigner::ephemeral().sign_in(SigningDomain::Transit, &synthetic).unwrap();
    let key = ArtifactKey::transit_calibration(&sha256).unwrap();
    h.store.put(&key, foreign.into()).await.unwrap();
    recover(&h).await;
    assert!(!h.store.exists(&key).await.unwrap());
}

#[tokio::test]
async fn a_half_released_or_missing_catalog_or_index_is_repaired() {
    for published in [true, false] {
        for survives in [true, false] {
            let store = Arc::new(FaultyStore::default());
            let repo: Arc<dyn Repository> = Arc::new(MemoryRepository::new());
            let options = |repo| Options { repo, store: store.clone(), signer: signer(), ..Options::default() };
            let mut h = Harness::start_with(options(repo.clone())).await;
            let sha256 = package_sha(&h);
            if !published {
                for station_id in [AOBA_NORTH, SAKURAMACHI_CENTRAL] {
                    ok(h.admin("POST", &format!("/stations/{station_id}/withdraw"), None).await);
                }
            }
            let stations = listed(&h).await;
            assert_eq!(stations.len(), if published { 2 } else { 0 });
            ok(upload(&h, &calibration(&sha256, 1)).await);

            *store.stuck.lock().unwrap() = Some("catalog.json".to_owned());
            assert_eq!(change(&h, &sha256, 1, "publish").await.status, 500);
            *store.stuck.lock().unwrap() = None;
            if !survives {
                h = Harness::start_with(Options { roll_out: false, ..options(Arc::new(MemoryRepository::new())) }).await;
            }
            recover(&h).await;
            assert_eq!(listed(&h).await, stations, "{published}, {survives}");
            assert_eq!(h.get(&cdn(&sha256)).await.status, 200);

            for lost in [ArtifactKey::WorldIndex, ArtifactKey::Catalog] {
                let newest = knz_core::time::parse_rfc3339(verify_catalog(&h.get(CATALOG).await.body, &h.trusted).unwrap()["generated_at"].as_str().unwrap());
                store.remove(&lost).await.unwrap();
                recover(&h).await;
                assert_eq!(listed(&h).await, stations, "{lost:?}, {published}, {survives}");
                let index = world_index::verify(&h.get(INDEX).await.body, &h.trusted, newest).unwrap();
                assert!(knz_core::time::parse_rfc3339(&index.catalog_generated_at) > newest, "clients that have the last one take it");
            }

            // Nor does an index of an earlier release stay next to the catalog.
            let earlier = store.get(&ArtifactKey::WorldIndex).await.unwrap().unwrap().bytes;
            store.remove(&ArtifactKey::WorldIndex).await.unwrap();
            recover(&h).await;
            store.put(&ArtifactKey::WorldIndex, earlier).await.unwrap();
            recover(&h).await;
            assert_eq!(listed(&h).await, stations);
        }
    }
}

/// Two gateways on one store, each with a repository of its own. The first has
/// published every station last, so it knows what is in the catalog.
async fn two_gateways(store: &Arc<FaultyStore>) -> (Harness, Harness) {
    let options = || Options { store: store.clone(), signer: signer(), ..Options::default() };
    let other = Harness::start_with(options()).await;
    (Harness::start_with(options()).await, other)
}

fn stick(store: &FaultyStore, path: Option<&str>) {
    *store.stuck.lock().unwrap() = path.map(str::to_owned);
}

async fn on_map(h: &Harness) -> Vec<String> {
    let index = world_index::verify(&h.get(INDEX).await.body, &h.trusted, None).unwrap();
    index.stations.into_iter().map(|station| station.station_id).collect()
}

#[tokio::test]
async fn a_withdrawal_outlasts_a_publish_that_another_gateway_did_not_finish() {
    for ahead_ms in [0, 60_000, -60_000] {
        for (stuck, published_before) in [
            ("private/release.json", false),
            ("transit/calibration", false),
            ("world/index.json", false),
            ("catalog.json", false),
            // The other gateway never hears that it was published again.
            ("private/calibration", true),
        ] {
            let case = format!("{stuck}, {ahead_ms} ms ahead");
            let store = Arc::new(FaultyStore::default());
            let (a, b) = two_gateways(&store).await;
            a.clock.advance_ms(ahead_ms);
            let sha256 = package_sha(&a);
            ok(upload(&a, &calibration(&sha256, 1)).await);
            if published_before {
                ok(change(&a, &sha256, 1, "publish").await);
            }
            let path = if stuck.ends_with("calibration") { format!("{stuck}/{sha256}.json") } else { stuck.to_owned() };
            stick(&store, Some(&path));
            assert_eq!(change(&a, &sha256, 1, "publish").await.status, 500, "{case}");
            stick(&store, None);

            ok(change(&b, &sha256, 1, "withdraw").await);
            let withdrawn = public_files(&b).await;
            for h in [&a, &b] {
                recover(h).await;
                assert!(public_files(h).await == withdrawn, "{case}: nothing to add to the withdrawal");
                assert_eq!((h.get(&cdn(&sha256)).await.status, car_advice(h, SAKURAMACHI_CENTRAL).await), (404, false), "{case}");
                assert_eq!(statuses(h).await, [(1, "withdrawn".to_owned())], "{case}");
            }
            // Published after that, it is there again, for both.
            ok(change(&a, &sha256, 1, "publish").await);
            for h in [&b, &a] {
                recover(h).await;
                assert_eq!((h.get(&cdn(&sha256)).await.status, car_advice(h, SAKURAMACHI_CENTRAL).await), (200, true), "{case}");
                assert_eq!(statuses(h).await, [(1, "published".to_owned())], "{case}");
            }
        }
    }
}

#[tokio::test]
async fn a_calibration_published_after_a_withdrawal_stays_whatever_the_clocks_say() {
    for ahead_ms in [0, 60_000] {
        let store = Arc::new(FaultyStore::default());
        let (a, b) = two_gateways(&store).await;
        a.clock.advance_ms(ahead_ms);
        let sha256 = package_sha(&a);
        upload_and_publish(&a, &calibration(&sha256, 1)).await;
        recover(&b).await;
        a.clock.advance_ms(ahead_ms);
        stick(&store, Some("private/release.json"));
        assert_eq!(change(&a, &sha256, 1, "withdraw").await.status, 500);
        stick(&store, None);
        ok(change(&b, &sha256, 1, "publish").await);
        recover(&a).await;
        assert_eq!((a.get(&cdn(&sha256)).await.status, car_advice(&a, SAKURAMACHI_CENTRAL).await), (200, true), "{ahead_ms} ms ahead");
        assert_eq!(statuses(&a).await, [(1, "published".to_owned())]);
    }
}

#[tokio::test]
async fn two_gateways_do_not_give_phones_two_documents_under_one_seq() {
    for ahead_ms in [0, 60_000] {
        let store = Arc::new(FaultyStore::default());
        let (a, b) = two_gateways(&store).await;
        a.clock.advance_ms(ahead_ms);
        let sha256 = package_sha(&a);
        ok(upload(&a, &calibration(&sha256, 1)).await);
        stick(&store, Some(&format!("private/calibration/{sha256}.json")));
        assert_eq!(change(&a, &sha256, 1, "publish").await.status, 500);
        stick(&store, None);

        upload_and_publish(&b, &with(calibration(&sha256, 1), &[("/faces/0/formations/0/nose_s_mm", json!(79_000))])).await;
        let released = public_files(&b).await;
        recover(&a).await;
        assert!(public_files(&a).await == released, "{ahead_ms} ms ahead: phones have that one");
        let review = ok(a.admin("GET", &format!("{}/{sha256}/1", calibrations(SAKURAMACHI_CENTRAL)), None).await);
        assert_eq!(review["document"]["faces"][0]["formations"][0]["nose_s_mm"], 79_000);
    }
}

#[tokio::test]
async fn a_recorded_calibration_withdrawal_is_finished_after_other_releases() {
    let store = Arc::new(FaultyStore::default());
    let (a, b) = two_gateways(&store).await;
    let sha256 = package_sha(&a);
    upload_and_publish(&a, &calibration(&sha256, 1)).await;
    stick(&store, Some(&format!("private/calibration/{sha256}.json")));
    // Its clock is behind the one that published.
    a.clock.advance_ms(-60_000);
    assert_eq!(change(&a, &sha256, 1, "withdraw").await.status, 500);
    stick(&store, None);
    b.clock.advance_ms(60_000);
    ok(b.admin("POST", &format!("/stations/{AOBA_NORTH}/publish"), None).await);
    assert!(car_advice(&b, SAKURAMACHI_CENTRAL).await, "the other gateway cannot know");
    recover(&a).await;
    assert_eq!((a.get(&cdn(&sha256)).await.status, car_advice(&a, SAKURAMACHI_CENTRAL).await), (404, false));
}

#[tokio::test]
async fn a_recorded_station_change_is_finished_unless_the_station_was_released_since() {
    for (a_ahead_ms, b_ahead_ms) in [(0, 60_000), (0, 0), (60_000, 0)] {
        for operation in ["withdraw", "publish"] {
            for meanwhile in ["nothing", "unrelated", "withdrawn", "published"] {
                let case = format!("{operation}, {meanwhile}, {a_ahead_ms} and {b_ahead_ms} ms ahead");
                let store = Arc::new(FaultyStore::default());
                let (a, b) = two_gateways(&store).await;
                let (old_sha, new_sha) = (package_sha(&a), sha256_hex(&new_export()));
                upload_and_publish(&a, &calibration(&old_sha, 1)).await;
                if operation == "publish" {
                    let path = format!("/api/admin/stations/{SAKURAMACHI_CENTRAL}/package");
                    let bearer = format!("Bearer {TOKEN}");
                    ok(a.request("PUT", &path, &[("authorization", &bearer)], Some(("application/octet-stream", new_export()))).await);
                }
                a.clock.advance_ms(a_ahead_ms);
                stick(&store, Some("private/release.json"));
                assert_eq!(a.admin("POST", &format!("/stations/{SAKURAMACHI_CENTRAL}/{operation}"), None).await.status, 500, "{case}");
                stick(&store, None);

                b.clock.advance_ms(b_ahead_ms);
                let aoba = (AOBA_NORTH.to_owned(), sha256_hex(&a.station(AOBA_NORTH).package));
                let sakuramachi = |sha256: &str| (SAKURAMACHI_CENTRAL.to_owned(), sha256.to_owned());
                let mut expected = if operation == "withdraw" { vec![aoba.clone()] } else { vec![aoba.clone(), sakuramachi(&new_sha)] };
                match meanwhile {
                    "nothing" => {}
                    "unrelated" => drop(ok(b.admin("POST", &format!("/stations/{AOBA_NORTH}/publish"), None).await)),
                    "published" => {
                        publish_station(&b, b.station(SAKURAMACHI_CENTRAL).package.clone()).await;
                        expected = vec![aoba.clone(), sakuramachi(&old_sha)];
                    }
                    // Of what the other gateway has on record itself.
                    _ => {
                        publish_station(&b, b.station(SAKURAMACHI_CENTRAL).package.clone()).await;
                        ok(b.admin("POST", &format!("/stations/{SAKURAMACHI_CENTRAL}/withdraw"), None).await);
                        expected = vec![aoba.clone()];
                    }
                }
                let released = public_files(&b).await;
                for h in [&a, &b] {
                    recover(h).await;
                    if matches!(meanwhile, "published" | "withdrawn") {
                        assert!(public_files(h).await == released, "{case}: what was released since stands");
                    }
                    assert_eq!(listed(h).await, expected, "{case}");
                    assert_eq!(on_map(h).await, expected.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>(), "{case}");
                }
            }
        }
    }
}

#[tokio::test]
async fn a_backup_cannot_withdraw_what_it_does_not_know() {
    for package in [None, Some(new_export())] {
        let name = format!("withdraw-backup-{}", package.is_some());
        let (disk, backup) = (Disk::new(&name), TempDb::new(&format!("{name}-copy")));
        let h = Harness::start_with(Options { roll_out: true, ..disk.options() }).await;
        rusqlite::Connection::open(&disk.db.0).unwrap().execute("VACUUM INTO ?1", [backup.0.to_str().unwrap()]).unwrap();
        h.clock.advance_ms(60_000);
        publish_station(&h, package.unwrap_or_else(|| h.station(SAKURAMACHI_CENTRAL).package.clone())).await;
        let released = public_files(&h).await;
        drop(h);

        let h = Harness::start_with(Options { repo: Arc::new(SqliteRepository::open(&backup.0).unwrap()), ..disk.options() }).await;
        let withdraw = format!("/stations/{SAKURAMACHI_CENTRAL}/withdraw");
        for _ in 0..2 {
            assert_eq!(refused(&h.admin("POST", &withdraw, None).await), (409, "publish_overtaken".into()), "{name}");
            recover(&h).await;
        }
        assert!(public_files(&h).await == released, "{name}");
        assert!(h.audit("?action=publish.withdrawn").await.is_empty(), "{name}");
        // Once the station is published from here, it is known what goes.
        publish_station(&h, new_export()).await;
        let report = ok(h.admin("POST", &withdraw, None).await);
        assert_eq!(report["publication"]["package_sha256"], sha256_hex(&new_export()).as_str(), "{name}");
        assert_eq!((listed(&h).await.len(), on_map(&h).await), (1, vec![AOBA_NORTH.to_owned()]), "{name}");
    }
}

/// Replaces the archive behind the gateway's back, or takes it away.
fn damage_archive(disk: &Disk, sha256: &str, bytes: Option<&[u8]>) {
    let path = disk.data.join(ArtifactKey::package(sha256).unwrap().path());
    match bytes {
        Some(bytes) => std::fs::write(path, bytes).unwrap(),
        None => std::fs::remove_file(path).unwrap(),
    }
}

#[tokio::test]
async fn a_package_that_is_lost_during_the_fetch_is_not_published() {
    let disk = Disk::new("lost-archive");
    let h = Harness::start_with(Options { roll_out: true, ..disk.options() }).await;
    let (sha256, archive) = (package_sha(&h), h.station(SAKURAMACHI_CENTRAL).package.clone());
    upload_and_publish(&h, &calibration(&sha256, 1)).await;
    for (bytes, code) in [(None, "unknown_package"), (Some(b"PK".to_vec()), "package_refused"), (Some(new_export()), "package_refused")] {
        let (released, stations) = (public_files(&h).await, listed(&h).await);
        let (reply, ()) = publish_during(&h, async { damage_archive(&disk, &sha256, bytes.as_deref()) }).await;
        assert_eq!(refused(&reply), (422, code.into()));
        assert_eq!(h.audit("?action=publish.refused").await[0]["detail"]["code"], code);
        recover(&h).await;
        assert!(public_files(&h).await == released, "{code}: the release before it stands");
        // Uploaded again, it is whole again.
        publish_station(&h, archive.clone()).await;
        assert_eq!(h.get(&format!("/cdn/packages/{sha256}.knznav")).await.body, archive);
        assert_eq!((listed(&h).await, car_advice(&h, SAKURAMACHI_CENTRAL).await), (stations, true));
    }
}

#[tokio::test]
async fn a_station_is_back_on_the_map_once_its_archive_is() {
    for bytes in [None, Some(b"PK".to_vec()), Some(new_export())] {
        for restarted in [false, true] {
            // While a gateway has the package in memory, it notices only that the file is gone.
            if bytes.is_some() && !restarted {
                continue;
            }
            let disk = Disk::new(&format!("archive-back-{}-{restarted}", bytes.as_ref().map_or(0, Vec::len)));
            let mut h = Harness::start_with(Options { roll_out: true, ..disk.options() }).await;
            let (sha256, archive) = (package_sha(&h), h.station(SAKURAMACHI_CENTRAL).package.clone());
            upload_and_publish(&h, &calibration(&sha256, 1)).await;
            let stations = listed(&h).await;
            damage_archive(&disk, &sha256, bytes.as_deref());
            if restarted {
                h = Harness::start_with(disk.options()).await;
            }
            // A release that cannot open the package.
            ok(h.admin("POST", &format!("/stations/{AOBA_NORTH}/publish"), None).await);
            assert_eq!((listed(&h).await, on_map(&h).await), (stations.clone(), vec![AOBA_NORTH.to_owned()]));
            recover(&h).await;
            assert_eq!(on_map(&h).await, [AOBA_NORTH], "still gone");

            damage_archive(&disk, &sha256, Some(&archive));
            recover(&h).await;
            assert_eq!((listed(&h).await, on_map(&h).await.len()), (stations, 2));
            assert!(car_advice(&h, SAKURAMACHI_CENTRAL).await);
        }
    }
}

#[tokio::test]
async fn two_changes_that_were_not_released_are_both_finished() {
    let store = Arc::new(FaultyStore::default());
    let (a, b) = two_gateways(&store).await;
    // They follow a release that is not its own.
    publish_station(&b, b.station(SAKURAMACHI_CENTRAL).package.clone()).await;
    stick(&store, Some("private/release.json"));
    for operation in ["publish", "withdraw"] {
        assert_eq!(a.admin("POST", &format!("/stations/{SAKURAMACHI_CENTRAL}/{operation}"), None).await.status, 500);
    }
    stick(&store, None);
    ok(b.admin("POST", &format!("/stations/{AOBA_NORTH}/publish"), None).await);
    assert_eq!(on_map(&b).await.len(), 2);
    recover(&a).await;
    assert_eq!((listed(&a).await.len(), on_map(&a).await), (1, vec![AOBA_NORTH.to_owned()]));
}

#[tokio::test]
async fn a_publication_of_the_same_moment_is_not_mistaken_for_another() {
    for same_package in [false, true] {
        let store = Arc::new(FaultyStore::default());
        let (a, b) = two_gateways(&store).await;
        let old = a.station(SAKURAMACHI_CENTRAL).package.clone();
        let path = format!("/api/admin/stations/{SAKURAMACHI_CENTRAL}/package");
        let uploaded = Some(("application/octet-stream", if same_package { old.clone() } else { new_export() }));
        ok(a.request("PUT", &path, &[("authorization", &format!("Bearer {TOKEN}"))], uploaded).await);
        stick(&store, Some("private/release.json"));
        assert_eq!(a.admin("POST", &format!("/stations/{SAKURAMACHI_CENTRAL}/publish"), None).await.status, 500);
        stick(&store, None);
        // By somebody else, at the same millisecond.
        ok(b.admin_as(SECOND_TOKEN, "POST", &format!("/stations/{SAKURAMACHI_CENTRAL}/publish"), None).await);
        let times = [&a, &b].map(|h| h.repo.last_publication(SAKURAMACHI_CENTRAL));
        let [of_a, of_b] = times;
        assert_eq!(of_a.await.unwrap().unwrap().published_at_ms, of_b.await.unwrap().unwrap().published_at_ms);

        let released = public_files(&b).await;
        for _ in 0..2 {
            let withdrawal = a.admin("POST", &format!("/stations/{SAKURAMACHI_CENTRAL}/withdraw"), None).await;
            assert_eq!(refused(&withdrawal), (409, "publish_overtaken".into()), "{same_package}");
            assert!(a.audit("?action=publish.withdrawn").await.is_empty());
            recover(&a).await;
            assert!(public_files(&a).await == released, "{same_package}: with its own directory too");
        }
        assert_eq!(listed(&a).await[1].1, sha256_hex(&old));
        ok(b.admin("POST", &format!("/stations/{SAKURAMACHI_CENTRAL}/withdraw"), None).await);
    }
}

#[tokio::test]
async fn a_station_that_came_and_went_during_the_fetch_was_changed() {
    for shared in [true, false] {
        for first in ["withdraw", "publish"] {
            let case = format!("{first}, shared: {shared}");
            let disk = Disk::new(&format!("aba-{first}-{shared}"));
            let b = Harness::start_with(Options { roll_out: true, ..disk.options() }).await;
            let repo: Arc<dyn Repository> = if shared { disk.options().repo } else { Arc::new(MemoryRepository::new()) };
            let a = Harness::start_with(Options { repo, roll_out: !shared, ..disk.options() }).await;
            upload_and_publish(&a, &calibration(&package_sha(&a), 1)).await;
            let operation = |h: &'static str| format!("/stations/{SAKURAMACHI_CENTRAL}/{h}");
            // The station is as it was before, for anyone who did not watch.
            let there_and_back = if first == "withdraw" { ["publish", "withdraw"] } else { ["withdraw", "publish"] };
            if !shared {
                ok(b.admin("POST", &operation("publish"), None).await);
            }
            ok(b.admin("POST", &operation(first), None).await);
            if !shared {
                // So that it knows where the station is, and is not refused right away.
                upload_station(&a, a.station(SAKURAMACHI_CENTRAL).package.clone()).await;
            }
            let (late, released) = publish_during(&a, async {
                for next in there_and_back {
                    ok(b.admin("POST", &operation(next), None).await);
                }
                public_files(&b).await
            })
            .await;
            assert_eq!(refused(&late), (409, "publish_overtaken".into()), "{case}");
            recover(&a).await;
            assert!(public_files(&a).await == released, "{case}");
            assert_eq!(on_map(&a).await.len(), if first == "withdraw" { 1 } else { 2 }, "{case}");
        }
    }
}

#[tokio::test]
async fn a_damaged_record_does_not_undo_a_republication() {
    for damaged in [true, false] {
        for restored in [false, true] {
            let case = format!("damaged: {damaged}, from a backup: {restored}");
            let name = format!("republished-{damaged}-{restored}");
            let (disk, backup, other) = (Disk::new(&name), TempDb::new(&format!("{name}-copy")), TempDb::new(&format!("{name}-other")));
            let b = Harness::start_with(Options { repo: Arc::new(SqliteRepository::open(&other.0).unwrap()), roll_out: true, ..disk.options() }).await;
            let mut a = Harness::start_with(Options { roll_out: true, ..disk.options() }).await;
            let sha256 = package_sha(&a);
            upload_and_publish(&a, &calibration(&sha256, 1)).await;
            ok(change(&a, &sha256, 1, "withdraw").await);
            rusqlite::Connection::open(&disk.db.0).unwrap().execute("VACUUM INTO ?1", [backup.0.to_str().unwrap()]).unwrap();
            recover(&b).await;
            ok(change(&b, &sha256, 1, "publish").await);
            let released = public_files(&b).await;

            let record = ArtifactKey::calibration_record(&sha256).unwrap();
            if damaged {
                a.store.put(&record, "{}".into()).await.unwrap();
            } else {
                a.store.remove(&record).await.unwrap();
            }
            if restored {
                a = Harness::start_with(Options { repo: Arc::new(SqliteRepository::open(&backup.0).unwrap()), ..disk.options() }).await;
            }
            assert_eq!(statuses(&a).await, [(1, "withdrawn".to_owned())], "{case}: it has not heard");
            for h in [&a, &b] {
                recover(h).await;
                assert!(public_files(h).await == released, "{case}");
                assert_eq!((h.get(&cdn(&sha256)).await.status, car_advice(h, SAKURAMACHI_CENTRAL).await), (200, true), "{case}");
                assert_eq!(statuses(h).await, [(1, "published".to_owned())], "{case}");
            }
            let healed = record_of(&a, &sha256).await.unwrap();
            assert_eq!((&healed["status"], &healed["calibration_seq"]), (&json!("published"), &json!(1)), "{case}");
            // It can be taken back as before.
            ok(change(&a, &sha256, 1, "withdraw").await);
            recover(&b).await;
            assert_eq!((b.get(&cdn(&sha256)).await.status, car_advice(&b, SAKURAMACHI_CENTRAL).await), (404, false), "{case}");
        }
    }
}

#[tokio::test]
async fn a_calibration_changes_again_only_once_the_last_change_is_on_record() {
    let store = Arc::new(FaultyStore::default());
    let (a, b) = two_gateways(&store).await;
    let sha256 = package_sha(&a);
    upload_and_publish(&a, &calibration(&sha256, 1)).await;
    stick(&store, Some(&format!("private/calibration/{sha256}.json")));
    // Were both taken, nobody could tell afterwards that the second follows the first.
    for _ in 0..2 {
        assert_eq!(change(&a, &sha256, 1, "withdraw").await.status, 500);
        assert_eq!(statuses(&a).await, [(1, "withdrawn".to_owned())]);
        assert_eq!(change(&a, &sha256, 1, "publish").await.status, 500);
        assert_eq!(statuses(&a).await, [(1, "withdrawn".to_owned())], "refused, and not recorded");
    }
    stick(&store, None);
    // Published again elsewhere, whatever the clock of the withdrawal said.
    b.clock.advance_ms(-60_000);
    ok(change(&b, &sha256, 1, "publish").await);
    recover(&a).await;
    assert_eq!((a.get(&cdn(&sha256)).await.status, car_advice(&a, SAKURAMACHI_CENTRAL).await), (200, true));
    assert_eq!(statuses(&a).await, [(1, "published".to_owned())]);
}

/// Whether Sakuramachi can be entered from the map, and whether it has an outline there.
async fn drawn(h: &Harness) -> (bool, bool) {
    let index = world_index::verify(&h.get(INDEX).await.body, &h.trusted, None).unwrap();
    let station = index.stations.into_iter().find(|station| station.station_id == SAKURAMACHI_CENTRAL).unwrap();
    (station.indoor, !station.footprint_e7.is_empty())
}

#[tokio::test]
async fn a_dot_is_a_station_again_once_its_archive_is_back() {
    for restarted in [false, true] {
        let world = WorldConfig::parse(
            &serde_json::to_vec(&json!({
                "lines": [], "stations": [{ "station_id": SAKURAMACHI_CENTRAL, "dot": { "name": { "ja": "桜町中央" }, "center_e7": [100_100_000, 450_000_000] } }]
            }))
            .unwrap(),
        )
        .unwrap();
        let config = PipelineConfig { world, ..PipelineConfig::default() };
        let options = || Options { config: config.clone(), signer: signer(), ..Options::default() };
        let mut h = Harness::start_with(options()).await;
        let key = ArtifactKey::package(&package_sha(&h)).unwrap();
        let whole = drawn(&h).await;
        assert_eq!(whole, (true, true));
        h.store.remove(&key).await.unwrap();
        ok(h.admin("POST", &format!("/stations/{AOBA_NORTH}/publish"), None).await);
        assert_eq!(drawn(&h).await, (false, false));
        recover(&h).await;
        assert_eq!(drawn(&h).await, (false, false), "still gone, and no reason for a release");
        if restarted {
            h = Harness::start_with(Options { repo: Arc::new(MemoryRepository::new()), store: h.store.clone(), roll_out: false, ..options() }).await;
        }
        h.store.put(&key, h.station(SAKURAMACHI_CENTRAL).package.clone().into()).await.unwrap();
        recover(&h).await;
        assert_eq!(drawn(&h).await, whole, "restarted: {restarted}");
        assert_eq!(listed(&h).await.len(), 2);
    }
}

#[tokio::test]
async fn files_from_a_backup_catch_up_with_the_repository() {
    let store = Arc::new(FaultyStore::default());
    let (a, b) = two_gateways(&store).await;
    let mut backup = Vec::new();
    for key in [ArtifactKey::ReleaseRecord, ArtifactKey::WorldIndex, ArtifactKey::Catalog] {
        backup.push((key.clone(), store.get(&key).await.unwrap().unwrap().bytes));
    }
    // Between the release in the backup and the last one is another gateway's.
    publish_station(&b, b.station(SAKURAMACHI_CENTRAL).package.clone()).await;
    publish_station(&a, new_export()).await;
    let stations = listed(&a).await;
    for (key, bytes) in backup {
        store.put(&key, bytes).await.unwrap();
    }
    assert_ne!(listed(&a).await, stations);
    recover(&a).await;
    assert_eq!(listed(&a).await, stations);
}

#[tokio::test]
async fn a_record_taken_from_the_public_file_is_a_publication_of_its_own() {
    let h = Harness::start().await;
    let sha256 = package_sha(&h);
    upload_and_publish(&h, &calibration(&sha256, 1)).await;
    let before = h.repo.released_calibrations().await.unwrap().remove(0);
    let released = public_files(&h).await;
    h.store.put(&ArtifactKey::calibration_record(&sha256).unwrap(), "{}".into()).await.unwrap();
    recover(&h).await;
    let after = h.repo.released_calibrations().await.unwrap().remove(0);
    assert!(after.published_at_ms > before.published_at_ms, "nobody can tell when it was");
    assert_eq!((after.published_by.as_deref(), &after.document), (Some("nav-gateway"), &before.document));
    assert!(public_files(&h).await == released);
    assert_eq!(h.audit("?action=calibration.restored").await.len(), 1);
    assert_eq!(h.audit("?action=calibration.published").await[0]["actor"], before.published_by.unwrap().as_str());
}

/// A copy of the database as it is now, as a backup makes one.
fn back_up(disk: &Disk, name: &str) -> TempDb {
    let copy = TempDb::new(name);
    rusqlite::Connection::open(&disk.db.0).unwrap().execute("VACUUM INTO ?1", [copy.0.to_str().unwrap()]).unwrap();
    copy
}

/// A gateway with the files of `disk` and the database `db`.
async fn with_database(disk: &Disk, db: &TempDb) -> Harness {
    Harness::start_with(Options { repo: Arc::new(SqliteRepository::open(&db.0).unwrap()), ..disk.options() }).await
}

async fn station_change(h: &Harness, operation: &str) -> Reply {
    h.admin("POST", &format!("/stations/{SAKURAMACHI_CENTRAL}/{operation}"), None).await
}

/// What the record of a calibration says, if this gateway signed it.
async fn record_of(h: &Harness, sha256: &str) -> Result<Value, VerifyError> {
    let stored = h.store.get(&ArtifactKey::calibration_record(sha256).unwrap()).await.unwrap().unwrap();
    verify_in(SigningDomain::CalibrationRecord, &stored.bytes, &h.trusted)
}

#[tokio::test]
async fn an_edited_record_puts_no_other_document_under_a_seq() {
    for (edit, withdrawn) in [("tampered", false), ("tampered", true), ("another document", false), ("another package", false), ("another package", true)] {
        let case = format!("{edit}, withdrawn: {withdrawn}");
        let h = Harness::start_with(Options { signer: signer(), ..Options::default() }).await;
        let sha256 = package_sha(&h);
        upload_and_publish(&h, &calibration(&sha256, 1)).await;
        let released = public_files(&h).await;
        if withdrawn {
            ok(change(&h, &sha256, 1, "withdraw").await);
        }
        let audited = h.audit("?action=calibration.published").await.len();
        let key = ArtifactKey::calibration_record(&sha256).unwrap();
        let bytes = h.store.get(&key).await.unwrap().unwrap().bytes;
        let edited = match edit {
            "tampered" => {
                let edited = String::from_utf8(bytes.to_vec()).unwrap().replace(r#"\"nose_s_mm\":80000"#, r#"\"nose_s_mm\":70000"#);
                assert!(serde_json::from_str::<Value>(&edited).is_ok() && edited.as_bytes() != bytes);
                edited.into_bytes()
            }
            // Signed by this gateway, so only the public file tells.
            edit => {
                let mut record = record_of(&h, &sha256).await.unwrap();
                if edit == "another document" {
                    record["document"] = json!(record["document"].as_str().unwrap().replace(r#""nose_s_mm":80000"#, r#""nose_s_mm":70000"#));
                } else {
                    let other = sha256_hex(&new_export());
                    record = serde_json::from_str(&record.to_string().replace(&sha256, &other)).unwrap();
                }
                signer().sign_in(SigningDomain::CalibrationRecord, &record).unwrap()
            }
        };
        h.store.put(&key, edited.clone().into()).await.unwrap();

        recover(&h).await;
        if withdrawn {
            assert_eq!(h.store.get(&key).await.unwrap().unwrap().bytes, edited, "{case}: nothing says what it was");
            assert_eq!(h.get(&cdn(&sha256)).await.status, 404, "{case}");
            assert_eq!(refused(&change(&h, &sha256, 1, "publish").await), (500, "internal".into()), "{case}");
            continue;
        }
        assert!(public_files(&h).await == released, "{case}");
        let document: Value = serde_json::from_str(record_of(&h, &sha256).await.unwrap()["document"].as_str().unwrap()).unwrap();
        assert_eq!(document, calibration(&sha256, 1), "{case}");
        // A release finds it as well, and not only the refresh.
        h.store.put(&key, edited.into()).await.unwrap();
        ok(station_change(&h, "publish").await);
        assert_eq!(h.get(&cdn(&sha256)).await.body, released[3].1, "{case}");
        recover(&h).await;
        assert_eq!(h.audit("?action=calibration.published").await.len(), audited, "{case}");
    }
}

#[tokio::test]
async fn a_record_under_another_key_says_nothing() {
    for withdrawn in [false, true] {
        let store = Arc::new(FaultyStore::default());
        let repo: Arc<dyn Repository> = Arc::new(MemoryRepository::new());
        let h = Harness::start_with(Options { repo: repo.clone(), store: store.clone(), ..Options::default() }).await;
        let sha256 = package_sha(&h);
        upload_and_publish(&h, &calibration(&sha256, 1)).await;
        if withdrawn {
            ok(change(&h, &sha256, 1, "withdraw").await);
        }
        drop(h);
        // The key was replaced. What the repository has goes out under the new one.
        let h = Harness::start_with(Options { repo, store, signer: signer(), roll_out: false, ..Options::default() }).await;
        recover(&h).await;
        assert_eq!(h.get(&cdn(&sha256)).await.status, if withdrawn { 404 } else { 200 });
        assert_eq!(car_advice(&h, SAKURAMACHI_CENTRAL).await, !withdrawn);
        assert_eq!(record_of(&h, &sha256).await.unwrap()["status"], if withdrawn { "withdrawn" } else { "published" });
        ok(change(&h, &sha256, 1, if withdrawn { "publish" } else { "withdraw" }).await);
    }
}

#[tokio::test]
async fn a_replica_that_is_behind_does_not_backdate_a_republication() {
    for damaged in [true, false] {
        for order in [["published", "withdrawn", "republished"], ["published", "republished", "withdrawn"], ["withdrawn", "published", "republished"]] {
            let case = format!("damaged: {damaged}, {order:?}");
            let name = format!("replicas-{damaged}-{}", order.join("-"));
            let (disk, elsewhere) = (Disk::new(&name), TempDb::new(&format!("{name}-elsewhere")));
            let b = Harness::start_with(Options { repo: Arc::new(SqliteRepository::open(&elsewhere.0).unwrap()), roll_out: true, ..disk.options() }).await;
            let a = Harness::start_with(Options { roll_out: true, ..disk.options() }).await;
            let sha256 = package_sha(&a);
            upload_and_publish(&a, &calibration(&sha256, 1)).await;
            let published = back_up(&disk, &format!("{name}-published"));
            ok(change(&a, &sha256, 1, "withdraw").await);
            recover(&b).await;
            ok(change(&b, &sha256, 1, "publish").await);
            let released = public_files(&b).await;
            let stale = with_database(&disk, &published).await;
            assert_eq!((statuses(&stale).await, statuses(&a).await), (vec![(1, "published".to_owned())], vec![(1, "withdrawn".to_owned())]));

            let record = ArtifactKey::calibration_record(&sha256).unwrap();
            // It happens again, when all of them have heard.
            for time in 1..=2 {
                if damaged {
                    a.store.put(&record, "{}".into()).await.unwrap();
                } else {
                    a.store.remove(&record).await.unwrap();
                }
                for replica in order.iter().chain(&order) {
                    let h = match *replica {
                        "published" => &stale,
                        "withdrawn" => &a,
                        _ => &b,
                    };
                    recover(h).await;
                    assert!(public_files(h).await == released, "{case}, {time}: {replica}");
                    assert!(car_advice(h, SAKURAMACHI_CENTRAL).await, "{case}, {time}: {replica}");
                    assert_eq!(statuses(h).await, [(1, "published".to_owned())], "{case}, {time}: {replica}");
                }
            }
            // A withdrawal is still one, for all of them.
            ok(change(&stale, &sha256, 1, "withdraw").await);
            for h in [&a, &b, &stale] {
                recover(h).await;
                assert_eq!((h.get(&cdn(&sha256)).await.status, car_advice(h, SAKURAMACHI_CENTRAL).await), (404, false), "{case}");
                assert_eq!(statuses(h).await, [(1, "withdrawn".to_owned())], "{case}");
            }
        }
    }
}

#[tokio::test]
async fn a_change_that_was_interrupted_before_there_were_revisions_is_finished() {
    for operation in ["withdraw", "publish", "publish, withdraw"] {
        for stuck in ["world/index.json", "catalog.json"] {
            let case = format!("{operation}, {stuck}");
            let disk = Disk::new(&format!("legacy-{}-{}", operation.replace(", ", "-"), stuck.replace('/', "-")));
            let h = Harness::start_with(Options { roll_out: true, ..disk.options() }).await;
            let sha256 = package_sha(&h);
            upload_and_publish(&h, &calibration(&sha256, 1)).await;
            // Released last, so the time of the catalog is not that of the station.
            ok(h.admin("POST", &format!("/stations/{AOBA_NORTH}/publish"), None).await);
            let before = [ArtifactKey::WorldIndex, ArtifactKey::Catalog].map(|key| (disk.data.join(key.path()), key));
            let before = before.map(|(path, key)| (std::fs::read(&path).unwrap(), path, key));
            h.clock.advance_ms(60_000);
            for operation in operation.split(", ") {
                ok(station_change(&h, operation).await);
            }
            drop(h);
            // Stage 1 wrote the index, then the catalog, kept no record and knew no revisions.
            for (bytes, path, key) in &before {
                if key.path() == stuck || *key == ArtifactKey::Catalog {
                    std::fs::write(path, bytes).unwrap();
                }
            }
            std::fs::remove_file(disk.data.join("private/release.json")).unwrap();
            let db = rusqlite::Connection::open(&disk.db.0).unwrap();
            db.execute("UPDATE publications SET report = json_remove(report, '$.revision', '$.withdrawal')", []).unwrap();
            drop(db);

            let h = Harness::start_with(disk.options()).await;
            recover(&h).await;
            let aoba = (AOBA_NORTH.to_owned(), sha256_hex(&h.station(AOBA_NORTH).package));
            if operation == "publish" {
                let directory = h.repo.publication(SAKURAMACHI_CENTRAL).await.unwrap().unwrap().directory_sha256;
                let catalog = verify_catalog(&h.get(CATALOG).await.body, &h.trusted).unwrap();
                let last = h.repo.publication(SAKURAMACHI_CENTRAL).await.unwrap().unwrap().published_at_ms;
                let entry = find(&catalog["stations"], "station_id", SAKURAMACHI_CENTRAL);
                assert_eq!(knz_core::time::parse_rfc3339(entry["published_at"].as_str().unwrap()), Some(last), "{case}");
                assert_eq!(sha256_hex(&public_files(&h).await[2].1), directory, "{case}");
                assert!(car_advice(&h, SAKURAMACHI_CENTRAL).await, "{case}");
                ok(station_change(&h, "withdraw").await);
            }
            assert_eq!((listed(&h).await, on_map(&h).await), (vec![aoba], vec![AOBA_NORTH.to_owned()]), "{case}");
            assert_eq!(refused(&station_change(&h, "withdraw").await), (409, "not_published".into()), "{case}");
            // It can come back without another upload.
            ok(station_change(&h, "publish").await);
            assert_eq!((listed(&h).await.len(), on_map(&h).await.len()), (2, 2), "{case}");
        }
    }
}

#[tokio::test]
async fn a_backup_from_before_there_were_revisions_takes_nothing_away() {
    for withdrawn in [false, true] {
        for package in [None, Some(new_export())] {
            let name = format!("legacy-backup-{withdrawn}-{}", package.is_some());
            let disk = Disk::new(&name);
            let h = Harness::start_with(Options { roll_out: true, ..disk.options() }).await;
            if withdrawn {
                ok(station_change(&h, "withdraw").await);
            }
            let backup = back_up(&disk, &format!("{name}-copy"));
            h.clock.advance_ms(60_000);
            publish_station(&h, package.unwrap_or_else(|| h.station(SAKURAMACHI_CENTRAL).package.clone())).await;
            let released = public_files(&h).await;
            drop(h);
            std::fs::remove_file(disk.data.join("private/release.json")).unwrap();
            let db = rusqlite::Connection::open(&backup.0).unwrap();
            db.execute("UPDATE publications SET report = json_remove(report, '$.revision', '$.withdrawal')", []).unwrap();
            drop(db);

            let h = with_database(&disk, &backup).await;
            recover(&h).await;
            assert!(public_files(&h).await == released, "{name}");
        }
    }
}

#[tokio::test]
async fn the_same_change_by_two_gateways_has_two_revisions() {
    let store = Arc::new(FaultyStore::default());
    let options = || Options { store: store.clone(), signer: signer(), roll_out: false, ..Options::default() };
    let (a, b) = (Harness::start_with(options()).await, Harness::start_with(options()).await);
    stick(&store, Some("private/release.json"));
    assert!(demo::roll_out(&a.gateway, a.station(SAKURAMACHI_CENTRAL), common::OPERATOR).await.is_err());
    assert_eq!(station_change(&a, "withdraw").await.status, 500);
    stick(&store, None);
    demo::roll_out(&b.gateway, b.station(SAKURAMACHI_CENTRAL), common::OPERATOR).await.unwrap();
    let [of_a, of_b] = [a.repo.last_publication(SAKURAMACHI_CENTRAL).await, b.repo.last_publication(SAKURAMACHI_CENTRAL).await].map(|p| p.unwrap().unwrap());
    assert_eq!((of_a.published_at_ms, &of_a.actor, &of_a.directory_sha256), (of_b.published_at_ms, &of_b.actor, &of_b.directory_sha256));
    assert_ne!(of_a.revision, of_b.revision);
    assert!(of_a.withdrawn_at_ms.is_some());

    let released = public_files(&b).await;
    for h in [&a, &b] {
        recover(h).await;
        assert!(public_files(h).await == released, "another gateway's publication stands");
        assert_eq!(listed(h).await.len(), 1);
    }
}

#[tokio::test]
async fn a_backup_does_not_publish_what_was_replaced_and_withdrawn() {
    for has_record in [true, false] {
        let name = format!("withdrawn-since-{has_record}");
        let disk = Disk::new(&name);
        let h = Harness::start_with(Options { roll_out: true, ..disk.options() }).await;
        let (old, old_sha) = (h.station(SAKURAMACHI_CENTRAL).package.clone(), package_sha(&h));
        upload_and_publish(&h, &calibration(&old_sha, 1)).await;
        let backup = back_up(&disk, &format!("{name}-copy"));
        h.clock.advance_ms(60_000);
        publish_station(&h, new_export()).await;
        ok(station_change(&h, "withdraw").await);
        let released = public_files(&h).await;
        drop(h);
        if !has_record {
            std::fs::remove_file(disk.data.join("private/release.json")).unwrap();
        }

        let h = with_database(&disk, &backup).await;
        for _ in 0..2 {
            // Nor in two steps: this database has nothing that is public.
            for operation in ["withdraw", "publish"] {
                assert_eq!(refused(&station_change(&h, operation).await), (409, "publish_overtaken".into()), "{name}: {operation}");
            }
            recover(&h).await;
            assert!(public_files(&h).await == released, "{name}");
        }
        // Nor after a release of something else.
        ok(h.admin("POST", &format!("/stations/{AOBA_NORTH}/publish"), None).await);
        assert_eq!(refused(&station_change(&h, "publish").await), (409, "publish_overtaken".into()), "{name}");
        // Uploaded again, it is meant.
        publish_station(&h, old).await;
        assert_eq!(listed(&h).await[1], (SAKURAMACHI_CENTRAL.to_owned(), old_sha), "{name}");
        // What was withdrawn here comes back without an upload.
        ok(station_change(&h, "withdraw").await);
        ok(station_change(&h, "publish").await);
        assert_eq!(listed(&h).await.len(), 2, "{name}");
    }
}

#[tokio::test]
async fn a_gateway_does_not_publish_what_another_withdrew() {
    let store = Arc::new(FaultyStore::default());
    let (a, b) = two_gateways(&store).await;
    publish_station(&b, new_export()).await;
    ok(station_change(&b, "withdraw").await);
    assert_eq!(refused(&station_change(&a, "publish").await), (409, "publish_overtaken".into()));
    assert_eq!(listed(&a).await.len(), 1);
    ok(station_change(&b, "publish").await);
    assert_eq!(listed(&a).await[1].1, sha256_hex(&new_export()));
}
