//! Where published artifacts live, and how a CDN may cache each of them.
//!
//! [`ArtifactKey`] is the whole object namespace. A key can only be built
//! from a validated station id or SHA-256, so no request can name a path
//! outside it, and each key knows its own `Cache-Control`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use async_trait::async_trait;
use bytes::Bytes;

use crate::model::{is_sha256_hex, is_valid_station_id};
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

    /// The SHA-256 a content-addressed artifact is named by. Its bytes can
    /// never change.
    fn content_sha256(&self) -> Option<&str> {
        match self {
            Self::Package(sha256) | Self::WorldBase(sha256) | Self::WorldTile(sha256) => Some(sha256),
            Self::Catalog | Self::Directory(_) | Self::Overlay(_) | Self::WorldIndex => None,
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
            Self::WorldBase(sha256) => format!("world/base/{sha256}"),
            Self::WorldTile(sha256) => format!("world/tiles/{sha256}"),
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
    ///   withdrawn station leaves the map within minutes.
    pub fn cache_control(&self) -> &'static str {
        match self {
            Self::Package(_) | Self::WorldBase(_) | Self::WorldTile(_) => "public, max-age=31536000, immutable",
            Self::Catalog => "public, max-age=60, stale-while-revalidate=300, stale-if-error=86400",
            Self::Directory(_) => "public, max-age=300, stale-while-revalidate=600, stale-if-error=86400",
            Self::Overlay(_) => "public, max-age=15, must-revalidate",
            Self::WorldIndex => "public, max-age=300, must-revalidate",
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

#[async_trait]
pub trait SnapshotStore: Send + Sync {
    /// Publishes `bytes` under `key`, replacing any earlier object in one
    /// step: a concurrent reader sees the old object or the new one, never a
    /// mixture. Returns the new entity tag.
    async fn put(&self, key: &ArtifactKey, bytes: Bytes) -> Result<String, StoreError>;

    async fn get(&self, key: &ArtifactKey) -> Result<Option<Artifact>, StoreError>;

    /// Takes `key` off the CDN. Removing what is not there is not an error.
    async fn remove(&self, key: &ArtifactKey) -> Result<(), StoreError>;
}

/// Keeps artifacts in process memory. For tests and throwaway demos.
#[derive(Debug, Default)]
pub struct MemoryStore {
    objects: Mutex<HashMap<ArtifactKey, Artifact>>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl SnapshotStore for MemoryStore {
    async fn put(&self, key: &ArtifactKey, bytes: Bytes) -> Result<String, StoreError> {
        check(key, &bytes)?;
        let etag = etag_of(key, &bytes);
        self.objects.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(key.clone(), Artifact { bytes, etag: etag.clone() });
        Ok(etag)
    }

    async fn get(&self, key: &ArtifactKey) -> Result<Option<Artifact>, StoreError> {
        Ok(self.objects.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(key).cloned())
    }

    async fn remove(&self, key: &ArtifactKey) -> Result<(), StoreError> {
        self.objects.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(key);
        Ok(())
    }
}

/// Writes artifacts under a directory laid out exactly like the CDN, so the
/// directory can be synced to object storage or served as-is.
#[derive(Debug)]
pub struct LocalFsStore {
    root: PathBuf,
    temp_counter: AtomicU64,
}

impl LocalFsStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into(), temp_counter: AtomicU64::new(0) }
    }
}

#[async_trait]
impl SnapshotStore for LocalFsStore {
    /// Write-to-temporary, flush to disk, rename. The rename is atomic on
    /// POSIX filesystems, so a crash mid-write leaves the previous artifact
    /// intact and a reader never opens a half-written file.
    async fn put(&self, key: &ArtifactKey, bytes: Bytes) -> Result<String, StoreError> {
        check(key, &bytes)?;
        let etag = etag_of(key, &bytes);
        let path = self.root.join(key.path());
        // Same name means same bytes: an existing object is already complete.
        if key.content_sha256().is_some() && tokio::fs::try_exists(&path).await? {
            return Ok(etag);
        }
        let parent = path.parent().expect("artifact paths have a parent");
        tokio::fs::create_dir_all(parent).await?;
        // The temporary sits beside its target so the rename never crosses a filesystem.
        let temp = parent.join(format!(".tmp-{}-{}", std::process::id(), self.temp_counter.fetch_add(1, Ordering::Relaxed)));
        let written = async {
            let mut file = tokio::fs::File::create(&temp).await?;
            tokio::io::AsyncWriteExt::write_all(&mut file, &bytes).await?;
            file.sync_all().await?;
            tokio::fs::rename(&temp, &path).await
        }
        .await;
        if let Err(error) = written {
            let _ = tokio::fs::remove_file(&temp).await;
            return Err(error.into());
        }
        Ok(etag)
    }

    async fn get(&self, key: &ArtifactKey) -> Result<Option<Artifact>, StoreError> {
        match tokio::fs::read(self.root.join(key.path())).await {
            Ok(bytes) => Ok(Some(Artifact { etag: etag_of(key, &bytes), bytes: bytes.into() })),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    async fn remove(&self, key: &ArtifactKey) -> Result<(), StoreError> {
        match tokio::fs::remove_file(self.root.join(key.path())).await {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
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
        for bad in ["../secrets", "a/b", "", "A"] {
            assert!(ArtifactKey::directory(bad).is_none() && ArtifactKey::overlay(bad).is_none(), "{bad}");
        }
        for bad in ["abc", &"g".repeat(64), &"A".repeat(64), &format!("{}/..", "a".repeat(61))] {
            assert!(ArtifactKey::package(bad).is_none(), "{bad}");
            assert!(ArtifactKey::world_base(bad).is_none() && ArtifactKey::world_tile(bad).is_none(), "{bad}");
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
        store.remove(&ArtifactKey::Catalog).await.unwrap();
        assert!(store.get(&ArtifactKey::Catalog).await.unwrap().is_none());
        store.remove(&ArtifactKey::Catalog).await.expect("removing nothing is fine");

        let package = b"not really a zip";
        for content_addressed in [ArtifactKey::package, ArtifactKey::world_base, ArtifactKey::world_tile] {
            exercise_content_addressed(store, content_addressed(&sha256_hex(package)).unwrap(), package).await;
        }
    }

    async fn exercise_content_addressed(store: &dyn SnapshotStore, key: ArtifactKey, package: &'static [u8]) {
        let etag = store.put(&key, Bytes::from_static(package)).await.unwrap();
        assert_eq!(etag, format!("\"{}\"", sha256_hex(package)));
        assert_eq!(store.put(&key, Bytes::from_static(package)).await.unwrap(), etag, "republishing the same bytes is a no-op");
        assert_eq!(store.get(&key).await.unwrap().unwrap().bytes.as_ref(), package);
        assert!(matches!(store.put(&key, Bytes::from_static(b"tampered")).await, Err(StoreError::HashMismatch)));
        assert_eq!(store.get(&key).await.unwrap().unwrap().bytes.as_ref(), package, "a refused write changes nothing");
    }

    #[tokio::test]
    async fn memory_store_contract() {
        exercise(&MemoryStore::new()).await;
    }

    #[tokio::test]
    async fn local_fs_store_contract_and_atomic_layout() {
        let root = std::env::temp_dir().join(format!("nav-gateway-store-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = LocalFsStore::new(&root);
        exercise(&store).await;
        store.put(&ArtifactKey::overlay("aoba-north").unwrap(), Bytes::from_static(b"{}")).await.unwrap();
        assert!(root.join("stations/aoba-north/overlay.json").is_file());
        // No temporary survives a completed write.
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
