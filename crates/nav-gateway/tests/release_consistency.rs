//! A publish or a withdrawal happens whole or not at all: the catalog, the
//! world index, the publication and the audit log never disagree, and every
//! release is newer than the one before, whatever fails and whatever the
//! clock does.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{FaultyStore, Harness, Options, TempDb, AOBA_NORTH, OPERATOR, SAKURAMACHI_CENTRAL};
use nav_gateway::artifacts::world_index::{self, VerifyWorldError};
use nav_gateway::clock::Clock;
use nav_gateway::demo;
use nav_gateway::repo::{MemoryRepository, Repository, SqliteRepository};
use nav_gateway::sha256_hex;
use nav_gateway::signing::{verify_catalog, CatalogSigner};
use nav_gateway::upstream::mock::Fault;

const INDEX: &str = "/cdn/world/index.json";
const CATALOG: &str = "/cdn/catalog.json";
const DIRECTORY: &str = "/cdn/stations/aoba-north/directory.json";

/// The released station ids and timestamp. Panics unless the catalog, the
/// world index and the live publications name the same stations.
async fn released(h: &Harness) -> (Vec<String>, i64) {
    let catalog = verify_catalog(&h.get(CATALOG).await.body, &h.trusted).unwrap();
    let index = world_index::verify(&h.get(INDEX).await.body, &h.trusted, None).unwrap();
    let listed: Vec<String> = catalog["stations"].as_array().unwrap().iter().map(|s| s["station_id"].as_str().unwrap().to_owned()).collect();
    assert_eq!(index.stations.iter().map(|s| s.station_id.clone()).collect::<Vec<_>>(), listed);
    assert_eq!(catalog["generated_at"], index.catalog_generated_at.as_str());
    for station in h.repo.stations().await.unwrap() {
        assert_eq!(h.repo.publication(&station.id).await.unwrap().is_some(), listed.contains(&station.id), "{}", station.id);
    }
    (listed, knz_core::time::parse_rfc3339(&index.catalog_generated_at).unwrap())
}

/// Everything a failed release must leave as it was.
async fn everything(h: &Harness) -> impl PartialEq + std::fmt::Debug {
    let mut files = Vec::new();
    for path in [CATALOG, INDEX, DIRECTORY] {
        let reply = h.get(path).await;
        files.push((reply.status, reply.text()));
    }
    (files, h.repo.publication(AOBA_NORTH).await.unwrap(), h.audit("").await)
}

async fn change(h: &Harness, operation: &str) -> u16 {
    h.admin("POST", &format!("/stations/{AOBA_NORTH}/{operation}"), None).await.status
}

#[tokio::test]
async fn a_failed_store_write_changes_nothing() {
    let store = Arc::new(FaultyStore::default());
    let h = Harness::start_with(Options { store: store.clone(), ..Options::default() }).await;
    for (operation, broken) in [
        ("withdraw", "world/index.json"),
        ("withdraw", "catalog.json"),
        ("publish", "stations/aoba-north/directory.json"),
        ("publish", "world/index.json"),
        ("publish", "catalog.json"),
    ] {
        h.clock.advance_ms(60_000);
        let before = everything(&h).await;
        *store.unwritable.lock().unwrap() = Some(broken.to_owned());
        assert_eq!(change(&h, operation).await, 500, "{operation}, {broken}");
        *store.unwritable.lock().unwrap() = None;
        assert_eq!(everything(&h).await, before, "{operation}, {broken}");
        assert_eq!(released(&h).await.0, [AOBA_NORTH, SAKURAMACHI_CENTRAL]);
    }
    // The same request works once the store does.
    assert_eq!(change(&h, "withdraw").await, 200);
    assert_eq!(released(&h).await.0, [SAKURAMACHI_CENTRAL]);
    assert_eq!(change(&h, "publish").await, 200);
    assert_eq!(released(&h).await.0, [AOBA_NORTH, SAKURAMACHI_CENTRAL]);
}

