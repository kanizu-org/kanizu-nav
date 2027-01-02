//! The rail jobs, offline: what is published, how often the operator is
//! asked, and that nothing ever goes backwards or holds up a lift outage.

mod common;

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use common::rail::{self, runner, Rail, ATTRIBUTION, INDEX, INK, PAPER, PAPER_LIVE};
use common::{FaultyStore, Harness, Options, TempDb, AOBA_NORTH, SAKURAMACHI_CENTRAL};
use knz_core::testkit::NOW_MS;
use knz_transit::live::UpstreamStatus;
use knz_transit::network::NetworkDoc;
use knz_transit::{DataMode, LiveDoc, Network};
use nav_gateway::clock::{Clock, ManualClock};
use nav_gateway::config::{PipelineConfig, TransitConfig};
use nav_gateway::gateway::Gateway;
use nav_gateway::repo::{MemoryRepository, Repository, SqliteRepository};
use nav_gateway::signing::{verify_in, CatalogSigner, SigningDomain, VerifyError};
use nav_gateway::store::{ArtifactKey, LocalFsStore, MemoryStore, SnapshotStore};
use nav_gateway::transit::{withdraw_rail_feed, FeedEntitlement, HostTier, TransitRunner};
use nav_gateway::upstream::UpstreamError;
use serde_json::{json, Value};

const SEED: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const BUSY: UpstreamError = UpstreamError::Unavailable(429);

async fn live(h: &Harness) -> LiveDoc {
    let reply = h.get(PAPER_LIVE).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    LiveDoc::parse(&reply.body).unwrap()
}

/// A gateway with timetables published and one good live poll.
async fn running(options: Options) -> (Harness, Arc<Rail>, Arc<TransitRunner>) {
    let h = Harness::start_with(options).await;
    let rail = Rail::public(h.clock.clone());
    let runner = runner(&h.gateway, &rail);
    runner.refresh_static().await.unwrap();
    runner.poll_live().await;
    (h, rail, runner)
}

fn entitlement() -> FeedEntitlement {
    rail::config(HostTier::Public, None).entitlements.remove(0)
}

/// A directory that is gone when the test is.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = Self(std::env::temp_dir().join(format!("nav-gateway-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&dir.0);
        dir
    }

    fn store(&self) -> Arc<dyn SnapshotStore> {
        Arc::new(LocalFsStore::new(&self.0))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The published network documents of Paper, by path.
async fn paper_networks(h: &Harness) -> BTreeMap<String, NetworkDoc> {
    let mut networks = BTreeMap::new();
    for key in h.store.rail_feed_keys().await.unwrap() {
        if matches!(&key, ArtifactKey::TransitNetwork(slug, _) if slug == "toei-paper") {
            let bytes = h.store.get(&key).await.unwrap().unwrap().bytes;
            let document = verify_in(SigningDomain::Transit, &bytes, &h.trusted).unwrap();
            networks.insert(key.path(), serde_json::from_value(document).unwrap());
        }
    }
    networks
}

/// Where a client that holds `network` puts the first train of `doc`.
fn seen_at<'a>(network: &'a NetworkDoc, doc: &LiveDoc) -> Option<&'a str> {
    Some(network.stations.get(usize::from(doc.trains[0].from))?.id.as_str())
}

fn no_stations() -> Options {
    Options { roll_out: false, ..Options::default() }
}

