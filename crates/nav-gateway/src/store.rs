//! Where published artifacts live, and how a CDN may cache each of them.
//!
//! [`ArtifactKey`] is the whole object namespace. A key can only be built
//! from a validated station id, railway slug, service date or SHA-256, so no
//! request can name a path outside it, and each key knows its own
//! `Cache-Control`.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use knz_transit::ids::ServiceDate;

use crate::model::{is_sha256_hex, is_valid_railway_slug, is_valid_station_id};
use crate::sha256_hex;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ArtifactKey {
    Catalog,
    Directory(String),
    Overlay(String),
    Package(String),
    WorldIndex,
    /// `world-base.v1`: coast, rivers and wards for the far view.
    WorldBase(String),
    /// One GLB tile of city buildings.
    WorldTile(String),
    /// Which railways have trains, and for which service dates.
    TransitIndex,
    /// `transit-calibration.v1`, named by the package it belongs to. That is
    /// not its own hash: a survey can correct it for the same package.
    TransitCalibration(String),
    /// The calibration released last for a package, or withdrawn last. Never
    /// served, and kept when the calibration is withdrawn.
    CalibrationRecord(String),
    /// The catalog of the last release, the same bytes. It goes out before
    /// anything of a release that clients act on, so a release that stopped half
    /// way can be finished from the store alone. Never served.
    ReleaseRecord,
    /// `transit-network.v1` of one railway, by slug, and service date.
    TransitNetwork(String, ServiceDate),
    /// `transit-live.v1` of one railway, by slug.
    TransitLive(String),
    /// What the gateway must remember about one railway, by slug, for as long
    /// as clients may hold its files. Never served, and kept when the feed is
    /// switched off.
    TransitRecord(String),
    /// Which feed may write rail files. Never served either.
    TransitOwner,
}

impl ArtifactKey {
    pub fn directory(station_id: &str) -> Option<Self> {
        is_valid_station_id(station_id).then(|| Self::Directory(station_id.to_owned()))
    }

    pub fn overlay(station_id: &str) -> Option<Self> {
        is_valid_station_id(station_id).then(|| Self::Overlay(station_id.to_owned()))
    }

    /// `sha256` is the lowercase hex digest of the archive bytes.
    pub fn package(sha256: &str) -> Option<Self> {
        is_sha256_hex(sha256).then(|| Self::Package(sha256.to_owned()))
    }

    pub fn world_base(sha256: &str) -> Option<Self> {
        is_sha256_hex(sha256).then(|| Self::WorldBase(sha256.to_owned()))
    }

    pub fn world_tile(sha256: &str) -> Option<Self> {
        is_sha256_hex(sha256).then(|| Self::WorldTile(sha256.to_owned()))
    }

    pub fn transit_calibration(package_sha256: &str) -> Option<Self> {
        is_sha256_hex(package_sha256).then(|| Self::TransitCalibration(package_sha256.to_owned()))
    }

    pub fn calibration_record(package_sha256: &str) -> Option<Self> {
        is_sha256_hex(package_sha256).then(|| Self::CalibrationRecord(package_sha256.to_owned()))
    }

    /// `slug` is the railway's short name, never its ODPT identifier; `date` is `YYYY-MM-DD`.
    pub fn transit_network(slug: &str, date: &str) -> Option<Self> {
        let date = ServiceDate::try_from(date.to_owned()).ok()?;
        is_valid_railway_slug(slug).then(|| Self::TransitNetwork(slug.to_owned(), date))
    }

    pub fn transit_live(slug: &str) -> Option<Self> {
        is_valid_railway_slug(slug).then(|| Self::TransitLive(slug.to_owned()))
    }

    /// Made from the operator's rail feed, and gone when the feed is switched
    /// off. A calibration is not: it comes with the station's package.
    pub fn is_rail_feed(&self) -> bool {
        matches!(self, Self::TransitIndex | Self::TransitNetwork(..) | Self::TransitLive(_))
    }

