//! A publish or a withdrawal happens whole or not at all: the catalog, the
//! world index, the publication and the audit log never disagree, and every
//! release is newer than the one before, whatever fails and whatever the
//! clock does.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{FaultyStore, Harness, Options, AOBA_NORTH, OPERATOR, SAKURAMACHI_CENTRAL};
use nav_gateway::artifacts::world_index::{self, VerifyWorldError};
use nav_gateway::clock::Clock;
use nav_gateway::demo;
use nav_gateway::repo::{MemoryRepository, Repository, SqliteRepository};
use nav_gateway::signing::verify_catalog;

const INDEX: &str = "/cdn/world/index.json";
const CATALOG: &str = "/cdn/catalog.json";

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
    for path in [CATALOG, INDEX, "/cdn/stations/aoba-north/directory.json"] {
        let reply = h.get(path).await;
        files.push((reply.status, reply.text()));
    }
    (files, h.repo.publication(AOBA_NORTH).await.unwrap(), h.audit("").await)
}

async fn change(h: &Harness, operation: &str) -> u16 {
    h.admin("POST", &format!("/stations/{AOBA_NORTH}/{operation}"), None).await.status
}

struct TempDb(std::path::PathBuf);

impl TempDb {
    fn new(name: &str) -> Self {
        let db = Self(std::env::temp_dir().join(format!("nav-gateway-{name}-{}.db", std::process::id())));
        db.delete();
        db
    }

    fn delete(&self) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.0.display()));
        }
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        self.delete();
    }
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
        *store.broken.lock().unwrap() = Some(broken.to_owned());
        assert_eq!(change(&h, operation).await, 500, "{operation}, {broken}");
        *store.broken.lock().unwrap() = None;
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
    *store.broken.lock().unwrap() = Some("catalog.json".to_owned());
    assert!(demo::roll_out(&h.gateway, h.station(AOBA_NORTH), OPERATOR).await.is_err());
    for path in [CATALOG, INDEX, "/cdn/stations/aoba-north/directory.json"] {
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
    *store.broken.lock().unwrap() = Some("catalog.json".to_owned());
    assert_eq!(change(&h, "withdraw").await, 500);
    *store.broken.lock().unwrap() = None;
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
    *store.delay.lock().unwrap() = Duration::from_millis(200);
    assert!(tokio::time::timeout(Duration::from_millis(300), change(&h, "withdraw")).await.is_err(), "hung up between the two files");
    for _ in 0..100 {
        if h.repo.publication(AOBA_NORTH).await.unwrap().is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(released(&h).await.0, [SAKURAMACHI_CENTRAL]);
    assert_eq!(h.audit("?action=publish.withdrawn").await.len(), 1);
}
