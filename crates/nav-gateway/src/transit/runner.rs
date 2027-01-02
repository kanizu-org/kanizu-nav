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
//! Live trains name stations by position, and a client reads them with
//! whichever network document it holds. So a railway's station list only ever
//! grows at the end: [`Ledger`] remembers it, along with the last stamp, for
//! longer than any of the published files.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use knz_transit::doc::LiveSchema;
use knz_transit::ids::{RailwayId, ServiceDate};
use knz_transit::live::UpstreamStatus;
use knz_transit::network::{active_day, NetworkDoc, NetworkStation, Source};
use knz_transit::{DataMode, LiveDoc, Network, UnixMs};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use super::compile::{compile_live, compile_static, CompileError, NETWORK_TARGET_BYTES};
use super::source::{FeedEntitlement, HostTier, LiveBundle, StaticBundle, TransitSource};
use crate::gateway::Gateway;
use crate::model::{is_valid_railway_slug, LiveStamp};
use crate::repo::RepoError;
use crate::signing::{verify_in, SigningDomain, SigningError};
use crate::store::{ArtifactKey, SnapshotStore, StoreError};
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
    #[error("the ledger of {0} does not parse")]
    Ledger(String),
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

/// Whose data a railway's files hold.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Feed {
    operator: String,
    tier: HostTier,
    attribution_id: String,
}

/// What outlives a railway's files. Written before them, so it is never behind.
#[derive(Serialize, Deserialize)]
struct Ledger {
    railway: RailwayId,
    feed: Feed,
    /// Of the last live document.
    stamp: Option<LiveStamp>,
    /// Every station ever published, in the order of the first time. The list
    /// of any network document handed out is the start of this one.
    stations: Vec<NetworkStation>,
}

/// Puts `fresh` in the order of `published`. A station the feed no longer
/// lists keeps its place, and a new one goes to the end.
fn keep_positions(published: &[NetworkStation], fresh: &mut Vec<NetworkStation>) {
    let mut added = std::mem::take(fresh);
    for station in published {
        fresh.push(match added.iter().position(|new| new.id == station.id) {
            Some(i) => added.remove(i),
            None => station.clone(),
        });
    }
    fresh.append(&mut added);
}

/// One railway and its published timetables, at least one, in date order.
struct Line {
    slug: String,
    railway: RailwayId,
    networks: Vec<Arc<Network>>,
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