#[tokio::test]
async fn a_failed_first_publish_leaves_no_files() {
    let store = Arc::new(FaultyStore::default());
    let h = Harness::start_with(Options { store: store.clone(), roll_out: false, ..Options::default() }).await;
    *store.unwritable.lock().unwrap() = Some("catalog.json".to_owned());
    assert!(demo::roll_out(&h.gateway, h.station(AOBA_NORTH), OPERATOR).await.is_err());
    for path in [CATALOG, INDEX, DIRECTORY] {
        assert_eq!(h.get(path).await.status, 404, "{path}");
    }
}

#[tokio::test]
async fn a_change_that_cannot_be_audited_does_not_happen() {
    let db = TempDb::new("unaudited");
    let h = Harness::start_with(Options { repo: Arc::new(SqliteRepository::open(&db.0).unwrap()), ..Options::default() }).await;
    let sql = rusqlite::Connection::open(&db.0).unwrap();
    for (operation, action) in [("withdraw", "publish.withdrawn"), ("publish", "publish.succeeded")] {
        h.clock.advance_ms(60_000);
        let before = everything(&h).await;
        sql.execute_batch(&format!("CREATE TRIGGER broken BEFORE INSERT ON audit_log WHEN NEW.action = '{action}' BEGIN SELECT RAISE(ABORT, 'injected'); END"))
            .unwrap();
        assert_eq!(change(&h, operation).await, 500, "{operation}");
        sql.execute_batch("DROP TRIGGER broken").unwrap();
        assert_eq!(everything(&h).await, before, "{operation}");
        released(&h).await;

        let entries = h.audit(&format!("?action={action}")).await.len();
        assert_eq!(change(&h, operation).await, 200, "{operation} can be tried again");
        released(&h).await;
        assert_eq!(h.audit(&format!("?action={action}")).await.len(), entries + 1);
    }
    assert!(h.admin("GET", "/audit", None).await.json()["chain_intact"].as_bool().unwrap());
}

