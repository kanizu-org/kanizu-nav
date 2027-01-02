//! The two rail jobs: timetables once per service day, live trains every 20 seconds.
//!
//! Both run on their own timers. Clients read files and never cause a poll,
//! and no lock here is shared with [`Gateway::refresh_all`], so a slow rail
//! feed cannot hold up a lift outage.
//!
//! A live document that cannot be renewed keeps its trains with the times they
//! were observed, and says so in `upstream`. Only its `live_seq` and
//! `generated_at` move on.
//!
//! Before each write the runner makes sure, under the store's rail lock, that
//! its feed still owns the rail files. See [`ledger`](super::ledger) for that
//! and for how station positions keep their meaning.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use knz_transit::doc::LiveSchema;
use knz_transit::ids::{RailwayId, ServiceDate};
use knz_transit::live::UpstreamStatus;
use knz_transit::network::{active_day, NetworkDoc, Source};
use knz_transit::{DataMode, LiveDoc, Network, UnixMs};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use tokio::sync::Mutex;

use super::compile::{compile_live, compile_static, CompileError, NETWORK_TARGET_BYTES};
use super::ledger::{RailFeed, RailLedger, RailOwner, RailRecord};
use super::source::{FeedEntitlement, LiveBundle, StaticBundle, TransitSource};
use crate::gateway::Gateway;
use crate::model::{is_valid_railway_slug, LiveStamp};
use crate::repo::RepoError;
use crate::signing::{verify_in, SigningDomain, SigningError};
use crate::store::{Artifact, ArtifactKey, SnapshotStore, StoreError};
use crate::upstream::UpstreamError;

const LIVE_PERIOD: Duration = Duration::from_secs(20);
const LIVE_MAX_BACKOFF: Duration = Duration::from_secs(300);
/// How soon to look again for a timetable. No poll is spent on trains until there is one.
const NO_NETWORK: Duration = Duration::from_secs(1);
const STATIC_PERIOD: Duration = Duration::from_secs(24 * 3_600);
/// How long after a service day ends the next timetables are fetched.
const AFTER_ROLLOVER: Duration = Duration::from_secs(120);
const STATIC_RETRY: Duration = Duration::from_secs(60);
const STATIC_MAX_BACKOFF: Duration = Duration::from_secs(3_600);