    /// The SHA-256 a content-addressed artifact is named by. Its bytes can
    /// never change.
    fn content_sha256(&self) -> Option<&str> {
        match self {
            Self::Package(sha256) | Self::WorldBase(sha256) | Self::WorldTile(sha256) => Some(sha256),
            Self::Catalog | Self::Directory(_) | Self::Overlay(_) | Self::WorldIndex | Self::ReleaseRecord => None,
            Self::TransitIndex
            | Self::TransitCalibration(_)
            | Self::CalibrationRecord(_)
            | Self::TransitNetwork(..)
            | Self::TransitLive(_)
            | Self::TransitRecord(_)
            | Self::TransitOwner => None,
        }
    }

    /// Object path, relative to the CDN root.
    pub fn path(&self) -> String {
        match self {
            Self::Catalog => "catalog.json".to_owned(),
            Self::Directory(station) => format!("stations/{station}/directory.json"),
            Self::Overlay(station) => format!("stations/{station}/overlay.json"),
            Self::Package(sha256) => format!("packages/{sha256}.knznav"),
            Self::WorldIndex => "world/index.json".to_owned(),
            Self::ReleaseRecord => "private/release.json".to_owned(),
            Self::WorldBase(sha256) => format!("world/base/{sha256}"),
            Self::WorldTile(sha256) => format!("world/tiles/{sha256}"),
            Self::TransitIndex => "transit/index.json".to_owned(),
            Self::TransitCalibration(package_sha256) => format!("transit/calibration/{package_sha256}.json"),
            Self::CalibrationRecord(package_sha256) => format!("private/calibration/{package_sha256}.json"),
            Self::TransitNetwork(slug, date) => format!("transit/network/{slug}/{date}.json"),
            Self::TransitLive(slug) => format!("transit/live/{slug}.json"),
            Self::TransitRecord(slug) => format!("private/transit/{slug}.json"),
            Self::TransitOwner => "private/transit-owner.json".to_owned(),
        }
    }

    pub fn content_type(&self) -> &'static str {
        match self {
            Self::Package(_) => "application/vnd.kanizu.knznav+zip",
            Self::WorldTile(_) => "model/gltf-binary",
            _ => "application/json; charset=utf-8",
        }
    }

    /// The caching contract of ADR-04.
    ///
    /// - A package, a world base map or a building tile is content-addressed:
    ///   its bytes can never change, so it is cached for a year and marked
    ///   `immutable`.
    /// - The catalog and directory are short-lived, but an edge may keep
    ///   serving the last copy for a day if the origin is down
    ///   (`stale-if-error`): an old store list beats none.
    /// - The overlay carries elevator outages. It is cached for seconds and
    ///   never served stale on error: the client must notice a dead origin,
    ///   raise its stale badge and stop trusting step-free routes.
    /// - The world index is short-lived and always revalidated, so a
    ///   withdrawn station leaves the map within minutes. A calibration too,
    ///   so a corrected one arrives as fast.
    /// - Live trains are cached for seconds and, like outages, never served
    ///   stale on error: an old sighting must not pass for a new one.
    pub fn cache_control(&self) -> &'static str {
        match self {
            Self::Package(_) | Self::WorldBase(_) | Self::WorldTile(_) => "public, max-age=31536000, immutable",
            Self::Catalog => "public, max-age=60, stale-while-revalidate=300, stale-if-error=86400",
            Self::Directory(_) => "public, max-age=300, stale-while-revalidate=600, stale-if-error=86400",
            Self::Overlay(_) => "public, max-age=15, must-revalidate",
            Self::WorldIndex | Self::TransitCalibration(_) => "public, max-age=300, must-revalidate",
            Self::TransitIndex => "public, max-age=300",
            Self::TransitNetwork(..) => "public, max-age=3600",
            Self::TransitLive(_) => "public, max-age=10, must-revalidate",
            Self::ReleaseRecord | Self::CalibrationRecord(_) | Self::TransitRecord(_) | Self::TransitOwner => "no-store",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub bytes: Bytes,
    /// Strong entity tag: the quoted SHA-256 of `bytes`.
    pub etag: String,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("artifact bytes do not hash to their key")]
    HashMismatch,
    #[error("another gateway has been changing the same files for too long")]
    Locked,
    #[error("the gateway's own record {0} cannot be read")]
    Record(String),
    #[error("snapshot store I/O failed: {0}")]
    Io(#[from] std::io::Error),
}

fn etag_of(key: &ArtifactKey, bytes: &[u8]) -> String {
    match key.content_sha256() {
        // Already the hash of the bytes; a package can be megabytes.
        Some(sha256) => format!("\"{sha256}\""),
        None => format!("\"{}\"", sha256_hex(bytes)),
    }
}