    fn stations(&self) -> &[NetworkStation] {
        &self.networks[0].doc().stations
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

/// Unpublishes every rail feed file that is not in `keep`, the index first so
/// that nobody is sent to a file that is gone. Callers hold the rail lock.
async fn remove_except(store: &dyn SnapshotStore, keep: &HashSet<ArtifactKey>) -> std::result::Result<usize, StoreError> {
    let mut gone: Vec<ArtifactKey> = store.rail_feed_keys().await?.into_iter().filter(|key| !keep.contains(key)).collect();
    gone.sort_by_key(|key| *key != ArtifactKey::TransitIndex);
    for key in &gone {
        store.remove(key).await?;
    }
    Ok(gone.len())
}

/// For a gateway without a rail feed: takes down what an earlier run with one
/// published. Station artifacts, calibrations included, stay as they are, and
/// so do the ledgers: the feed may return while clients hold its files.
pub async fn withdraw_rail_feed(store: &dyn SnapshotStore) -> std::result::Result<(), StoreError> {
    if store.rail_feed_keys().await?.is_empty() {
        return Ok(());
    }
    let _locked = store.lock_rail_feed().await?;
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
    feed: Feed,
    /// What is published now. Held while rail files are written, and never
    /// while waiting for the operator. Taken before the store's rail lock.
    lines: Mutex<Vec<Line>>,
    /// Failed live polls in a row. Held for a whole poll: there is never more than one.
    live_failures: Mutex<u32>,
}

impl TransitRunner {
    /// `entitlement` is one of those behind `source`, which share operator, host and credit.
    pub fn new(gateway: Arc<Gateway>, source: Arc<dyn TransitSource>, entitlement: &FeedEntitlement) -> Self {
        let feed = Feed { operator: entitlement.operator.clone(), tier: entitlement.tier, attribution_id: entitlement.attribution_id.clone() };
        Self { gateway, source, feed, lines: Mutex::default(), live_failures: Mutex::default() }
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
        let mut lines = self.lines.lock().await;
        // A store that cannot be written can still be read.
        let locked = self.store().lock_rail_feed().await;
        let stored = self.store().get(&ArtifactKey::TransitIndex).await?;
        let index = stored.and_then(|stored| serde_json::from_slice::<Index>(&stored.bytes).ok());
        let mut restored = Vec::new();
        for entry in index.map(|index| index.railways).unwrap_or_default() {
            if slug_of(&entry.railway).as_ref() != Some(&entry.slug) {
                continue;
            }
            let Some(ledger) = self.ledger(&entry.slug, &entry.railway).await?.filter(|ledger| ledger.feed == self.feed) else { continue };
            let mut networks = Vec::new();
            for date in entry.service_dates {
                let stored = self.stored_network(&entry.slug, &entry.railway, date).await?;
                networks.extend(stored.filter(|n| {
                    let stations = &n.doc().stations;
                    stations.len() <= ledger.stations.len() && stations.iter().zip(&ledger.stations).all(|(a, b)| a.id == b.id)
                }));
            }
            if !networks.is_empty() {
                restored.push(Line { slug: entry.slug, railway: entry.railway, networks });
            }
        }
        *lines = restored;
        let mut files = files_of(&lines);
        // The stored index can list what was not restored.
        files.remove(&ArtifactKey::TransitIndex);
        self.gateway.serve_rail_files(files);

        let _locked = locked?;
        if !lines.is_empty() {
            self.store().put(&ArtifactKey::TransitIndex, index_of(&lines, self.gateway.clock().now_ms())).await?;
        }
        self.gateway.serve_rail_files(files_of(&lines));
        remove_except(self.store(), &files_of(&lines)).await?;
        Ok(())
    }

    async fn ledger(&self, slug: &str, railway: &RailwayId) -> Result<Option<Ledger>> {
        let Some(stored) = self.store().get(&ArtifactKey::TransitLedger(slug.to_owned())).await? else { return Ok(None) };
        let ledger: Ledger = serde_json::from_slice(&stored.bytes).map_err(|_| TransitError::Ledger(slug.to_owned()))?;
        Ok(Some(ledger).filter(|ledger| &ledger.railway == railway))
    }

    async fn write_ledger(&self, line: &Line, stamp: Option<LiveStamp>, stations: Vec<NetworkStation>) -> Result<()> {
        let ledger = Ledger { railway: line.railway.clone(), feed: self.feed.clone(), stamp, stations };
        let bytes = serde_json::to_vec(&ledger).expect("ledger serialises");
        self.store().put(&ArtifactKey::TransitLedger(line.slug.clone()), bytes.into()).await?;
        Ok(())
    }

    async fn stored_network(&self, slug: &str, railway: &RailwayId, date: ServiceDate) -> Result<Option<Arc<Network>>> {
        let key = ArtifactKey::TransitNetwork(slug.to_owned(), date);
        let Some(stored) = self.store().get(&key).await? else { return Ok(None) };
        let trusted = self.gateway.signer().trusted_keys();
        Ok(verify_in(SigningDomain::Transit, &stored.bytes, &trusted)
            .ok()
            .and_then(|document| serde_json::from_value::<NetworkDoc>(document).ok())
            .filter(|doc| &doc.railway == railway && doc.service_date == date && self.is_ours(&doc.source))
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

        let mut lines = self.lines.lock().await;
        let _locked = self.store().lock_rail_feed().await?;
        for (railway, stations) in &mut bundle.stations {
            let slug = slug_of(railway).ok_or(TransitError::Slug)?;
            if let Some(ledger) = self.ledger(&slug, railway).await? {
                keep_positions(&ledger.stations, stations);
            }
        }
        let gateway = self.gateway.clone();
        // Seconds of work for a whole operator, so not on a thread that serves requests.
        let (fresh, files) = tokio::task::spawn_blocking(move || compile_lines(&gateway, &bundle)).await.map_err(|_| TransitError::Compiler)??;

        let mut staged = Vec::new();
        for (key, bytes) in files {
            staged.push(self.store().stage(&key, bytes).await?);
        }
        for line in &fresh {
            self.claim(line).await?;
        }
        for file in staged {
            file.promote().await?;
        }
        tracing::info!(railways = fresh.len(), "timetables published");
        *lines = fresh;
        self.gateway.serve_rail_files(files_of(&lines));
        remove_except(self.store(), &files_of(&lines)).await?;
        Ok(())
    }

    /// Until the service day that is running ends.
    async fn until_next_day(&self) -> Duration {
        let now = self.gateway.clock().now_ms();
        let lines = self.lines.lock().await;
        let end = lines.iter().flat_map(|line| &line.networks).map(|n| n.doc().valid_until_unix_ms).filter(|end| *end > now).min();
        end.map_or(STATIC_PERIOD, |end| Duration::from_millis(end.abs_diff(now))).min(STATIC_PERIOD)
    }

    /// Records the station list of `line` before a file uses it. Trains from
    /// another feed are taken down first, or a failed poll would renew them.
    async fn claim(&self, line: &Line) -> Result<()> {
        let ledger = self.ledger(&line.slug, &line.railway).await?;
        let mut stamp = ledger.as_ref().and_then(|ledger| ledger.stamp);
        if ledger.is_none_or(|ledger| ledger.feed != self.feed) {
            stamp = LiveStamp::latest(stamp, self.published_live(line).await?.as_ref().map(stamp_of));
            self.store().remove(&line.live_key()).await?;
        }
        self.write_ledger(line, stamp, line.stations().to_vec()).await
    }

    /// Asks the operator once and publishes every railway's live document.
    /// Returns how long to wait before the next poll.
    pub async fn poll_live(&self) -> Duration {
        let mut failures = self.live_failures.lock().await;
        if self.lines.lock().await.is_empty() {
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
        let lines = self.lines.lock().await;
        let _locked = match self.store().lock_rail_feed().await {
            Ok(locked) => locked,
            Err(error) => {
                tracing::error!(%error, "no live document could be published");
                return wait;
            }
        };
        for line in lines.iter() {
            // One railway's trouble does not stop the others.
            if let Err(error) = self.update_live(line, outcome.as_ref().ok()).await {
                tracing::error!(slug = line.slug, %error, "a live document could not be published");
            }
        }
        wait
    }

    async fn update_live(&self, line: &Line, bundle: Option<&LiveBundle>) -> Result<()> {
        let now = self.gateway.clock().now_ms();
        let upstream = match bundle.map(|bundle| compile_live(bundle, line.active(now), 0, now)) {
            Some(Ok(compiled)) => {
                if compiled.dropped > 0 {
                    tracing::debug!(slug = line.slug, dropped = compiled.dropped, "trains dropped from a live document");
                }
                return self.publish_live(line, compiled.doc).await;
            }
            Some(Err(error)) => {
                tracing::warn!(slug = line.slug, %error, "keeping the last sightings");
                UpstreamStatus::Degraded
            }
            None => UpstreamStatus::Down,
        };
        let held = self.published_live(line).await?.unwrap_or_else(|| LiveDoc {
            schema: LiveSchema::V1,
            railway: line.railway.clone(),
            live_seq: 0,
            generated_at_unix_ms: now,
            upstream,
            notices: Vec::new(),
            trains: Vec::new(),
        });
        self.publish_live(line, LiveDoc { upstream, ..held }).await
    }

    async fn published_live(&self, line: &Line) -> Result<Option<LiveDoc>> {
        let stored = self.store().get(&line.live_key()).await?;
        Ok(stored.and_then(|stored| LiveDoc::parse(&stored.bytes).ok()).filter(|doc| doc.railway == line.railway))
    }

    /// Publishes `doc` under the next stamp. The stamp is on record before the
    /// bytes go out: a failed write skips a number and never reissues one.
    /// Callers hold the rail lock, so no other gateway publishes in between.
    async fn publish_live(&self, line: &Line, mut doc: LiveDoc) -> Result<()> {
        let ledger = self.ledger(&line.slug, &line.railway).await?;
        let last = LiveStamp::latest(ledger.as_ref().and_then(|ledger| ledger.stamp), self.published_live(line).await?.as_ref().map(stamp_of));
        let stamp = self.gateway.repo().advance_live_stamp(line.railway.as_str(), last, self.gateway.clock().now_ms()).await?;
        // Another gateway may have published a longer list since.
        let stations = ledger.map_or_else(|| line.stations().to_vec(), |ledger| ledger.stations);
        self.write_ledger(line, Some(stamp), stations).await?;
        doc.live_seq = stamp.seq;
        doc.generated_at_unix_ms = stamp.generated_at_ms;
        self.store().put(&line.live_key(), serde_json::to_vec(&doc).expect("live document serialises").into()).await?;
        Ok(())
    }
}

fn stamp_of(doc: &LiveDoc) -> LiveStamp {
    LiveStamp { generated_at_ms: doc.generated_at_unix_ms, seq: doc.live_seq }
}

/// Every rail file there should be when `lines` are published.
fn files_of(lines: &[Line]) -> HashSet<ArtifactKey> {
    let index = (!lines.is_empty()).then_some(ArtifactKey::TransitIndex);
    lines.iter().flat_map(|line| line.network_keys().chain([line.live_key()])).chain(index).collect()
}

/// Every railway of `bundle`, and its files: the index last.
fn compile_lines(gateway: &Gateway, bundle: &StaticBundle) -> Result<(Vec<Line>, Files)> {
    let mut by_slug = BTreeMap::<String, Line>::new();
    let mut files = Vec::new();
    let now = gateway.clock().now_ms();
    for compiled in compile_static(bundle, now)? {
        let network = compiled.network;
        let slug = slug_of(network.railway()).ok_or(TransitError::Slug)?;
        if compiled.compressed_bytes > NETWORK_TARGET_BYTES {
            tracing::warn!(slug, date = %network.service_date(), bytes = compiled.compressed_bytes, "a timetable is larger than intended for phones");
        }
        let document = serde_json::to_value(network.doc()).expect("network serialises");
        let key = ArtifactKey::TransitNetwork(slug.clone(), network.service_date());
        files.push((key, gateway.signer().sign_in(SigningDomain::Transit, &document)?.into()));
        let line = by_slug.entry(slug.clone()).or_insert_with(|| Line { slug, railway: network.railway().clone(), networks: Vec::new() });
        if &line.railway != network.railway() {
            return Err(TransitError::Slug);
        }
        line.networks.push(Arc::new(network));
    }
    let lines: Vec<Line> = by_slug.into_values().collect();
    files.push((ArtifactKey::TransitIndex, index_of(&lines, now)));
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