/// Nothing here carries a URL, a key or a word the operator sent.
#[derive(Debug, thiserror::Error)]
pub enum TransitError {
    #[error(transparent)]
    Upstream(#[from] UpstreamError),
    #[error(transparent)]
    Compile(#[from] CompileError),
    #[error("a railway has no short name of its own for public paths")]
    Slug,
    #[error("the timetable compiler stopped")]
    Compiler,
    #[error("the gateway's own record {0} does not parse")]
    Record(String),
    #[error("another gateway changed a station list at the same time")]
    Contended,
    #[error("another feed has taken over the rail files; this gateway publishes no more trains until it is restarted")]
    Superseded,
    #[error(transparent)]
    Signing(#[from] SigningError),
    #[error(transparent)]
    Repo(#[from] RepoError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

type Result<T> = std::result::Result<T, TransitError>;
/// What to publish, in order.
type Files = Vec<(ArtifactKey, Bytes)>;
type Compiled = BTreeMap<(RailwayId, String), Vec<Arc<Network>>>;

/// `transit/index.json`. It is not signed, and only a hint of what to ask for:
/// each network document names its own railway and date under the signature.
#[derive(Serialize, Deserialize)]
struct Index {
    schema: String,
    railways: Vec<IndexedLine>,
}

#[derive(Serialize, Deserialize)]
struct IndexedLine {
    slug: String,
    railway: RailwayId,
    service_dates: Vec<ServiceDate>,
    attribution_id: String,
}

const INDEX_SCHEMA: &str = "transit-index.v1";

/// One railway and its published timetables, at least one, in date order.
struct Line {
    slug: String,
    railway: RailwayId,
    networks: Vec<Arc<Network>>,
    ledger: RailLedger,
}

/// What a runner has published.
#[derive(Default)]
struct Held {
    /// The [`RailOwner::epoch`] it writes in, once it has taken the rail files over.
    epoch: Option<u64>,
    lines: Vec<Line>,
}

impl Line {
    fn live_key(&self) -> ArtifactKey {
        ArtifactKey::TransitLive(self.slug.clone())
    }

    fn network_keys(&self) -> impl Iterator<Item = ArtifactKey> + '_ {
        self.networks.iter().map(|n| ArtifactKey::TransitNetwork(self.slug.clone(), n.service_date()))
    }

    /// The timetable of the service day that is running, which before the
    /// rollover is still yesterday's.
    fn active(&self, now: UnixMs) -> &Network {
        active_day(&self.networks, &self.railway, now).first().copied().unwrap_or(&self.networks[self.networks.len() - 1])
    }
}

/// The index at `now`. It leaves out service days that are over: a client has no
/// use for their timetables, and would ask for one again at every poll.
fn index_of(lines: &[Line], now: UnixMs) -> Bytes {
    let railways = lines
        .iter()
        .map(|line| IndexedLine {
            slug: line.slug.clone(),
            railway: line.railway.clone(),
            service_dates: line.networks.iter().filter(|n| n.doc().valid_until_unix_ms > now).map(|n| n.service_date()).collect(),
            attribution_id: line.networks[0].doc().source.attribution_id.clone(),
        })
        .collect();
    serde_json::to_vec(&Index { schema: INDEX_SCHEMA.to_owned(), railways }).expect("index serialises").into()
}

/// `odpt.Railway:Toei.Asakusa` → `toei-asakusa`.
fn slug_of(railway: &RailwayId) -> Option<String> {
    let local = railway.as_str().rsplit(':').next()?.to_ascii_lowercase();
    let words: Vec<&str> = local.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).collect();
    Some(words.join("-")).filter(|slug| is_valid_railway_slug(slug))
}

async fn read_json<T: DeserializeOwned>(store: &dyn SnapshotStore, key: &ArtifactKey) -> Result<Option<T>> {
    let Some(stored) = store.get(key).await? else { return Ok(None) };
    serde_json::from_slice(&stored.bytes).map(Some).map_err(|_| TransitError::Record(key.path()))
}

async fn write_json(store: &dyn SnapshotStore, key: &ArtifactKey, value: &impl Serialize) -> Result<()> {
    store.put(key, serde_json::to_vec(value).expect("record serialises").into()).await?;
    Ok(())
}

/// Takes down a live document. Its stamp goes on record first, so that the
/// next one continues from it, whoever wrote it.
async fn retire_live(store: &dyn SnapshotStore, slug: &str) -> Result<()> {
    let live = ArtifactKey::TransitLive(slug.to_owned());
    let Some(stored) = store.get(&live).await? else { return Ok(()) };
    if let Some((railway, stamp)) = live_stamp(&stored.bytes) {
        let key = ArtifactKey::TransitRecord(slug.to_owned());
        let held: Option<RailRecord> = read_json(store, &key).await?;
        let mut record = held.clone().unwrap_or(RailRecord { railway: railway.clone(), stamp: None, ledger: None });
        if record.railway == railway {
            record.stamp = LiveStamp::latest(record.stamp, Some(stamp));
        }
        if held.as_ref() != Some(&record) {
            write_json(store, &key, &record).await?;
        }
    }
    store.remove(&live).await?;
    Ok(())
}

/// Whose live document this is, and its stamp. The rest may be of any shape.
fn live_stamp(bytes: &[u8]) -> Option<(RailwayId, LiveStamp)> {
    #[derive(Deserialize)]
    struct Head {
        railway: RailwayId,
        live_seq: u64,
        generated_at_unix_ms: UnixMs,
    }
    let head: Head = serde_json::from_slice(bytes).ok()?;
    Some((head.railway, LiveStamp { generated_at_ms: head.generated_at_unix_ms, seq: head.live_seq }))
}

/// Unpublishes every rail feed file that is not in `keep`, the index first so
/// that nobody is sent to a file that is gone. Callers hold the rail lock.
async fn remove_except(store: &dyn SnapshotStore, keep: &HashSet<ArtifactKey>) -> Result<usize> {
    let mut gone: Vec<ArtifactKey> = store.rail_feed_keys().await?.into_iter().filter(|key| !keep.contains(key)).collect();
    gone.sort_by_key(|key| *key != ArtifactKey::TransitIndex);
    for key in &gone {
        match key {
            ArtifactKey::TransitLive(slug) => retire_live(store, slug).await?,
            _ => store.remove(key).await?,
        }
    }
    Ok(gone.len())
}

/// For a gateway without a rail feed: takes down what an earlier run with one
/// published, and stops gateways that still run it on this store. Station
/// artifacts, calibrations included, stay as they are, and so do the records:
/// the feed may return while clients hold its files.
pub async fn withdraw_rail_feed(store: &dyn SnapshotStore) -> Result<()> {
    let has_owner = async || Ok::<_, TransitError>(read_json::<RailOwner>(store, &ArtifactKey::TransitOwner).await?.filter(|owner| owner.feed.is_some()));
    if store.rail_feed_keys().await?.is_empty() && has_owner().await?.is_none() {
        return Ok(());
    }
    let _locked = store.lock_rail_feed().await?;
    if let Some(owner) = has_owner().await? {
        write_json(store, &ArtifactKey::TransitOwner, &RailOwner::next(None, [Some(&owner), None])).await?;
    }
    let removed = remove_except(store, &HashSet::new()).await?;
    tracing::warn!(removed, "no rail feed is enabled: removed the files of the last one");
    Ok(())
}

/// The wait after `failures` failed attempts in a row: `first`, doubled each time, up to `max`.
fn backoff(first: Duration, failures: u32, max: Duration) -> Duration {
    first.saturating_mul(2u32.saturating_pow(failures)).min(max)
}

/// Spreads `wait` over ±10 %, so that gateways started together drift apart.
fn jittered(wait: Duration) -> Duration {
    let mut byte = [0u8; 1];
    // Without randomness every wait is the shortest one, which is still polite.
    let _ = getrandom::fill(&mut byte);
    wait.mul_f64(0.9 + 0.2 * f64::from(byte[0]) / 255.0)
}

pub struct TransitRunner {
    gateway: Arc<Gateway>,
    source: Arc<dyn TransitSource>,
    feed: RailFeed,
    /// What is published now. Held while rail files are written, and never
    /// while waiting for the operator. Taken before the store's rail lock.
    held: Mutex<Held>,
    /// Failed live polls in a row. Held for a whole poll: there is never more than one.
    live_failures: Mutex<u32>,
}

impl TransitRunner {
    /// `entitlement` is one of those behind `source`, which share operator, host and credit.
    pub fn new(gateway: Arc<Gateway>, source: Arc<dyn TransitSource>, entitlement: &FeedEntitlement) -> Self {
        Self { gateway, source, feed: entitlement.into(), held: Mutex::default(), live_failures: Mutex::default() }
    }

    fn store(&self) -> &dyn SnapshotStore {
        self.gateway.store().as_ref()
    }

    /// Starts both jobs, which run for the life of the process, and returns at
    /// once: another gateway can hold the rail lock. What an earlier run
    /// published is restored first. Needs a Tokio runtime.
    pub fn start(self: Arc<Self>) {
        let timetables = self.clone();
        tokio::spawn(async move {
            if let Err(error) = timetables.restore().await {
                tracing::error!(%error, "published timetables could not be restored");
            }
            let mut failures = 0;
            loop {
                let wait = match timetables.refresh_static().await {
                    Ok(()) => {
                        failures = 0;
                        timetables.until_next_day().await + jittered(AFTER_ROLLOVER)
                    }
                    Err(error @ TransitError::Superseded) => return tracing::error!(%error, "the timetable job has stopped"),
                    Err(error) => {
                        let wait = backoff(STATIC_RETRY, failures, STATIC_MAX_BACKOFF);
                        failures += 1;
                        tracing::error!(%error, failures, "timetables could not be refreshed; keeping the published ones");
                        wait
                    }
                };
                tokio::time::sleep(wait).await;
            }
        });
        tokio::spawn(async move {
            loop {
                let wait = self.poll_live().await;
                tokio::time::sleep(wait).await;
            }
        });
    }

    /// Takes over the timetables an earlier run published, so that live trains
    /// go on when the operator is unreachable at startup. Files this gateway
    /// would not publish today are neither served nor kept: of another
    /// operator, another feed or another key.
    pub async fn restore(&self) -> Result<()> {
        let mut held = self.held.lock().await;
        // A store that cannot be written can still be read.
        let locked = self.store().lock_rail_feed().await;
        if locked.is_ok() {
            self.own(&mut held).await?;
        }
        let stored = self.store().get(&ArtifactKey::TransitIndex).await?;
        let index = stored.and_then(|stored| serde_json::from_slice::<Index>(&stored.bytes).ok());
        let mut restored = Vec::new();
        let mut unrecorded = Vec::new();
        for entry in index.map(|index| index.railways).unwrap_or_default() {
            if slug_of(&entry.railway).as_ref() != Some(&entry.slug) {
                continue;
            }
            let mut networks = Vec::new();
            for date in entry.service_dates {
                networks.extend(self.signed_network(&entry.slug, &entry.railway, date).await?);
            }
            let record = self.record(&entry.slug, &entry.railway).await?;
            let recorded = self.gateway.repo().rail_ledger(entry.railway.as_str()).await?;
            let Some(ledger) = RailLedger::latest(record.ledger.clone(), recorded) else {
                // Nobody knows which operator these are from, but clients may hold them.
                unrecorded.extend(self.ledger_of_unknown(&networks).map(|ledger| (entry.slug, RailRecord { ledger: Some(ledger), ..record })));
                continue;
            };
            networks.retain(|n| self.is_ours(&n.doc().source) && ledger.starts_with(&n.doc().stations));
            if ledger.feed == self.feed && !networks.is_empty() {
                restored.push(Line { slug: entry.slug, railway: entry.railway, networks, ledger });
            }
        }
        held.lines = restored;
        let mut files = files_of(&held.lines);
        // The stored index can list what was not restored.
        files.remove(&ArtifactKey::TransitIndex);
        self.gateway.serve_rail_files(files);

        let _locked = locked?;
        for (slug, record) in unrecorded {
            write_json(self.store(), &ArtifactKey::TransitRecord(slug), &record).await?;
        }
        if !held.lines.is_empty() {
            self.store().put(&ArtifactKey::TransitIndex, index_of(&held.lines, self.gateway.clock().now_ms())).await?;
        }
        self.gateway.serve_rail_files(files_of(&held.lines));
        remove_except(self.store(), &files_of(&held.lines)).await?;
        Ok(())
    }

    /// Takes the rail files over the first time, and afterwards makes sure that
    /// no other feed has. Returns the epoch to write in. Callers hold the rail lock.
    async fn own(&self, held: &mut Held) -> Result<u64> {
        let stored: Option<RailOwner> = read_json(self.store(), &ArtifactKey::TransitOwner).await?;
        let Some(epoch) = held.epoch else {
            let owner = self.gateway.repo().take_rail_feed(&self.feed, stored.as_ref()).await?;
            if stored.as_ref() != Some(&owner) {
                write_json(self.store(), &ArtifactKey::TransitOwner, &owner).await?;
            }
            held.epoch = Some(owner.epoch);
            return Ok(owner.epoch);
        };
        let ours = RailOwner { epoch, feed: Some(self.feed.clone()) };
        if [stored, self.gateway.repo().rail_owner().await?].into_iter().flatten().all(|owner| owner == ours) {
            return Ok(epoch);
        }
        held.lines.clear();
        self.gateway.serve_rail_files(HashSet::new());
        Err(TransitError::Superseded)
    }

    /// The store's record of a railway; an empty one when there is none.
    async fn record(&self, slug: &str, railway: &RailwayId) -> Result<RailRecord> {
        let record: Option<RailRecord> = read_json(self.store(), &ArtifactKey::TransitRecord(slug.to_owned())).await?;
        Ok(record.filter(|record| &record.railway == railway).unwrap_or(RailRecord { railway: railway.clone(), stamp: None, ledger: None }))
    }

    /// Stands in for the lost ledger of `networks`, as from a feed that is not ours.
    fn ledger_of_unknown(&self, networks: &[Arc<Network>]) -> Option<RailLedger> {
        let longest = networks.iter().max_by_key(|n| n.doc().stations.len())?;
        let until = networks.iter().map(|n| n.doc().valid_until_unix_ms).max()?;
        let feed = RailFeed { operator: String::new(), ..self.feed.clone() };
        Some(RailLedger::next(None, &feed, 0, &longest.doc().stations, until, self.gateway.clock().now_ms()))
    }

    async fn signed_network(&self, slug: &str, railway: &RailwayId, date: ServiceDate) -> Result<Option<Arc<Network>>> {
        let key = ArtifactKey::TransitNetwork(slug.to_owned(), date);
        let Some(stored) = self.store().get(&key).await? else { return Ok(None) };
        let trusted = self.gateway.signer().trusted_keys();
        Ok(verify_in(SigningDomain::Transit, &stored.bytes, &trusted)
            .ok()
            .and_then(|document| serde_json::from_value::<NetworkDoc>(document).ok())
            .filter(|doc| &doc.railway == railway && doc.service_date == date)
            .and_then(|doc| Network::new(doc, DataMode::Production).ok())
            .map(Arc::new))
    }

    fn is_ours(&self, source: &Source) -> bool {
        source.host_tier == self.feed.tier.into() && source.attribution_id == self.feed.attribution_id
    }

    /// Fetches the timetables and publishes yesterday's, today's and
    /// tomorrow's for every railway. On an error nothing that is published changes,
    /// unless the store itself fails between two files.
    pub async fn refresh_static(&self) -> Result<()> {
        let mut bundle = self.source.fetch_static().await?;

        let mut held = self.held.lock().await;
        let _locked = self.store().lock_rail_feed().await?;
        let epoch = self.own(&mut held).await?;
        let mut known = BTreeMap::new();
        for (railway, stations) in &mut bundle.stations {
            let slug = slug_of(railway).ok_or(TransitError::Slug)?;
            let recorded = self.gateway.repo().rail_ledger(railway.as_str()).await?;
            let last = RailLedger::latest(self.record(&slug, railway).await?.ledger, recorded.clone());
            if let Some(last) = &last {
                last.arrange(&self.feed, stations);
            }
            known.insert(railway.clone(), (recorded, last));
        }
        let gateway = self.gateway.clone();
        // Seconds of work for a whole operator, so not on a thread that serves requests.
        let (compiled, mut files) = tokio::task::spawn_blocking(move || compile_lines(&gateway, &bundle)).await.map_err(|_| TransitError::Compiler)??;

        let now = self.gateway.clock().now_ms();
        let mut fresh = Vec::new();
        let mut recorded = Vec::new();
        for ((railway, slug), networks) in compiled {
            let (repo_ledger, last) = known.remove(&railway).unwrap_or_default();
            let until = networks.iter().map(|n| n.doc().valid_until_unix_ms).max().unwrap_or(now);
            let ledger = RailLedger::next(last, &self.feed, epoch, &networks[0].doc().stations, until, now);
            fresh.push(Line { slug, railway, networks, ledger });
            recorded.push(repo_ledger);
        }
        files.push((ArtifactKey::TransitIndex, index_of(&fresh, now)));
        let mut staged = Vec::new();
        for (key, bytes) in files {
            staged.push(self.store().stage(&key, bytes).await?);
        }
        for (line, recorded) in fresh.iter().zip(&recorded) {
            self.claim(line, recorded.as_ref()).await?;
        }
        for file in staged {
            file.promote().await?;
        }
        tracing::info!(railways = fresh.len(), "timetables published");
        held.lines = fresh;
        self.gateway.serve_rail_files(files_of(&held.lines));
        remove_except(self.store(), &files_of(&held.lines)).await?;
        Ok(())
    }

    /// Until the service day that is running ends.
    async fn until_next_day(&self) -> Duration {
        let now = self.gateway.clock().now_ms();
        let held = self.held.lock().await;
        let end = held.lines.iter().flat_map(|line| &line.networks).map(|n| n.doc().valid_until_unix_ms).filter(|end| *end > now).min();
        end.map_or(STATIC_PERIOD, |end| Duration::from_millis(end.abs_diff(now))).min(STATIC_PERIOD)
    }

    /// Records the station list of `line` before a file uses it. `recorded` is
    /// the repository's ledger that it continues. Another feed's trains are
    /// taken down first, or a failed poll would renew them.
    async fn claim(&self, line: &Line, recorded: Option<&RailLedger>) -> Result<()> {
        if self.record(&line.slug, &line.railway).await?.ledger.is_none_or(|ledger| ledger.feed != self.feed) {
            retire_live(self.store(), &line.slug).await?;
        }
        if recorded != Some(&line.ledger) && !self.gateway.repo().replace_rail_ledger(line.railway.as_str(), recorded, &line.ledger).await? {
            return Err(TransitError::Contended);
        }
        let record = RailRecord { ledger: Some(line.ledger.clone()), ..self.record(&line.slug, &line.railway).await? };
        write_json(self.store(), &ArtifactKey::TransitRecord(line.slug.clone()), &record).await
    }

    /// Asks the operator once and publishes every railway's live document.
    /// Returns how long to wait before the next poll.
    pub async fn poll_live(&self) -> Duration {
        let mut failures = self.live_failures.lock().await;
        if self.held.lock().await.lines.is_empty() {
            return NO_NETWORK;
        }
        let outcome = self.source.fetch_live().await;
        match &outcome {
            Ok(_) if *failures > 0 => {
                tracing::info!(failures = *failures, "live trains recovered");
                *failures = 0;
            }
            Ok(_) => {}
            Err(error) => {
                *failures = failures.saturating_add(1);
                tracing::warn!(%error, failures = *failures, "live trains could not be fetched; keeping the last sightings");
            }
        }
        let wait = jittered(backoff(LIVE_PERIOD, *failures, LIVE_MAX_BACKOFF)).min(LIVE_MAX_BACKOFF);
        let mut held = self.held.lock().await;
        let _locked = match self.store().lock_rail_feed().await {
            Ok(locked) => locked,
            Err(error) => {
                tracing::error!(%error, "no live document could be published");
                return wait;
            }
        };
        let epoch = match self.own(&mut held).await {
            Ok(epoch) => epoch,
            Err(error) => {
                tracing::error!(%error, "no live document could be published");
                return wait;
            }
        };
        for line in &held.lines {
            // One railway's trouble does not stop the others.
            if let Err(error) = self.update_live(line, epoch, outcome.as_ref().ok()).await {
                tracing::error!(slug = line.slug, %error, "a live document could not be published");
            }
        }
        wait
    }

    async fn update_live(&self, line: &Line, epoch: u64, bundle: Option<&LiveBundle>) -> Result<()> {
        let now = self.gateway.clock().now_ms();
        let record = self.record(&line.slug, &line.railway).await?;
        let stored = self.store().get(&line.live_key()).await?;
        let upstream = match bundle.map(|bundle| compile_live(bundle, line.active(now), 0, now)) {
            Some(Ok(compiled)) => {
                if compiled.dropped > 0 {
                    tracing::debug!(slug = line.slug, dropped = compiled.dropped, "trains dropped from a live document");
                }
                return self.publish_live(line, epoch, record, stored, compiled.doc).await;
            }
            Some(Err(error)) => {
                tracing::warn!(slug = line.slug, %error, "keeping the last sightings");
                UpstreamStatus::Degraded
            }
            None => UpstreamStatus::Down,
        };
        // Only sightings of this feed are kept, never those an earlier owner left.
        let last = stored.as_ref().filter(|_| record.ledger.as_ref().is_some_and(|ledger| self.is_current(ledger, epoch)));
        let last = last.and_then(|stored| LiveDoc::parse(&stored.bytes).ok()).filter(|doc| doc.railway == line.railway).unwrap_or_else(|| LiveDoc {
            schema: LiveSchema::V1,
            railway: line.railway.clone(),
            live_seq: 0,
            generated_at_unix_ms: now,
            upstream,
            notices: Vec::new(),
            trains: Vec::new(),
        });
        self.publish_live(line, epoch, record, stored, LiveDoc { upstream, ..last }).await
    }

    fn is_current(&self, ledger: &RailLedger, epoch: u64) -> bool {
        ledger.epoch == epoch && ledger.feed == self.feed
    }

    /// Publishes `doc` under the next stamp, after `stored`. The stamp is on
    /// record before the bytes go out: a failed write skips a number and never
    /// reissues one. Callers hold the rail lock, so no other gateway publishes
    /// in between.
    async fn publish_live(&self, line: &Line, epoch: u64, record: RailRecord, stored: Option<Artifact>, mut doc: LiveDoc) -> Result<()> {
        let now = self.gateway.clock().now_ms();
        // Another gateway with this feed may have published a longer list since.
        let recorded = record.ledger.filter(|ledger| self.is_current(ledger, epoch));
        let ledger = recorded.unwrap_or_else(|| RailLedger { epoch, ..line.ledger.clone() });
        doc.trains.retain(|train| ![Some(train.from), train.to].into_iter().flatten().any(|position| ledger.is_misread(position, now)));

        let published = stored.and_then(|stored| live_stamp(&stored.bytes)).filter(|(railway, _)| railway == &line.railway);
        let last = LiveStamp::latest(record.stamp, published.map(|(_, stamp)| stamp));
        let stamp = self.gateway.repo().advance_live_stamp(line.railway.as_str(), last, now).await?;
        let record = RailRecord { railway: line.railway.clone(), stamp: Some(stamp), ledger: Some(ledger) };
        write_json(self.store(), &ArtifactKey::TransitRecord(line.slug.clone()), &record).await?;
        doc.live_seq = stamp.seq;
        doc.generated_at_unix_ms = stamp.generated_at_ms;
        self.store().put(&line.live_key(), serde_json::to_vec(&doc).expect("live document serialises").into()).await?;
        Ok(())
    }
}

/// Every rail file there should be when `lines` are published.
fn files_of(lines: &[Line]) -> HashSet<ArtifactKey> {
    let index = (!lines.is_empty()).then_some(ArtifactKey::TransitIndex);
    lines.iter().flat_map(|line| line.network_keys().chain([line.live_key()])).chain(index).collect()
}

/// The networks of every railway of `bundle`, by identifier and slug, and their files.
fn compile_lines(gateway: &Gateway, bundle: &StaticBundle) -> Result<(Compiled, Files)> {
    let mut lines = Compiled::new();
    let mut files = Vec::new();
    for compiled in compile_static(bundle, gateway.clock().now_ms())? {
        let network = compiled.network;
        let slug = slug_of(network.railway()).ok_or(TransitError::Slug)?;
        if compiled.compressed_bytes > NETWORK_TARGET_BYTES {
            tracing::warn!(slug, date = %network.service_date(), bytes = compiled.compressed_bytes, "a timetable is larger than intended for phones");
        }
        let document = serde_json::to_value(network.doc()).expect("network serialises");
        let key = ArtifactKey::TransitNetwork(slug.clone(), network.service_date());
        files.push((key, gateway.signer().sign_in(SigningDomain::Transit, &document)?.into()));
        lines.entry((network.railway().clone(), slug)).or_default().push(Arc::new(network));
    }
    let slugs: HashSet<&String> = lines.keys().map(|(_, slug)| slug).collect();
    if slugs.len() != lines.len() {
        return Err(TransitError::Slug);
    }
    Ok((lines, files))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_are_short_and_safe() {
        let slug = |id: &str| slug_of(&RailwayId::new(id).unwrap());
        assert_eq!(slug("odpt.Railway:Toei.Asakusa").as_deref(), Some("toei-asakusa"));
        assert_eq!(slug("odpt.Railway:JR-East.ChuoRapid").as_deref(), Some("jr-east-chuorapid"));
        assert_eq!(slug("odpt.Railway:../../Toei").as_deref(), Some("toei"));
        assert_eq!(slug("odpt.Railway:架空"), None);
        assert_eq!(slug(&format!("odpt.Railway:{}", "a".repeat(64))), None);
    }

    #[test]
    fn waits_double_up_to_their_limit() {
        let waits = [0, 1, 2, 3, 4, 40, u32::MAX].map(|failures| backoff(LIVE_PERIOD, failures, LIVE_MAX_BACKOFF).as_secs());
        assert_eq!(waits, [20, 40, 80, 160, 300, 300, 300]);
        for _ in 0..100 {
            assert!((18_000..=22_000).contains(&jittered(LIVE_PERIOD).as_millis()));
        }
    }
}