/// Refuses an artifact whose bytes are not what its name says they are.
fn check(key: &ArtifactKey, bytes: &[u8]) -> Result<(), StoreError> {
    match key.content_sha256() {
        Some(sha256) if sha256_hex(bytes) != sha256 => Err(StoreError::HashMismatch),
        _ => Ok(()),
    }
}

/// The right to change some of the files. Dropping it gives it up.
#[must_use]
pub struct StoreLock {
    _held: Box<dyn Send + Sync>,
}

#[async_trait]
pub trait SnapshotStore: Send + Sync {
    /// Does everything that can go wrong in writing `bytes` under `key`, short
    /// of letting a reader see them. Dropping the result discards them.
    async fn stage<'a>(&'a self, key: &ArtifactKey, bytes: Bytes) -> Result<Box<dyn Staged + 'a>, StoreError>;

    async fn get(&self, key: &ArtifactKey) -> Result<Option<Artifact>, StoreError>;

    /// Whether there is anything under `key`, without reading it.
    async fn exists(&self, key: &ArtifactKey) -> Result<bool, StoreError>;

    /// Publishes `bytes` under `key` at once. Returns the new entity tag.
    async fn put(&self, key: &ArtifactKey, bytes: Bytes) -> Result<String, StoreError> {
        self.stage(key, bytes).await?.promote().await
    }

    /// Unpublishes `key`. Removing what is not there is not an error.
    async fn remove(&self, key: &ArtifactKey) -> Result<(), StoreError>;

    /// Every published artifact that [`is_rail_feed`](ArtifactKey::is_rail_feed).
    async fn rail_feed_keys(&self) -> Result<Vec<ArtifactKey>, StoreError>;

    /// The SHA-256 of every package that has a calibration file, public or
    /// private. A repository may not know of them.
    async fn calibrated_packages(&self) -> Result<BTreeSet<String>, StoreError>;

    /// Waits for the right to change rail files, which one holder has at a
    /// time among all gateways that share these objects.
    async fn lock_rail_feed(&self) -> Result<StoreLock, StoreError>;

    /// The same for releases: the catalog, the world index, directories and calibrations.
    async fn lock_releases(&self) -> Result<StoreLock, StoreError>;
}

/// An artifact that is written but not yet published.
#[async_trait]
pub trait Staged: Send {
    /// Publishes it, replacing any earlier object in one step: a concurrent
    /// reader sees the old object or the new one, never a mixture. Returns the
    /// new entity tag.
    async fn promote(self: Box<Self>) -> Result<String, StoreError>;
}

/// Keeps artifacts in process memory. For tests and throwaway demos.
#[derive(Debug, Default)]
pub struct MemoryStore {
    objects: Mutex<HashMap<ArtifactKey, Artifact>>,
    rail: Arc<tokio::sync::Mutex<()>>,
    releases: Arc<tokio::sync::Mutex<()>>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }
}

struct StagedInMemory<'a> {
    store: &'a MemoryStore,
    key: ArtifactKey,
    artifact: Artifact,
}

#[async_trait]
impl Staged for StagedInMemory<'_> {
    async fn promote(self: Box<Self>) -> Result<String, StoreError> {
        let etag = self.artifact.etag.clone();
        self.store.objects.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(self.key, self.artifact);
        Ok(etag)
    }
}