/// Reads the released files as fast as it can while `operation` runs.
async fn watch(h: &Harness, operation: &str) -> (u16, Vec<(&'static str, Vec<u8>, bool)>) {
    let mut seen = Vec::new();
    let running = change(h, operation);
    tokio::pin!(running);
    loop {
        for path in [DIRECTORY, INDEX, CATALOG] {
            let read = async {
                let body = h.get(path).await.body;
                // Read after the file: what it says must be on record by now.
                (path, body, h.repo.publication(AOBA_NORTH).await.unwrap().is_some())
            };
            tokio::pin!(read);
            tokio::select! {
                biased;
                observation = &mut read => seen.push(observation),
                status = &mut running => return (status, seen),
            }
        }
    }
}

#[tokio::test]
async fn nobody_reads_a_release_before_it_is_on_record() {
    let db = TempDb::new("unrecorded");
    let store = Arc::new(FaultyStore::default());
    let h = Harness::start_with(Options { repo: Arc::new(SqliteRepository::open(&db.0).unwrap()), store: store.clone(), ..Options::default() }).await;
    *store.delay.lock().unwrap() = Duration::from_millis(50);
    let sql = rusqlite::Connection::open(&db.0).unwrap();
    for (operation, live_after) in [("withdraw", false), ("publish", true)] {
        h.clock.advance_ms(60_000);
        let before = [h.get(DIRECTORY).await.body, h.get(INDEX).await.body, h.get(CATALOG).await.body];
        sql.execute_batch("CREATE TRIGGER broken BEFORE INSERT ON audit_log BEGIN SELECT RAISE(ABORT, 'injected'); END").unwrap();
        let (status, seen) = watch(&h, operation).await;
        sql.execute_batch("DROP TRIGGER broken").unwrap();
        assert_eq!(status, 500, "{operation}");
        assert!(seen.iter().all(|(_, body, _)| before.contains(body)), "{operation}: a release that never happened was served");

        let (status, seen) = watch(&h, operation).await;
        assert_eq!(status, 200, "{operation}");
        let new: Vec<_> = seen.iter().filter(|(_, body, _)| !before.contains(body)).collect();
        assert!(!new.is_empty(), "{operation}: the release was watched going out");
        assert!(new.iter().all(|(_, _, live)| *live == live_after), "{operation}: served before it was on record");
    }
}

#[tokio::test]
async fn a_release_interrupted_after_it_was_recorded_is_finished_later() {
    for stuck in ["world/index.json", "catalog.json"] {
        for operation in ["withdraw", "publish"] {
            let store = Arc::new(FaultyStore::default());
            let h = Harness::start_with(Options { store: store.clone(), ..Options::default() }).await;
            let (_, before) = released(&h).await;
            *store.stuck.lock().unwrap() = Some(stuck.to_owned());
            assert_eq!(change(&h, operation).await, 500, "the files are not out yet");
            h.gateway.finish_release().await;
            *store.stuck.lock().unwrap() = None;
            h.gateway.refresh_all().await;
            let (listed, now) = released(&h).await;
            assert_eq!(listed.contains(&AOBA_NORTH.to_owned()), operation == "publish", "{operation}, {stuck}");
            assert!(now > before);
            // Finished once, and then left alone.
            h.clock.advance_ms(60_000);
            h.gateway.refresh_all().await;
            assert_eq!(released(&h).await.1, now);
        }
    }
}

/// The catalog must not point at a directory that is not there, whether the
/// interrupted release is finished by the next refresh or overtaken by another
/// station's publish.
#[tokio::test]
async fn an_interrupted_first_publish_gets_its_directory_before_it_is_listed() {
    let db = TempDb::new("directory");
    let repos: [Arc<dyn Repository>; 2] = [Arc::new(MemoryRepository::new()), Arc::new(SqliteRepository::open(&db.0).unwrap())];
    for (repo, overtaken) in repos.into_iter().zip([false, true]) {
        let store = Arc::new(FaultyStore::default());
        let h = Harness::start_with(Options { repo, store: store.clone(), roll_out: false, ..Options::default() }).await;
        *store.stuck.lock().unwrap() = Some("stations/aoba-north/directory.json".to_owned());
        assert!(demo::roll_out(&h.gateway, h.station(AOBA_NORTH), OPERATOR).await.is_err());
        h.gateway.refresh_all().await;
        for path in [CATALOG, INDEX, DIRECTORY] {
            assert_eq!(h.get(path).await.status, 404, "{path}: not listed while its directory cannot go out");
        }
        *store.stuck.lock().unwrap() = None;
        if overtaken {
            demo::roll_out(&h.gateway, h.station(SAKURAMACHI_CENTRAL), OPERATOR).await.unwrap();
            assert_eq!(released(&h).await.0, [AOBA_NORTH, SAKURAMACHI_CENTRAL]);
        } else {
            // What the directory was built from is gone.
            h.mock.set_fault(Fault::Unavailable);
            h.gateway.refresh_all().await;
            assert_eq!(released(&h).await.0, [AOBA_NORTH]);
        }
        let directory = h.get(DIRECTORY).await;
        assert_eq!(directory.status, 200);
        assert_eq!(sha256_hex(&directory.body), h.repo.publication(AOBA_NORTH).await.unwrap().unwrap().directory_sha256);
    }
}

#[tokio::test]
async fn a_gateway_that_lost_its_repository_still_releases_after_both_stored_documents() {
    let signer = || CatalogSigner::from_seed_hex(&"5a".repeat(32)).unwrap();
    let store = Arc::new(FaultyStore::default());
    let h = Harness::start_with(Options { store: store.clone(), signer: signer(), ..Options::default() }).await;
    h.clock.advance_ms(60_000);
    *store.stuck.lock().unwrap() = Some("catalog.json".to_owned());
    assert_eq!(change(&h, "withdraw").await, 500);
    *store.stuck.lock().unwrap() = None;
    let newest = world_index::verify(&h.get(INDEX).await.body, &h.trusted, None).unwrap().catalog_generated_at;
    let newest = knz_core::time::parse_rfc3339(&newest).unwrap();
    assert_eq!(newest, h.clock.now_ms(), "the index is out and the catalog is not");

    // The same store and key, nothing in the repository, and the clock a minute back.
    let fresh = Harness::start_with(Options { store, signer: signer(), ..Options::default() }).await;
    assert!(fresh.clock.now_ms() < newest);
    let (_, now) = released(&fresh).await;
    assert!(now > newest, "{now} is not after {newest}");
    assert!(world_index::verify(&fresh.get(INDEX).await.body, &fresh.trusted, Some(newest)).is_ok());
}

#[tokio::test]
async fn a_gateway_that_lost_its_repository_leaves_the_published_files_alone() {
    let h = Harness::start().await;
    let before = [h.get(INDEX).await.body, h.get(CATALOG).await.body];
    let fresh = Harness::start_with(Options { store: h.store.clone(), roll_out: false, ..Options::default() }).await;
    fresh.gateway.refresh_all().await;
    assert_eq!([fresh.get(INDEX).await.body, fresh.get(CATALOG).await.body], before);
}

#[tokio::test]
async fn every_release_is_newer_than_the_last_whatever_the_clock_does() {
    let h = Harness::start().await;
    let (_, mut newest) = released(&h).await;
    for (step_ms, operation) in [(-1_000, "withdraw"), (0, "publish"), (0, "publish"), (-3_600_000, "withdraw"), (1, "publish"), (7_200_000, "withdraw")] {
        let old = h.get(INDEX).await.body;
        h.clock.advance_ms(step_ms);
        assert_eq!(change(&h, operation).await, 200);
        let (_, now) = released(&h).await;
        assert!(now > newest, "{operation} after {step_ms} ms: {now} is not after {newest}");
        assert_eq!(world_index::verify(&old, &h.trusted, Some(now)).unwrap_err(), VerifyWorldError::Rollback);
        newest = now;
    }
    assert_eq!(newest, h.clock.now_ms(), "the clock is used again once it has caught up");
}

/// A release that failed may have been seen for a moment, so its timestamp is spent.
#[tokio::test]
async fn a_failed_release_does_not_lend_its_timestamp_to_the_next() {
    let store = Arc::new(FaultyStore::default());
    let h = Harness::start_with(Options { store: store.clone(), ..Options::default() }).await;
    let (_, before) = released(&h).await;
    *store.unwritable.lock().unwrap() = Some("catalog.json".to_owned());
    assert_eq!(change(&h, "withdraw").await, 500);
    *store.unwritable.lock().unwrap() = None;
    assert_eq!(change(&h, "publish").await, 200);
    assert_eq!(released(&h).await.1, before + 2);
}

#[tokio::test]
async fn a_station_published_again_is_live_even_if_the_clock_went_back() {
    let db = TempDb::new("republished");
    let repos: [Arc<dyn Repository>; 2] = [Arc::new(MemoryRepository::new()), Arc::new(SqliteRepository::open(&db.0).unwrap())];
    for repo in repos {
        let h = Harness::start_with(Options { repo, ..Options::default() }).await;
        h.clock.advance_ms(60_000);
        assert_eq!(change(&h, "withdraw").await, 200);
        h.clock.advance_ms(-3_600_000);
        assert_eq!(change(&h, "publish").await, 200);
        assert_eq!(released(&h).await.0, [AOBA_NORTH, SAKURAMACHI_CENTRAL]);
        // Another station's publish keeps it, and it can be withdrawn again.
        assert_eq!(h.admin("POST", &format!("/stations/{SAKURAMACHI_CENTRAL}/publish"), None).await.status, 200);
        assert_eq!(released(&h).await.0, [AOBA_NORTH, SAKURAMACHI_CENTRAL]);
        assert_eq!(change(&h, "withdraw").await, 200);
        assert_eq!(released(&h).await.0, [SAKURAMACHI_CENTRAL]);
    }
}

#[tokio::test]
async fn hanging_up_does_not_stop_a_change_half_way() {
    let store = Arc::new(FaultyStore::default());
    let h = Harness::start_with(Options { store: store.clone(), ..Options::default() }).await;
    let before = h.get(CATALOG).await.body;
    *store.delay.lock().unwrap() = Duration::from_millis(200);
    assert!(tokio::time::timeout(Duration::from_millis(300), change(&h, "withdraw")).await.is_err(), "hung up between the two files");
    // The catalog goes out last.
    for _ in 0..100 {
        if h.get(CATALOG).await.body != before {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(released(&h).await.0, [SAKURAMACHI_CENTRAL]);
    assert_eq!(h.audit("?action=publish.withdrawn").await.len(), 1);
}