async fn until(what: &str, done: impl AsyncFn() -> bool) {
    for _ in 0..500 {
        if done().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{what} did not happen");
}

/// Both jobs run on their real timers here; the 20 s between polls is far longer than the test.
#[tokio::test(flavor = "multi_thread")]
async fn poll_rate_ignores_client_count() {
    let mut polls = Vec::new();
    for clients in [1, 1_000] {
        let h = &Harness::start_with(no_stations()).await;
        let rail = Rail::public(h.clock.clone());
        runner(&h.gateway, &rail).start();
        until("the first live document", async || h.get(PAPER_LIVE).await.status == 200).await;
        for _ in 0..clients / 50 {
            let replies = futures_util::future::join_all((0..50).map(|_| h.get(PAPER_LIVE))).await;
            assert!(replies.iter().all(|reply| reply.status == 200));
        }
        // Not even a request that misses reaches the operator.
        assert_eq!(h.get("/cdn/transit/live/toei-other.json").await.status, 404);
        polls.push((rail.poll_count(), rail.static_fetches.load(Ordering::SeqCst)));
    }
    assert_eq!(polls, [(1, 1), (1, 1)]);
}

/// The same timers on a virtual clock: 20 s ± 10 %, and on failure twice as
/// long each time, up to five minutes.
#[tokio::test(start_paused = true)]
async fn polls_keep_their_pace_and_back_off() {
    let clock = Arc::new(ManualClock::new(NOW_MS));
    let gateway =
        Gateway::new(Arc::new(MemoryRepository::new()), Arc::new(MemoryStore::new()), CatalogSigner::ephemeral(), clock.clone(), PipelineConfig::default());
    let rail = Rail::public(clock);
    runner(&Arc::new(gateway), &rail).start();
    let gaps = || -> Vec<u64> { rail.polls.lock().unwrap().windows(2).map(|pair| (pair[1] - pair[0]).as_secs_f64().round() as u64).collect() };

    tokio::time::sleep(Duration::from_secs(600)).await;
    let healthy = gaps();
    assert!((27..=33).contains(&healthy.len()) && healthy.iter().all(|gap| (18..=22).contains(gap)), "{healthy:?}");

    for error in [BUSY, UpstreamError::Unavailable(503)] {
        rail.fail_live(error);
        rail.polls.lock().unwrap().clear();
        tokio::time::sleep(Duration::from_secs(2_400)).await;
        let failing = gaps();
        for (gap, expected) in failing.iter().zip([40, 80, 160, 300, 300, 300]) {
            assert!((expected * 9 / 10..=(expected * 11 / 10).min(300)).contains(gap), "{failing:?}");
        }
        assert!(failing.len() >= 6, "{failing:?}");

        // One good answer and the pace is back.
        rail.set_trains(vec![]).unwrap();
        tokio::time::sleep(Duration::from_secs(300)).await;
        rail.polls.lock().unwrap().clear();
        tokio::time::sleep(Duration::from_secs(200)).await;
        assert!(gaps().len() >= 7 && gaps().iter().all(|gap| (18..=22).contains(gap)), "{:?}", gaps());
    }
    assert_eq!(rail.static_fetches.load(Ordering::SeqCst), 1, "live trouble does not fetch timetables");
}

#[tokio::test]
async fn live_seq_never_goes_back() {
    async fn next(h: &Harness, runner: &TransitRunner, last: &mut (u64, i64)) {
        runner.poll_live().await;
        let doc = live(h).await;
        let stamp = (doc.live_seq, doc.generated_at_unix_ms);
        assert!(stamp.0 > last.0 && stamp.1 > last.1, "{stamp:?} after {last:?}");
        *last = stamp;
    }
    let db = TempDb::new("live-seq");
    let root = std::env::temp_dir().join(format!("nav-gateway-live-seq-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let sqlite = || -> Arc<dyn Repository> { Arc::new(SqliteRepository::open(&db.0).unwrap()) };
    let empty = || -> Arc<dyn SnapshotStore> { Arc::new(MemoryStore::new()) };
    let files = || -> Arc<dyn SnapshotStore> { Arc::new(LocalFsStore::new(&root)) };
    let signer = || CatalogSigner::from_seed_hex(SEED).unwrap();

    let mut last = (0, 0);
    // The database survives and the files do not; then both; then only the files.
    let fresh: Arc<dyn Repository> = Arc::new(MemoryRepository::new());
    for (repo, store) in [(sqlite(), empty()), (sqlite(), empty()), (sqlite(), files()), (fresh, files())] {
        let (h, rail, runner) = running(Options { repo, store, signer: signer(), ..no_stations() }).await;
        for _ in 0..3 {
            next(&h, &runner, &mut last).await;
        }
        // Failed polls, refused documents and a clock that steps back count on too.
        rail.fail_live(BUSY);
        next(&h, &runner, &mut last).await;
        rail.set_trains(vec![json!({ "odpt:fromStation": "unknown" })]).unwrap_err();
        next(&h, &runner, &mut last).await;
        h.clock.advance_ms(-3_600_000);
        next(&h, &runner, &mut last).await;
    }
    assert!(last.0 >= 28, "{last:?}");
    std::fs::remove_dir_all(&root).unwrap();
}

/// The number is on record before the bytes go out, so a write that fails
/// costs a number and never gives one away twice.
#[tokio::test]
async fn a_failed_write_skips_a_live_seq() {
    let store = Arc::new(FaultyStore::default());
    let (h, _, runner) = running(Options { store: store.clone(), ..no_stations() }).await;
    let before = live(&h).await;
    for fault in [&store.unwritable, &store.stuck] {
        *fault.lock().unwrap() = Some("transit/live/toei-paper.json".into());
        runner.poll_live().await;
        *fault.lock().unwrap() = None;
        assert_eq!(live(&h).await, before);
    }
    let ink = LiveDoc::parse(&h.get("/cdn/transit/live/toei-ink.json").await.body).unwrap();
    assert_eq!(ink.live_seq, 3, "one railway's trouble does not stop the other");
    runner.poll_live().await;
    assert_eq!((before.live_seq, live(&h).await.live_seq), (1, 4));
}

#[tokio::test]
async fn half_bad_document_is_refused() {
    let (h, rail, runner) = running(no_stations()).await;
    let good = live(&h).await;
    assert_eq!((good.trains.len(), good.trains[0].observed_at_unix_ms, good.upstream), (1, NOW_MS, UpstreamStatus::Ok));

    h.clock.advance_ms(20_000);
    let mut lost = rail.train(PAPER, "P2");
    lost["odpt:fromStation"] = json!("odpt.Station:Toei.Paper.Nowhere");
    // Ink's own good rows do not make up for Paper's bad ones, nor suffer from them.
    let ink = vec![rail.train(INK, "P1"); 5];
    rail.set_trains([vec![rail.train(PAPER, "P1"), lost.clone(), lost.clone()], ink.clone()].concat()).unwrap();
    runner.poll_live().await;
    let refused = live(&h).await;
    assert_eq!((&refused.trains, &refused.notices), (&good.trains, &good.notices), "old trains, seen when they were seen");
    assert_eq!(refused.upstream, UpstreamStatus::Degraded);
    assert_eq!(LiveDoc::parse(&h.get("/cdn/transit/live/toei-ink.json").await.body).unwrap().trains.len(), 5);

    // Exactly half is still a document.
    rail.set_trains([vec![rail.train(PAPER, "P1"), lost], ink].concat()).unwrap();
    runner.poll_live().await;
    let accepted = live(&h).await;
    assert_eq!((accepted.trains.len(), accepted.trains[0].observed_at_unix_ms, accepted.upstream), (1, NOW_MS + 20_000, UpstreamStatus::Ok));
}

#[tokio::test]
async fn a_failed_poll_keeps_the_old_sightings() {
    let (h, rail, runner) = running(no_stations()).await;
    let good = live(&h).await;
    for (failures, error) in [BUSY, UpstreamError::Timeout, UpstreamError::Decode("ODPT")].into_iter().enumerate() {
        rail.fail_live(error);
        h.clock.advance_ms(20_000);
        let wait = runner.poll_live().await.as_secs();
        assert!(wait >= 36 << failures, "{wait}");
        let down = live(&h).await;
        assert_eq!((down.upstream, &down.trains), (UpstreamStatus::Down, &good.trains));
        assert_eq!((down.live_seq, down.generated_at_unix_ms), (good.live_seq + 1 + failures as u64, h.clock.now_ms()));
    }
    rail.set_trains(vec![rail.train(PAPER, "P1")]).unwrap();
    assert!(runner.poll_live().await <= Duration::from_secs(22));
    assert_eq!(live(&h).await.upstream, UpstreamStatus::Ok);
}

#[tokio::test(flavor = "multi_thread")]
async fn slow_rail_feed_does_not_delay_overlay() {
    let h = Harness::start().await;
    let rail = Rail::public(h.clock.clone());
    let overlay_seq = async || h.get("/cdn/stations/sakuramachi-central/overlay.json").await.json()["overlay_seq"].as_u64().unwrap();
    let refresh = async || tokio::time::timeout(Duration::from_secs(5), h.gateway.refresh_all()).await.expect("the overlay does not wait for trains");

    // Timetables hang, then live trains do.
    let closed = rail.gate.write().await;
    runner(&h.gateway, &rail).start();
    until("the timetable request", async || rail.static_fetches.load(Ordering::SeqCst) == 1).await;
    let before = overlay_seq().await;
    refresh().await;
    assert_eq!(overlay_seq().await, before + 1);
    assert_eq!(rail.poll_count(), 0, "no poll is spent without a timetable");
    drop(closed);

    until("the first live document", async || h.get(PAPER_LIVE).await.status == 200).await;
    let _closed = rail.gate.write().await;
    let stalled = runner(&h.gateway, &rail);
    stalled.restore().await.unwrap();
    let polls = rail.poll_count();
    let poll = tokio::spawn(async move { stalled.poll_live().await });
    until("the live request", async || rail.poll_count() > polls).await;
    refresh().await;
    assert_eq!(overlay_seq().await, before + 2);
    // An operator's outage goes out at once as well.
    let outage = json!({ "kind": "outage", "asset_id": "ev-a", "status": "out_of_service", "reason": "Door fault" });
    assert_eq!(h.admin("POST", "/stations/sakuramachi-central/overrides", Some(outage)).await.status, 200);
    assert_eq!(overlay_seq().await, before + 3);
    assert!(!poll.is_finished(), "the rail feed was hanging all along");
}

#[tokio::test]
async fn static_documents_are_signed_and_listed() {
    let (h, _, _) = running(no_stations()).await;
    let today = nav_gateway::clock::rfc3339(NOW_MS + 9 * 3_600_000 - 3 * 3_600_000)[..10].to_owned();
    let index = h.get(INDEX).await;
    let listed: Vec<String> = index.json()["railways"][0]["service_dates"].as_array().unwrap().iter().map(|d| d.as_str().unwrap().to_owned()).collect();
    assert_eq!((listed.len(), &listed[0]), (2, &today), "today and tomorrow; yesterday's service is over");
    // Byte for byte what the web client's README (slice 1.5) documents, without the spaces.
    let line = |slug: &str, railway: &str| {
        format!(r#"{{"slug":"{slug}","railway":"{railway}","service_dates":["{}","{}"],"attribution_id":"{ATTRIBUTION}"}}"#, listed[0], listed[1])
    };
    assert_eq!(index.text(), format!(r#"{{"schema":"transit-index.v1","railways":[{},{}]}}"#, line("toei-ink", INK), line("toei-paper", PAPER)));

    let calibration = ArtifactKey::transit_calibration(&"ab".repeat(32)).unwrap();
    // Published from slice 2.5 on; the envelope and the route are the ones it will use.
    let signer = CatalogSigner::ephemeral();
    h.store.put(&calibration, signer.sign_in(SigningDomain::Transit, &json!({ "schema": "transit-calibration.v1" })).unwrap().into()).await.unwrap();
    let mut signed = vec![(h.get(&format!("/cdn/{}", calibration.path())).await, signer.trusted_keys())];

    let published = h.store.rail_feed_keys().await.unwrap();
    let networks: Vec<&ArtifactKey> = published.iter().filter(|key| matches!(key, ArtifactKey::TransitNetwork(..))).collect();
    assert_eq!(networks.len(), 6, "yesterday, today and tomorrow for two railways");
    for key in networks {
        let reply = h.get(&format!("/cdn/{}", key.path())).await;
        let document = verify_in(SigningDomain::Transit, &reply.body, &h.trusted).unwrap();
        let network = Network::new(serde_json::from_value::<NetworkDoc>(document).unwrap(), DataMode::Production).unwrap();
        assert!(key.path().ends_with(&format!("/{}.json", network.service_date())));
        assert_eq!((network.services().len(), network.doc().source.attribution_id.as_str()), (1, ATTRIBUTION));
        signed.push((reply, h.trusted.clone()));
    }
    for (reply, trusted) in signed {
        assert!(verify_in(SigningDomain::Transit, &reply.body, &trusted).is_ok());
        assert_eq!(reply.json().as_object().unwrap().keys().collect::<Vec<_>>(), ["signature", "transit"]);
        for other in [SigningDomain::Catalog, SigningDomain::World] {
            assert_eq!(verify_in(other, &reply.body, &trusted), Err(VerifyError::Malformed), "{other:?}");
            let renamed: Value = json!({ other.member(): reply.json()["transit"], "signature": reply.json()["signature"] });
            assert_eq!(verify_in(other, &serde_json::to_vec(&renamed).unwrap(), &trusted), Err(VerifyError::BadSignature), "{other:?}");
        }
    }
    // Live trains are plain documents.
    assert!(h.get(PAPER_LIVE).await.json().get("signature").is_none());
}

#[tokio::test]
async fn a_new_day_replaces_the_old_files() {
    let (h, rail, runner) = running(no_stations()).await;
    let dates = async || -> Vec<String> {
        let keys = h.store.rail_feed_keys().await.unwrap();
        let mut paths: Vec<String> = keys.iter().map(ArtifactKey::path).filter(|path| path.contains("network/toei-paper")).collect();
        paths.sort();
        paths
    };
    let first = dates().await;
    h.clock.advance_ms(86_400_000);
    rail.set_lines(&[PAPER], &["A", "B"]);
    runner.refresh_static().await.unwrap();
    assert_eq!(dates().await.len(), 3);
    assert_eq!(dates().await[..2], first[1..]);
    // A railway that left the feed is gone too. An unchanged one keeps its trains.
    for gone in [first[0].as_str(), "transit/live/toei-ink.json"] {
        assert_eq!(h.get(&format!("/cdn/{gone}")).await.status, 404, "{gone}");
    }
    assert_eq!(live(&h).await.trains.len(), 1);

    // A failed fetch leaves everything as it is.
    rail.fail_static(BUSY);
    h.clock.advance_ms(86_400_000);
    assert!(runner.refresh_static().await.is_err());
    assert_eq!(dates().await[..2], first[1..]);
}

#[tokio::test]
async fn a_restart_during_an_outage_keeps_the_timetables_and_sightings() {
    let (repo, store): (Arc<dyn Repository>, Arc<dyn SnapshotStore>) = (Arc::new(MemoryRepository::new()), Arc::new(MemoryStore::new()));
    let signer = || CatalogSigner::from_seed_hex(SEED).unwrap();
    let options = || Options { repo: repo.clone(), store: store.clone(), signer: signer(), ..no_stations() };
    let good = live(&running(options()).await.0).await;

    let h = Harness::start_with(options()).await;
    let rail = Rail::public(h.clock.clone());
    rail.fail_static(UpstreamError::Unreachable);
    rail.fail_live(UpstreamError::Unreachable);
    let restarted = runner(&h.gateway, &rail);
    assert_eq!(h.get(INDEX).await.status, 404, "nobody has vouched for it yet");
    let index = store.get(&ArtifactKey::TransitIndex).await.unwrap().unwrap().bytes;
    restarted.restore().await.unwrap();
    assert!(restarted.refresh_static().await.is_err());
    restarted.poll_live().await;
    let down = live(&h).await;
    assert_eq!((down.upstream, &down.trains, down.live_seq), (UpstreamStatus::Down, &good.trains, good.live_seq + 1));
    assert_eq!(h.get(INDEX).await.body, index);
    // The feed's live half comes back first.
    rail.set_trains(vec![rail.train(PAPER, "P1")]).unwrap();
    restarted.poll_live().await;
    assert_eq!(live(&h).await.upstream, UpstreamStatus::Ok);

    // Another feed, or another signing key, inherits nothing.
    let credit = FeedEntitlement { attribution_id: "another-credit".into(), ..entitlement() };
    TransitRunner::new(h.gateway.clone(), rail.clone(), &credit).restore().await.unwrap();
    assert!(store.rail_feed_keys().await.unwrap().is_empty());
    running(options()).await;
    let rekeyed = Harness::start_with(Options { signer: CatalogSigner::ephemeral(), ..options() }).await;
    runner(&rekeyed.gateway, &rail).restore().await.unwrap();
    assert!(store.rail_feed_keys().await.unwrap().is_empty());
}

#[tokio::test]
async fn switching_the_feed_off_leaves_indoor_guidance_alone() {
    let (h, _, _) = running(Options::default()).await;
    let calibration = ArtifactKey::transit_calibration(&"ab".repeat(32)).unwrap();
    h.store.put(&calibration, "{}".into()).await.unwrap();
    let mut indoor = vec!["/cdn/catalog.json".to_owned(), "/cdn/world/index.json".to_owned(), format!("/cdn/{}", calibration.path())];
    for id in [SAKURAMACHI_CENTRAL, AOBA_NORTH] {
        indoor.extend([format!("/cdn/stations/{id}/directory.json"), format!("/cdn/stations/{id}/overlay.json")]);
    }
    let read = async || {
        let mut bodies = Vec::new();
        for path in &indoor {
            let reply = h.get(path).await;
            assert_eq!(reply.status, 200, "{path}");
            bodies.push(reply.body);
        }
        bodies
    };
    let before = read().await;
    let rail_files = h.store.rail_feed_keys().await.unwrap();
    assert_eq!(rail_files.len(), 9);

    withdraw_rail_feed(h.store.as_ref()).await.unwrap();
    for key in rail_files {
        assert_eq!(h.get(&format!("/cdn/{}", key.path())).await.status, 404, "{}", key.path());
    }
    assert!(read().await == before);
    h.gateway.refresh_all().await;
    assert_eq!(h.get(PAPER_LIVE).await.status, 404);
}

/// Off and on again, each time in a new process without a database: clients
/// that were there all along must accept the first document after it.
#[tokio::test]
async fn a_feed_that_returns_continues_its_live_seq() {
    let dir = TempDir::new("returning-feed");
    let options = || Options { store: dir.store(), signer: CatalogSigner::from_seed_hex(SEED).unwrap(), ..no_stations() };
    let mut last = (0, 0);
    for _ in 0..3 {
        let (h, _, runner) = running(options()).await;
        for _ in 0..4 {
            let doc = live(&h).await;
            assert!(doc.live_seq > last.0 && doc.generated_at_unix_ms > last.1, "{} after {}", doc.live_seq, last.0);
            last = (doc.live_seq, doc.generated_at_unix_ms);
            runner.poll_live().await;
        }
        last = (live(&h).await.live_seq, live(&h).await.generated_at_unix_ms);

        let off = Harness::start_with(options()).await;
        withdraw_rail_feed(off.store.as_ref()).await.unwrap();
        assert!(off.store.rail_feed_keys().await.unwrap().is_empty());
        assert_eq!(off.get(PAPER_LIVE).await.status, 404);
    }
    assert_eq!(last.0, 15, "no number was given out twice, and none was lost");
}

/// Two gateways on one database and one directory. The first takes its
/// number and is then held up on its way to publishing the document.
#[tokio::test(flavor = "multi_thread")]
async fn concurrent_gateways_never_serve_an_older_live_document() {
    let (db, dir) = (TempDb::new("two-gateways"), TempDir::new("two-gateways"));
    let slow = Arc::new(FaultyStore::over(dir.store()));
    let options = |store: Arc<dyn SnapshotStore>| Options {
        repo: Arc::new(SqliteRepository::open(&db.0).unwrap()),
        store,
        signer: CatalogSigner::from_seed_hex(SEED).unwrap(),
        ..no_stations()
    };
    let (_first, _, delayed) = running(options(slow.clone())).await;
    let (h, _, prompt) = running(options(dir.store())).await;
    *slow.delay.lock().unwrap() = Duration::from_millis(60);

    let mut last = live(&h).await.live_seq;
    let before = last;
    for _ in 0..3 {
        let held_up = {
            let delayed = delayed.clone();
            tokio::spawn(async move { delayed.poll_live().await })
        };
        tokio::time::sleep(Duration::from_millis(30)).await;
        let others = {
            let prompt = prompt.clone();
            tokio::spawn(async move {
                for _ in 0..2 {
                    prompt.poll_live().await;
                }
            })
        };
        while !(held_up.is_finished() && others.is_finished()) {
            let seq = live(&h).await.live_seq;
            assert!(seq >= last, "{seq} was served after {last}");
            last = seq;
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }
    assert_eq!(live(&h).await.live_seq, before + 9, "every poll was published");
}

/// A network may be cached until its service day is over, and live trains
/// name stations by position, so a position may never change its meaning.
#[tokio::test]
async fn a_new_station_list_keeps_every_published_position() {
    let (h, rail, runner) = running(no_stations()).await;
    let cached = paper_networks(&h).await;
    let station = |name: &str| format!("odpt.Station:Toei.Paper.{name}");

    // In front of A, then without B, then off for a while and back with another order.
    for (day, stops) in [(0, ["New", "A"]), (1, ["New", "A"]), (1, ["C", "A"])] {
        h.clock.advance_ms(day * 86_400_000);
        rail.set_lines(&[PAPER], &stops);
        rail.set_trains(vec![rail.train(PAPER, "P1")]).unwrap();
        if stops[0] == "C" {
            withdraw_rail_feed(h.store.as_ref()).await.unwrap();
        }
        runner.refresh_static().await.unwrap();
        runner.poll_live().await;
        let doc = live(&h).await;
        assert_eq!((doc.upstream, doc.trains.len()), (UpstreamStatus::Ok, 1));
        for network in cached.values().chain(paper_networks(&h).await.values()) {
            assert_eq!(seen_at(network, &doc), Some(station("A").as_str()), "{}", network.service_date);
        }
    }
    let ids: Vec<String> = paper_networks(&h).await.values().next_back().unwrap().stations.iter().map(|s| s.id.to_string()).collect();
    assert_eq!(ids, ["A", "B", "New", "C"].map(station));

    // A client with an old list finds nobody at a station it does not know.
    let mut train = rail.train(PAPER, "P1");
    train["odpt:fromStation"] = json!(station("C"));
    rail.set_trains(vec![train]).unwrap();
    runner.poll_live().await;
    let doc = live(&h).await;
    assert!(cached.values().all(|network| seen_at(network, &doc).is_none()));
    assert!(paper_networks(&h).await.values().all(|network| seen_at(network, &doc) == Some(station("C").as_str())));
}

/// The store fails between two files: some networks are new, the index and
/// the runner's own copy are not.
#[tokio::test]
async fn a_half_published_timetable_never_moves_a_train() {
    for stuck in ["transit/index.json".to_owned(), String::new()] {
        let store = Arc::new(FaultyStore::default());
        let (h, rail, runner) = running(Options { store: store.clone(), ..no_stations() }).await;
        let before = paper_networks(&h).await;
        let index = h.get(INDEX).await.body;
        let stuck = if stuck.is_empty() { before.keys().nth(1).unwrap().clone() } else { stuck };
        *store.stuck.lock().unwrap() = Some(stuck.clone());
        rail.set_lines(&[PAPER, INK], &["New", "A", "B"]);
        runner.refresh_static().await.unwrap_err();
        let after = paper_networks(&h).await;
        assert!(before != after, "{stuck}: some files were replaced");

        let agree = async |stage: &str| {
            let doc = live(&h).await;
            assert_eq!((doc.upstream, doc.trains.len()), (UpstreamStatus::Ok, 1));
            for network in before.values().chain(paper_networks(&h).await.values()) {
                assert_eq!(seen_at(network, &doc), Some("odpt.Station:Toei.Paper.A"), "{stuck}, {stage}");
            }
        };
        runner.poll_live().await;
        agree("after the failure").await;
        assert_eq!(h.get(INDEX).await.body, index);

        // A restart finds the same mixture, and its own index does not get through either.
        let _ = runner.restore().await;
        runner.poll_live().await;
        agree("after a restart").await;

        *store.stuck.lock().unwrap() = None;
        runner.refresh_static().await.unwrap();
        runner.poll_live().await;
        agree("repaired").await;
    }
}

/// Paths of everything in the store that belongs to a rail feed.
async fn rail_paths(store: &dyn SnapshotStore) -> Vec<String> {
    store.rail_feed_keys().await.unwrap().iter().map(|key| format!("/cdn/{}", key.path())).collect()
}

/// The files of a feed that is off cannot be removed. They are not served all the same.
#[tokio::test]
async fn a_disabled_feed_is_not_served_from_a_read_only_store() {
    let store = Arc::new(FaultyStore::default());
    let options = || Options { store: store.clone(), signer: CatalogSigner::from_seed_hex(SEED).unwrap(), ..Options::default() };
    let (on, _, _) = running(options()).await;
    let calibration = ArtifactKey::transit_calibration(&"ab".repeat(32)).unwrap();
    store.put(&calibration, "{}".into()).await.unwrap();
    let files = rail_paths(store.as_ref()).await;
    for path in &files {
        assert_eq!(on.get(path).await.status, 200, "{path}");
    }

    *store.read_only.lock().unwrap() = true;
    let off = Harness::start_with(Options { roll_out: false, ..options() }).await;
    withdraw_rail_feed(off.store.as_ref()).await.unwrap_err();
    assert_eq!(rail_paths(store.as_ref()).await.len(), files.len(), "every file is still there");
    for path in &files {
        let reply = off.request("GET", path, &[("if-none-match", "*")], None).await;
        assert_eq!((reply.status, reply.error_code().as_str()), (404, "not_found"), "{path}");
    }
    let indoor = ["/cdn/catalog.json", "/cdn/world/index.json", "/cdn/stations/aoba-north/directory.json", "/cdn/stations/aoba-north/overlay.json"];
    for path in indoor.into_iter().chain([format!("/cdn/{}", calibration.path()).as_str()]) {
        assert_eq!(off.get(path).await.status, 200, "{path}");
    }

    // With the feed on, a store that cannot be written is still good for reading.
    let on = Harness::start_with(Options { roll_out: false, ..options() }).await;
    runner(&on.gateway, &Rail::public(on.clock.clone())).restore().await.unwrap_err();
    assert_eq!(on.get(PAPER_LIVE).await.status, 200);
}

/// Same host, same credit, another operator: the signature and the source of
/// the old files still look right.
#[tokio::test]
async fn another_operator_inherits_nothing() {
    for read_only in [false, true] {
        let store = Arc::new(FaultyStore::default());
        let options = || Options { store: store.clone(), signer: CatalogSigner::from_seed_hex(SEED).unwrap(), ..no_stations() };
        running(options()).await;
        let files = rail_paths(store.as_ref()).await;
        *store.read_only.lock().unwrap() = read_only;

        let h = Harness::start_with(options()).await;
        let rail = Rail::public(h.clock.clone());
        rail.fail_static(UpstreamError::Unreachable);
        let other = FeedEntitlement { operator: "odpt.Operator:Other".into(), ..entitlement() };
        let other = TransitRunner::new(h.gateway.clone(), rail.clone(), &other);
        assert_eq!(other.restore().await.is_err(), read_only);
        other.refresh_static().await.unwrap_err();
        other.poll_live().await;
        for path in &files {
            assert_eq!(h.get(path).await.status, 404, "{path}");
        }
        assert_eq!(rail_paths(store.as_ref()).await.len(), if read_only { files.len() } else { 0 });
    }
}

/// The same railway from another feed: its old sightings are not carried over, its numbers are.
#[tokio::test]
async fn another_feed_takes_a_railway_over_without_its_trains() {
    let store: Arc<dyn SnapshotStore> = Arc::new(MemoryStore::new());
    let options = || Options { store: store.clone(), ..no_stations() };
    let (h, rail, _) = running(options()).await;
    let old = live(&h).await;
    let credit = FeedEntitlement { attribution_id: "another-credit".into(), ..entitlement() };
    let other = TransitRunner::new(h.gateway.clone(), rail.clone(), &credit);
    other.refresh_static().await.unwrap();
    assert_eq!(h.get(PAPER_LIVE).await.status, 404);
    rail.fail_live(BUSY);
    other.poll_live().await;
    let doc = live(&h).await;
    assert_eq!((doc.trains.len(), doc.live_seq), (0, old.live_seq + 1));
}

#[test]
fn the_config_file_names_every_dataset_and_never_a_key() {
    let datasets = ["railway", "station", "train_timetable", "gtfs", "train", "train_information"];
    let entitlement = |dataset: &&str| {
        json!({ "id": format!("paper-{dataset}"), "tier": "public", "operator": "odpt.Operator:Toei", "dataset": dataset, "licence": "test-only",
            "attribution_id": "paper", "may_redistribute_normalized": true, "checked_on": "2029-01-01" })
    };
    let file = json!({ "entitlements": datasets.iter().map(entitlement).collect::<Vec<_>>(), "gtfs_path": "calendar.zip", "rollover_s": 10_800 });
    let parse = |file: &Value| TransitConfig::parse(file.to_string().as_bytes(), None);
    assert!(parse(&file).unwrap().switched_on());

    let mut refused = file.clone();
    refused["entitlements"][4]["may_redistribute_normalized"] = json!(false);
    assert!(!parse(&refused).unwrap().switched_on());
    let mut removed = file.clone();
    removed["entitlements"].as_array_mut().unwrap().pop();
    assert!(!parse(&removed).unwrap().switched_on());

    let mut with_key = file;
    with_key["api_key"] = json!("PLANTED");
    with_key["rollover_s"] = json!("PLANTED");
    assert!(!parse(&with_key).unwrap_err().to_string().contains("PLANTED"));
}