#[async_trait]
impl SnapshotStore for MemoryStore {
    async fn stage<'a>(&'a self, key: &ArtifactKey, bytes: Bytes) -> Result<Box<dyn Staged + 'a>, StoreError> {
        check(key, &bytes)?;
        let etag = etag_of(key, &bytes);
        Ok(Box::new(StagedInMemory { store: self, key: key.clone(), artifact: Artifact { bytes, etag } }))
    }

    async fn get(&self, key: &ArtifactKey) -> Result<Option<Artifact>, StoreError> {
        Ok(self.objects.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(key).cloned())
    }

    async fn exists(&self, key: &ArtifactKey) -> Result<bool, StoreError> {
        Ok(self.objects.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).contains_key(key))
    }

    async fn remove(&self, key: &ArtifactKey) -> Result<(), StoreError> {
        self.objects.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(key);
        Ok(())
    }

    async fn rail_feed_keys(&self) -> Result<Vec<ArtifactKey>, StoreError> {
        Ok(self.objects.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).keys().filter(|key| key.is_rail_feed()).cloned().collect())
    }

    async fn calibrated_packages(&self) -> Result<BTreeSet<String>, StoreError> {
        let objects = self.objects.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let package = |key: &ArtifactKey| match key {
            ArtifactKey::TransitCalibration(sha256) | ArtifactKey::CalibrationRecord(sha256) => Some(sha256.clone()),
            _ => None,
        };
        Ok(objects.keys().filter_map(package).collect())
    }

    async fn lock_rail_feed(&self) -> Result<StoreLock, StoreError> {
        Ok(StoreLock { _held: Box::new(self.rail.clone().lock_owned().await) })
    }

    async fn lock_releases(&self) -> Result<StoreLock, StoreError> {
        Ok(StoreLock { _held: Box::new(self.releases.clone().lock_owned().await) })
    }
}

/// Longer than a gateway takes to compile an operator's timetables, or to write a release.
const LOCK_TIMEOUT: Duration = Duration::from_secs(30);
const LOCK_RETRY: Duration = Duration::from_millis(20);

/// Writes artifacts under a directory laid out exactly like the CDN, so the
/// directory can be synced to object storage or served as-is, except for
/// `private/`, which is the gateway's own.
#[derive(Debug)]
pub struct LocalFsStore {
    root: PathBuf,
    temp_counter: AtomicU64,
}

impl LocalFsStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into(), temp_counter: AtomicU64::new(0) }
    }

    /// Names in a directory of the store; none when it does not exist.
    async fn names(&self, dir: &str) -> Result<Vec<String>, StoreError> {
        let mut names = Vec::new();
        let mut entries = match tokio::fs::read_dir(self.root.join(dir)).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(names),
            Err(error) => return Err(error.into()),
        };
        while let Some(entry) = entries.next_entry().await? {
            names.extend(entry.file_name().into_string());
        }
        Ok(names)
    }

    /// An advisory lock on a file, which the system releases when its holder dies.
    async fn lock(&self, path: &str) -> Result<StoreLock, StoreError> {
        let path = self.root.join(path);
        tokio::fs::create_dir_all(path.parent().expect("locks have a directory")).await?;
        let file = tokio::fs::OpenOptions::new().create(true).append(true).open(path).await?.into_std().await;
        let give_up = tokio::time::Instant::now() + LOCK_TIMEOUT;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(StoreLock { _held: Box::new(file) }),
                Err(std::fs::TryLockError::WouldBlock) if tokio::time::Instant::now() < give_up => tokio::time::sleep(LOCK_RETRY).await,
                Err(std::fs::TryLockError::WouldBlock) => return Err(StoreError::Locked),
                Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
            }
        }
    }
}

struct StagedFile {
    /// Beside `path`, so the rename never crosses a filesystem. `None` once
    /// there is nothing left to rename.
    temp: Option<PathBuf>,
    path: PathBuf,
    etag: String,
}

#[async_trait]
impl Staged for StagedFile {
    async fn promote(mut self: Box<Self>) -> Result<String, StoreError> {
        if let Some(temp) = &self.temp {
            tokio::fs::rename(temp, &self.path).await?;
            self.temp = None;
        }
        Ok(std::mem::take(&mut self.etag))
    }
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        if let Some(temp) = &self.temp {
            let _ = std::fs::remove_file(temp);
        }
    }
}

#[async_trait]
impl SnapshotStore for LocalFsStore {
    /// Write-to-temporary, flush to disk, and on promotion rename. The rename
    /// is atomic on POSIX filesystems, so a crash mid-write leaves the previous
    /// artifact intact and a reader never opens a half-written file.
    async fn stage<'a>(&'a self, key: &ArtifactKey, bytes: Bytes) -> Result<Box<dyn Staged + 'a>, StoreError> {
        check(key, &bytes)?;
        let mut staged = Box::new(StagedFile { temp: None, path: self.root.join(key.path()), etag: etag_of(key, &bytes) });
        // Same name means same bytes: an existing object is already complete.
        if key.content_sha256().is_some() && tokio::fs::try_exists(&staged.path).await? {
            return Ok(staged);
        }
        let parent = staged.path.parent().expect("artifact paths have a parent");
        tokio::fs::create_dir_all(parent).await?;
        let temp = parent.join(format!(".tmp-{}-{}", std::process::id(), self.temp_counter.fetch_add(1, Ordering::Relaxed)));
        staged.temp = Some(temp.clone());
        let mut file = tokio::fs::File::create(&temp).await?;
        tokio::io::AsyncWriteExt::write_all(&mut file, &bytes).await?;
        file.sync_all().await?;
        Ok(staged)
    }

    async fn get(&self, key: &ArtifactKey) -> Result<Option<Artifact>, StoreError> {
        match tokio::fs::read(self.root.join(key.path())).await {
            Ok(bytes) => Ok(Some(Artifact { etag: etag_of(key, &bytes), bytes: bytes.into() })),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    async fn exists(&self, key: &ArtifactKey) -> Result<bool, StoreError> {
        Ok(tokio::fs::try_exists(self.root.join(key.path())).await?)
    }

    async fn remove(&self, key: &ArtifactKey) -> Result<(), StoreError> {
        match tokio::fs::remove_file(self.root.join(key.path())).await {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    async fn rail_feed_keys(&self) -> Result<Vec<ArtifactKey>, StoreError> {
        let mut keys = Vec::new();
        if tokio::fs::try_exists(self.root.join(ArtifactKey::TransitIndex.path())).await? {
            keys.push(ArtifactKey::TransitIndex);
        }
        keys.extend(self.names("transit/live").await?.iter().filter_map(|name| ArtifactKey::transit_live(name.strip_suffix(".json")?)));
        for slug in self.names("transit/network").await?.iter().filter(|slug| is_valid_railway_slug(slug)) {
            let dates = self.names(&format!("transit/network/{slug}")).await?;
            keys.extend(dates.iter().filter_map(|name| ArtifactKey::transit_network(slug, name.strip_suffix(".json")?)));
        }
        Ok(keys)
    }

    async fn calibrated_packages(&self) -> Result<BTreeSet<String>, StoreError> {
        let mut names = self.names("transit/calibration").await?;
        names.extend(self.names("private/calibration").await?);
        Ok(names.iter().filter_map(|name| name.strip_suffix(".json")).filter(|sha256| is_sha256_hex(sha256)).map(str::to_owned).collect())
    }

    async fn lock_rail_feed(&self) -> Result<StoreLock, StoreError> {
        self.lock("private/transit/.lock").await
    }

    async fn lock_releases(&self) -> Result<StoreLock, StoreError> {
        self.lock("private/calibration/.lock").await
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn keys_reject_anything_that_could_leave_the_namespace() {
        assert_eq!(ArtifactKey::directory("aoba-north").unwrap().path(), "stations/aoba-north/directory.json");
        assert_eq!(ArtifactKey::overlay("aoba-north").unwrap().path(), "stations/aoba-north/overlay.json");
        let sha = "a".repeat(64);
        assert_eq!(ArtifactKey::package(&sha).unwrap().path(), format!("packages/{sha}.knznav"));
        assert_eq!(ArtifactKey::WorldIndex.path(), "world/index.json");
        assert_eq!(ArtifactKey::world_base(&sha).unwrap().path(), format!("world/base/{sha}"));
        assert_eq!(ArtifactKey::world_tile(&sha).unwrap().path(), format!("world/tiles/{sha}"));
        assert_eq!(ArtifactKey::TransitIndex.path(), "transit/index.json");
        assert_eq!(ArtifactKey::transit_calibration(&sha).unwrap().path(), format!("transit/calibration/{sha}.json"));
        assert_eq!(ArtifactKey::transit_network("toei-paper", "2030-01-02").unwrap().path(), "transit/network/toei-paper/2030-01-02.json");
        assert_eq!(ArtifactKey::transit_live("toei-paper").unwrap().path(), "transit/live/toei-paper.json");
        for bad in ["../secrets", "a/b", "", "A", "-a", "a_b", "a.b", "odpt.Railway:Toei.Paper", "é", &"a".repeat(64)] {
            assert!(ArtifactKey::directory(bad).is_none() && ArtifactKey::overlay(bad).is_none(), "{bad}");
            assert!(ArtifactKey::transit_live(bad).is_none() && ArtifactKey::transit_network(bad, "2030-01-02").is_none(), "{bad}");
        }
        for bad in ["", "2030-02-30", "2030-1-2", "20300102", "2030-01-02/..", "../../01-02", "2030-01-０2"] {
            assert!(ArtifactKey::transit_network("toei-paper", bad).is_none(), "{bad}");
        }
        for bad in ["abc", &"g".repeat(64), &"A".repeat(64), &format!("{}/..", "a".repeat(61))] {
            assert!(ArtifactKey::package(bad).is_none(), "{bad}");
            assert!(ArtifactKey::world_base(bad).is_none() && ArtifactKey::world_tile(bad).is_none(), "{bad}");
            assert!(ArtifactKey::transit_calibration(bad).is_none() && ArtifactKey::calibration_record(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn cache_policy_is_immutable_for_packages_and_short_for_live_data() {
        let package = ArtifactKey::package(&"0".repeat(64)).unwrap();
        assert_eq!(package.cache_control(), "public, max-age=31536000, immutable");
        let max_age = |key: &ArtifactKey| -> u32 { key.cache_control().split("max-age=").nth(1).unwrap().split(',').next().unwrap().parse().unwrap() };
        let (catalog, directory, overlay) = (ArtifactKey::Catalog, ArtifactKey::directory("a").unwrap(), ArtifactKey::overlay("a").unwrap());
        assert!(max_age(&overlay) < max_age(&catalog) && max_age(&catalog) <= max_age(&directory) && max_age(&directory) <= 300);
        for key in [&catalog, &directory, &overlay] {
            assert!(!key.cache_control().contains("immutable"));
        }
        assert!(!overlay.cache_control().contains("stale-if-error"), "outage data must not outlive a dead origin");
    }

    async fn exercise(store: &dyn SnapshotStore) {
        assert!(store.get(&ArtifactKey::Catalog).await.unwrap().is_none());
        let first = store.put(&ArtifactKey::Catalog, Bytes::from_static(b"{\"v\":1}")).await.unwrap();
        let second = store.put(&ArtifactKey::Catalog, Bytes::from_static(b"{\"v\":2}")).await.unwrap();
        assert_ne!(first, second);
        let read = store.get(&ArtifactKey::Catalog).await.unwrap().unwrap();
        assert_eq!((read.bytes.as_ref(), read.etag), (&b"{\"v\":2}"[..], second));
        // Staged bytes are nobody's business until they are promoted.
        drop(store.stage(&ArtifactKey::Catalog, Bytes::from_static(b"{\"v\":3}")).await.unwrap());
        let staged = store.stage(&ArtifactKey::Catalog, Bytes::from_static(b"{\"v\":4}")).await.unwrap();
        assert_eq!(store.get(&ArtifactKey::Catalog).await.unwrap().unwrap().bytes.as_ref(), b"{\"v\":2}");
        let etag = staged.promote().await.unwrap();
        let read = store.get(&ArtifactKey::Catalog).await.unwrap().unwrap();
        assert_eq!((read.bytes.as_ref(), read.etag), (&b"{\"v\":4}"[..], etag));

        let package = b"not really a zip";
        for content_addressed in [ArtifactKey::package, ArtifactKey::world_base, ArtifactKey::world_tile] {
            exercise_content_addressed(store, content_addressed(&sha256_hex(package)).unwrap(), package).await;
        }

        // A calibration is named by its package: other bytes may replace it, and its tag is its own.
        let calibration = ArtifactKey::transit_calibration(&sha256_hex(package)).unwrap();
        for body in [&b"{\"seq\":1}"[..], b"{\"seq\":2}"] {
            assert_eq!(store.put(&calibration, Bytes::from_static(body)).await.unwrap(), format!("\"{}\"", sha256_hex(body)));
        }

        // The gateway's own records are not files of the feed: they outlive them.
        assert_eq!(store.calibrated_packages().await.unwrap(), BTreeSet::from([sha256_hex(package)]));
        let only_recorded = ArtifactKey::calibration_record(&sha256_hex(b"withdrawn")).unwrap();
        store.put(&only_recorded, Bytes::from_static(b"{}")).await.unwrap();
        assert_eq!(store.calibrated_packages().await.unwrap(), BTreeSet::from([sha256_hex(package), sha256_hex(b"withdrawn")]));
        let records = [
            ArtifactKey::ReleaseRecord,
            ArtifactKey::TransitRecord("toei-paper".into()),
            ArtifactKey::TransitOwner,
            ArtifactKey::calibration_record(&sha256_hex(package)).unwrap(),
        ];
        for key in &records {
            store.put(key, Bytes::from_static(b"{}")).await.unwrap();
        }

        // The files of a rail feed can be listed and removed. Nothing else is listed.
        assert!(store.rail_feed_keys().await.unwrap().is_empty());
        let network = |date| ArtifactKey::transit_network("toei-paper", date).unwrap();
        let feed = [ArtifactKey::TransitIndex, ArtifactKey::transit_live("toei-ink").unwrap(), network("2030-01-01"), network("2030-01-02")];
        for key in &feed {
            store.put(key, Bytes::from_static(b"{}")).await.unwrap();
        }
        assert_eq!(store.rail_feed_keys().await.unwrap().into_iter().collect::<HashSet<_>>(), feed.iter().cloned().collect());
        for key in &feed {
            store.remove(key).await.unwrap();
            store.remove(key).await.unwrap();
            assert!(store.get(key).await.unwrap().is_none());
        }
        assert!(store.rail_feed_keys().await.unwrap().is_empty());
        for kept in records.iter().chain([&calibration, &ArtifactKey::Catalog]) {
            assert!(store.get(kept).await.unwrap().is_some(), "{kept:?}");
        }
    }

    /// `a` and `b` are two gateways' views of the same objects.
    async fn exercise_lock(a: &dyn SnapshotStore, b: &dyn SnapshotStore) {
        let held = a.lock_rail_feed().await.unwrap();
        for store in [a, b] {
            assert!(tokio::time::timeout(Duration::from_millis(100), store.lock_rail_feed()).await.is_err(), "one holder at a time");
        }
        drop(held);
        drop(b.lock_rail_feed().await.unwrap());
        let _again = a.lock_rail_feed().await.unwrap();
        // Trains never hold up a release.
        let held = a.lock_releases().await.unwrap();
        for store in [a, b] {
            assert!(tokio::time::timeout(Duration::from_millis(100), store.lock_releases()).await.is_err(), "one holder at a time");
        }
        drop(held);
        drop(b.lock_releases().await.unwrap());
    }

    async fn exercise_content_addressed(store: &dyn SnapshotStore, key: ArtifactKey, package: &'static [u8]) {
        let etag = store.put(&key, Bytes::from_static(package)).await.unwrap();
        assert_eq!(etag, format!("\"{}\"", sha256_hex(package)));
        assert_eq!(store.put(&key, Bytes::from_static(package)).await.unwrap(), etag, "republishing the same bytes is a no-op");
        assert_eq!(store.get(&key).await.unwrap().unwrap().bytes.as_ref(), package);
        assert!(matches!(store.put(&key, Bytes::from_static(b"tampered")).await, Err(StoreError::HashMismatch)));
        assert_eq!(store.get(&key).await.unwrap().unwrap().bytes.as_ref(), package, "a refused write changes nothing");
        assert!(store.exists(&key).await.unwrap());
        assert!(!store.exists(&ArtifactKey::package(&"0".repeat(64)).unwrap()).await.unwrap());
    }

    #[tokio::test]
    async fn memory_store_contract() {
        let store = MemoryStore::new();
        exercise(&store).await;
        exercise_lock(&store, &store).await;
    }

    #[tokio::test]
    async fn local_fs_store_contract_and_atomic_layout() {
        let root = std::env::temp_dir().join(format!("nav-gateway-store-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = LocalFsStore::new(&root);
        exercise(&store).await;
        exercise_lock(&store, &LocalFsStore::new(&root)).await;
        store.put(&ArtifactKey::overlay("aoba-north").unwrap(), Bytes::from_static(b"{}")).await.unwrap();
        assert!(root.join("stations/aoba-north/overlay.json").is_file());
        // No temporary survives a completed or a discarded write.
        let mut pending = vec![root.clone()];
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                assert!(!entry.file_name().to_string_lossy().starts_with(".tmp-"), "{:?}", entry.path());
                if entry.file_type().unwrap().is_dir() {
                    pending.push(entry.path());
                }
            }
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
