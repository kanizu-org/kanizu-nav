//! The publish pipeline and its failover rules.
//!
//! ```text
//!   upstream ──fetch──▶ last-known-good snapshot ─┐
//!                                                 ├─▶ directory.json ─┐
//!   package ──▶ Helmert alignment (RMS gate) ─────┘                   ├─▶ SnapshotStore ──▶ CDN
//!   emergency overrides ──────────────────────────▶ overlay.json ─────┤
//!   publications ──▶ catalog.json, world/index.json ──▶ Ed25519 ──────┤
//!   reviewed calibrations ──▶ transit/calibration/ ──▶ Ed25519 ───────┘
//! ```
//!
//! Two properties hold everywhere in this module:
//!
//! - **An upstream outage never takes anything down.** A failed fetch marks
//!   the station's upstream degraded and the pipeline continues from the
//!   last-known-good snapshot. Published artifacts stay where they are.
//! - **Overrides never wait for the upstream.** `overlay.json` is rebuilt
//!   from the gateway's own data, so an operator can take an elevator out of
//!   service while the upstream is unreachable.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use knz_core::routing::overlay::MULTIPLIER_RANGE;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::alignment::{self, Aligner, AlignmentError, AlignmentReport};
use crate::artifacts::catalog::{Catalog, CatalogStation, ReleaseRecord, Revisions};
use crate::artifacts::overlay::Banners;
use crate::artifacts::world_index::{WorldIndexError, WorldStation};
use crate::artifacts::{catalog, directory, overlay, world_index};
use crate::clock::{Clock, UnixMillis};
use crate::config::PipelineConfig;
use crate::model::{
    is_valid_station_id, AuditEntry, AuditFilter, CalibrationId, CalibrationStatus, ControlPoint, EmergencyOverride, L10n, Listing, NewAudit, OverlayStamp,
    OverrideKind, PackageRef, Publication, SavedAlignment, SavedCalibration, SnapOutcome, Station, StationRevision,
};
use crate::package::{AssetInfo, LevelInfo, StationPackage};
use crate::repo::{first_broken_link, NewAlignment, RepoError, Repository};
use crate::signing::{canonical_json, verify_catalog, verify_in, CatalogSigner, PublicKeyInfo, SigningDomain, VerifyError};
use crate::store::{Artifact, ArtifactKey, SnapshotStore, StoreError};
use crate::transit::calibration::{self, CalibrationRecord, CalibrationRefusal, CalibrationSummary, CheckedCalibration};
use crate::upstream::{HealthStatus, UpstreamError, UpstreamHealth, UpstreamProvider, UpstreamSnapshot};
use crate::{helmert, sha256_hex};

const MAX_REASON_CHARS: usize = 200;
const MIN_OVERRIDE_TTL_MS: i64 = 60_000;
/// Stands for the revision of a withdrawal from before there were any.
const UNRECORDED_WITHDRAWAL: &str = "withdrawn";

#[derive(Debug, thiserror::Error)]
pub enum GatewayError {
    #[error("station `{0}` does not exist")]
    UnknownStation(String),
    #[error("override `{0}` does not exist or is already cleared")]
    UnknownOverride(String),
    #[error("{0}")]
    Invalid(String),
    #[error("the package was refused: {0}")]
    Package(String),
    #[error("station `{0}` has no package yet")]
    NoPackage(String),
    #[error("station `{0}` has no saved alignment")]
    NoAlignment(String),
    /// ADR-04: an alignment at or over the RMS gate is never saved or published.
    #[error("alignment RMS is {:.3} m; publishing requires less than {} m", .0.rms_m, helmert::RMS_GATE_M)]
    AlignmentGate(Box<AlignmentReport>),
    #[error("station `{0}` is not published")]
    NotPublished(String),
    /// What the publish was prepared from is no longer the latest.
    #[error("station `{0}` was changed or published elsewhere in the meantime; check its package and try again")]
    Overtaken(String),
    #[error("the gateway has no package {0}")]
    UnknownPackage(String),
    #[error("the station has no such calibration")]
    UnknownCalibration,
    #[error(transparent)]
    Calibration(#[from] CalibrationRefusal),
    /// Clients must never be given a lower `calibration_seq` than they had.
    #[error("calibration_seq {0} is not newer than the package's last one")]
    StaleCalibration(u64),
    #[error("the calibration is not published")]
    CalibrationNotPublished,
    #[error(transparent)]
    WorldIndex(#[from] WorldIndexError),
    #[error("no upstream data to publish: {0}, and no earlier snapshot exists")]
    NoUpstreamData(UpstreamError),
    #[error(transparent)]
    Repo(#[from] RepoError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl GatewayError {
    /// Stable machine-readable name, used in API errors and audit entries.
    pub fn code(&self) -> &'static str {
        match self {
            Self::UnknownStation(_) => "unknown_station",
            Self::UnknownOverride(_) => "unknown_override",
            Self::Invalid(_) => "invalid_request",
            Self::Package(_) => "package_refused",
            Self::NoPackage(_) => "no_package",
            Self::NoAlignment(_) => "no_alignment",
            Self::AlignmentGate(_) => "alignment_gate_failed",
            Self::NotPublished(_) => "not_published",
            Self::Overtaken(_) => "publish_overtaken",
            Self::UnknownPackage(_) => "unknown_package",
            Self::UnknownCalibration => "unknown_calibration",
            Self::Calibration(_) => "calibration_refused",
            Self::StaleCalibration(_) => "calibration_stale",
            Self::CalibrationNotPublished => "calibration_not_published",
            Self::WorldIndex(_) => "world_index_refused",
            Self::NoUpstreamData(_) => "no_upstream_data",
            Self::Repo(_) | Self::Store(_) => "internal",
        }
    }
}

impl From<AlignmentError> for GatewayError {
    fn from(error: AlignmentError) -> Self {
        Self::Invalid(error.to_string())
    }
}

type Result<T> = std::result::Result<T, GatewayError>;

/// A file of a release, and its bytes. Without any, the file is taken away.
type ReleaseFile = (ArtifactKey, Option<Bytes>);

/// The actor of what the gateway does to its records by itself.
const SELF: &str = "nav-gateway";

/// The last release in the store that this gateway's key signed.
struct StoredRelease {
    at_ms: UnixMillis,
    catalog: Catalog,
    revisions: Revisions,
}

/// The published stations: as in the last release, which the store holds
/// signed, and as the repository changed them after it. A repository that
/// started empty, came from a backup or belongs to another gateway says
/// nothing newer about a station, so it cannot take clients back.
///
/// Newer is decided per station, by its [`StationRevision`] and not by time: the
/// repository is ahead if the store is still at something that its own changes
/// followed. Once another gateway has changed the station, it is not.
#[derive(Default)]
struct ReleasedStations {
    /// When the release in the store was made. `None` when it has none of ours.
    stored_ms: Option<UnixMillis>,
    /// Whether the repository has a change that is not in that release.
    ahead: bool,
    /// By id, what the catalog says.
    entries: BTreeMap<String, CatalogStation>,
    /// Where each station is, with the changes of the repository.
    revisions: Revisions,
    /// The stations of which the last change is the repository's own, be it a
    /// publication or a withdrawal.
    on_record: BTreeSet<String>,
}

impl ReleasedStations {
    fn revision(&self, station_id: &str) -> Option<&str> {
        self.revisions.stations.get(station_id).map(String::as_str)
    }

    /// Puts a change of the repository on top. Without an entry the station is withdrawn.
    fn apply(&mut self, station_id: &str, entry: Option<CatalogStation>, revision: Option<&StationRevision>) {
        // Rows from before there were revisions have none.
        let id = revision.map(|revision| revision.id.clone()).or_else(|| entry.as_ref().map(CatalogStation::unrecorded_revision));
        self.revisions.stations.insert(station_id.to_owned(), id.unwrap_or_else(|| UNRECORDED_WITHDRAWAL.to_owned()));
        self.on_record.insert(station_id.to_owned());
        match entry {
            Some(entry) => drop(self.entries.insert(station_id.to_owned(), entry)),
            None => drop(self.entries.remove(station_id)),
        }
    }

    /// The station's entry, if its release left no record of the revision.
    fn unrecorded(&self, station_id: &str) -> Option<&CatalogStation> {
        self.entries.get(station_id).filter(|entry| self.revision(station_id) == Some(&*entry.unrecorded_revision()))
    }

    fn package_sha256(&self, station_id: &str) -> Option<&str> {
        self.entries.get(station_id).map(|entry| entry.package.sha256.as_str())
    }
}

/// The calibration released last for each package, by the store and the
/// repository together.
#[derive(Default)]
struct ReleasedCalibrations {
    /// `None` for a file in the store that no release accounts for.
    by_package: BTreeMap<String, Option<SavedCalibration>>,
    /// Packages whose record is damaged, with nothing to tell which seqs are
    /// spent. Their files are left as they are, and nothing is released for them.
    unreadable: BTreeSet<String>,
}

impl ReleasedCalibrations {
    /// When the package's last calibration was published or taken back. The
    /// next one comes after it, also if that was by a clock that is ahead.
    fn released_ms(&self, package_sha256: &str) -> Option<UnixMillis> {
        self.by_package.get(package_sha256)?.as_ref()?.released().map(|(_, at_ms)| at_ms)
    }

    fn check_readable(&self, package_sha256: &str) -> Result<()> {
        if self.unreadable.contains(package_sha256) {
            return Err(StoreError::Record(format!("of package {package_sha256}")).into());
        }
        Ok(())
    }
}

/// What clients should have of calibrations.
struct CalibrationPlan {
    /// The files in the store that are not as they should be.
    files: Vec<ReleaseFile>,
    /// Whether clients can name a car, by package, for live packages with a
    /// published calibration. `None` when the store has lost the package.
    car_advice: HashMap<String, Option<bool>>,
}

impl CalibrationPlan {
    fn car_advice(&self, package_sha256: &str) -> Option<bool> {
        self.car_advice.get(package_sha256).copied().unwrap_or(Some(false))
    }
}

/// Without it there are no ids, of overrides or of revisions.
fn no_randomness(error: getrandom::Error) -> GatewayError {
    RepoError::Backend(format!("no randomness for an id: {error}")).into()
}

/// The repository decides which calibration is the newest; the operator who lost hears so.
fn stale_calibration(error: RepoError) -> GatewayError {
    match error {
        RepoError::CalibrationNotNewest { calibration_seq, .. } => GatewayError::StaleCalibration(calibration_seq),
        error => error.into(),
    }
}

/// An override as an operator requests it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct NewOverride {
    #[serde(flatten)]
    pub kind: OverrideKind,
    pub reason: String,
    /// Defaults to [`PipelineConfig::default_override_ttl`].
    pub ttl_seconds: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AlignmentSummary {
    pub version: u32,
    pub rms_m: f64,
    pub max_residual_m: f64,
    pub control_points: usize,
    pub saved_at_ms: UnixMillis,
    pub saved_by: String,
}

/// One row of the rollout table.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StationRollout {
    pub station: Station,
    pub alignment: Option<AlignmentSummary>,
    pub publication: Option<Publication>,
    pub upstream: UpstreamHealth,
    /// Which provider the station ingests from (`v0200`); `None` when none is configured.
    pub upstream_provider: Option<&'static str>,
    /// When the last-known-good upstream snapshot was fetched.
    pub last_known_good_at_ms: Option<UnixMillis>,
    pub active_overrides: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StationDetail {
    #[serde(flatten)]
    pub rollout: StationRollout,
    pub levels: Vec<LevelInfo>,
    pub assets: Vec<AssetInfo>,
}

/// Whether the catalog on the CDN verifies against this gateway's key.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CatalogStatus {
    pub published: bool,
    pub signature_valid: bool,
    pub error: Option<String>,
    pub generated_at: Option<String>,
    pub station_count: usize,
    pub etag: Option<String>,
    pub key: PublicKeyInfo,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WithdrawReport {
    /// The publication that is no longer live.
    pub publication: Publication,
    pub catalog: CatalogStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PublishReport {
    pub publication: Publication,
    pub upstream: UpstreamHealth,
    pub catalog: CatalogStatus,
}

/// A calibration as its reviewer sees it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CalibrationReview {
    pub calibration: SavedCalibration,
    /// Checked again now, against the package it names.
    pub summary: CalibrationSummary,
    pub document: Value,
}

/// What publishing or withdrawing a calibration did.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CalibrationReport {
    pub calibration: SavedCalibration,
    /// What the world index says of the station now. False until the station is
    /// published with the calibration's package.
    pub car_advice: bool,
    pub catalog: CatalogStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AlignmentView {
    pub saved: Option<SavedAlignment>,
    /// The saved control points, solved again now.
    pub report: Option<AlignmentReport>,
    /// Placement audit of the last publish.
    pub snap_audit: Vec<crate::model::SnapAuditRow>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AuditPage {
    pub entries: Vec<AuditEntry>,
    /// False when the hash chain of the whole log has a broken link.
    pub chain_intact: bool,
    pub first_broken_seq: Option<u64>,
    pub total: usize,
}

pub struct Gateway {
    repo: Arc<dyn Repository>,
    store: Arc<dyn SnapshotStore>,
    signer: CatalogSigner,
    clock: Arc<dyn Clock>,
    config: PipelineConfig,
    upstreams: Mutex<HashMap<String, Arc<dyn UpstreamProvider>>>,
    default_upstream: Mutex<Option<Arc<dyn UpstreamProvider>>>,
    health: Mutex<HashMap<String, UpstreamHealth>>,
    /// Opened packages by archive SHA-256. A package is megabytes and fully
    /// verified on load; it is opened once.
    packages: Mutex<HashMap<String, Arc<StationPackage>>>,
    /// Serialises every write of station artifacts to the snapshot store, so two
    /// publishes can never interleave. A release also holds the store's
    /// [`lock_releases`](SnapshotStore::lock_releases), taken after this one,
    /// from before it reads what is on record until its last file is out: so no
    /// other gateway releases in between. Rail files have a lock of their own in
    /// [`TransitRunner`](crate::transit::TransitRunner): trains never hold up a lift outage.
    publish_lock: tokio::sync::Mutex<()>,
    /// Last `(generated_at, overlay_seq)` published per station. Seeded from
    /// the later of the repository's stamp and the stored `overlay.json`, so
    /// the order survives a restart even onto an empty snapshot store.
    overlay_stamps: Mutex<HashMap<String, OverlayStamp>>,
    /// The rail files that come from the feed enabled now. The store can hold
    /// others it was not possible to remove.
    rail_files: Mutex<HashSet<ArtifactKey>>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Millimetres, so audit details stay integer-only and hash canonically.
fn mm(metres: f64) -> i64 {
    (metres * 1_000.0).round() as i64
}

impl Gateway {
    pub fn new(repo: Arc<dyn Repository>, store: Arc<dyn SnapshotStore>, signer: CatalogSigner, clock: Arc<dyn Clock>, config: PipelineConfig) -> Self {
        Self {
            repo,
            store,
            signer,
            clock,
            config,
            upstreams: Mutex::default(),
            default_upstream: Mutex::default(),
            health: Mutex::default(),
            packages: Mutex::default(),
            publish_lock: tokio::sync::Mutex::new(()),
            overlay_stamps: Mutex::default(),
            rail_files: Mutex::default(),
        }
    }

    pub fn store(&self) -> &Arc<dyn SnapshotStore> {
        &self.store
    }

    /// What the public may read under `key`. Rail files are withheld until a
    /// [`TransitRunner`](crate::transit::TransitRunner) has vouched for them,
    /// and demo data always, except in a demo.
    pub async fn public_artifact(&self, key: &ArtifactKey) -> std::result::Result<Option<Artifact>, StoreError> {
        if !self.serves(key) {
            return Ok(None);
        }
        let artifact = self.store.get(key).await?;
        let is_calibration = matches!(key, ArtifactKey::TransitCalibration(_));
        Ok(artifact.filter(|artifact| !(is_calibration && calibration::is_withheld(&artifact.bytes, self.config.data_mode))))
    }

    fn serves(&self, key: &ArtifactKey) -> bool {
        match key {
            ArtifactKey::ReleaseRecord | ArtifactKey::CalibrationRecord(_) | ArtifactKey::TransitRecord(_) | ArtifactKey::TransitOwner => false,
            _ => !key.is_rail_feed() || lock(&self.rail_files).contains(key),
        }
    }

    pub(crate) fn serve_rail_files(&self, keys: HashSet<ArtifactKey>) {
        *lock(&self.rail_files) = keys;
    }

    pub(crate) fn repo(&self) -> &Arc<dyn Repository> {
        &self.repo
    }

    pub(crate) fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    pub(crate) fn signer(&self) -> &CatalogSigner {
        &self.signer
    }

    pub fn public_key(&self) -> PublicKeyInfo {
        self.signer.public_key()
    }

    /// Binds a station to its upstream. Providers are built from runtime
    /// configuration; nothing about them is persisted.
    pub fn set_upstream(&self, station_id: &str, provider: Arc<dyn UpstreamProvider>) {
        lock(&self.upstreams).insert(station_id.to_owned(), provider);
    }

    pub fn set_default_upstream(&self, provider: Arc<dyn UpstreamProvider>) {
        *lock(&self.default_upstream) = Some(provider);
    }

    fn provider(&self, station_id: &str) -> Option<Arc<dyn UpstreamProvider>> {
        lock(&self.upstreams).get(station_id).cloned().or_else(|| lock(&self.default_upstream).clone())
    }

    pub fn upstream_health(&self, station_id: &str) -> UpstreamHealth {
        lock(&self.health).get(station_id).cloned().unwrap_or_default()
    }

    /// `ok` unless some station's upstream is failing.
    pub fn overall_upstream_status(&self) -> HealthStatus {
        let health = lock(&self.health);
        if health.values().any(|h| h.status == HealthStatus::Degraded) {
            HealthStatus::Degraded
        } else if health.values().any(|h| h.status == HealthStatus::Ok) {
            HealthStatus::Ok
        } else {
            HealthStatus::Unknown
        }
    }

    fn record_health<T>(&self, station_id: &str, now_ms: UnixMillis, outcome: &std::result::Result<T, UpstreamError>) {
        let mut health = lock(&self.health);
        let entry = health.entry(station_id.to_owned()).or_default();
        let was = entry.status;
        entry.record(now_ms, outcome);
        match outcome {
            Err(error) => {
                tracing::warn!(station_id, error = error.code(), failures = entry.consecutive_failures, "upstream request failed; serving last-known-good data")
            }
            Ok(_) if was == HealthStatus::Degraded => tracing::info!(station_id, "upstream recovered"),
            Ok(_) => {}
        }
    }

    fn audit_entry(&self, actor: &str, action: &str, station_id: Option<&str>, detail: Value) -> NewAudit {
        NewAudit { at_ms: self.clock.now_ms(), actor: actor.to_owned(), action: action.to_owned(), station_id: station_id.map(str::to_owned), detail }
    }

    async fn audit(&self, actor: &str, action: &str, station_id: Option<&str>, detail: Value) -> Result<AuditEntry> {
        Ok(self.repo.append_audit(self.audit_entry(actor, action, station_id, detail)).await?)
    }

    async fn require_station(&self, station_id: &str) -> Result<Station> {
        self.repo.station(station_id).await?.ok_or_else(|| GatewayError::UnknownStation(station_id.to_owned()))
    }

    /// The station's package, opened and indexed.
    async fn package(&self, station: &Station) -> Result<Arc<StationPackage>> {
        let reference = station.package.as_ref().ok_or_else(|| GatewayError::NoPackage(station.id.clone()))?;
        self.open_package(&reference.sha256).await
    }

    async fn open_package(&self, sha256: &str) -> Result<Arc<StationPackage>> {
        let unknown = || GatewayError::UnknownPackage(sha256.to_owned());
        let key = ArtifactKey::package(sha256).ok_or_else(unknown)?;
        let cached = lock(&self.packages).get(sha256).cloned();
        if let Some(package) = cached {
            // Clients download the archive, so one that only this process still has is lost.
            return if self.store.exists(&key).await? { Ok(package) } else { Err(unknown()) };
        }
        let bytes = self.stored_archive(sha256).await?;
        let package = Arc::new(StationPackage::load(Arc::from(bytes.as_ref())).map_err(|e| GatewayError::Package(e.to_string()))?);
        lock(&self.packages).insert(sha256.to_owned(), package.clone());
        Ok(package)
    }

    /// The archive as clients would download it, whatever this process has of it.
    async fn stored_archive(&self, sha256: &str) -> Result<Bytes> {
        let unknown = || GatewayError::UnknownPackage(sha256.to_owned());
        let archive = self.store.get(&ArtifactKey::package(sha256).ok_or_else(unknown)?).await?.ok_or_else(unknown)?;
        if sha256_hex(&archive.bytes) != sha256 {
            return Err(GatewayError::Package(format!("the archive in the store is not package {sha256}")));
        }
        Ok(archive.bytes)
    }

    // ------------------------------------------------------------ stations

    /// Verifies a `.knznav` archive, stores it under its content address and
    /// makes it the station's package. Creates the station on first ingest.
    pub async fn ingest_package(&self, station_id: &str, name: Option<L10n>, bytes: Bytes, actor: &str) -> Result<Station> {
        if !is_valid_station_id(station_id) {
            return Err(GatewayError::Invalid(format!("`{station_id}` is not a station id (lowercase letters, digits and hyphens)")));
        }
        let package = StationPackage::load(Arc::from(bytes.as_ref())).map_err(|e| GatewayError::Package(e.to_string()))?;
        // Clients reject an overlay whose station differs from the package's.
        if package.station_id() != station_id {
            return Err(GatewayError::Package(format!("the package is for station `{}`, not `{station_id}`", package.station_id())));
        }
        let now_ms = self.clock.now_ms();
        let existing = self.repo.station(station_id).await?;
        let mut station = existing.clone().unwrap_or_else(|| Station {
            id: station_id.to_owned(),
            name: package.name(),
            floor_map: Default::default(),
            fare_zone_map: Default::default(),
            package: None,
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
        });
        if let Some(name) = name {
            station.name = name;
        }
        let replaces = self.released_stations().await?.revision(station_id).map(str::to_owned);
        station.package = Some(PackageRef { replaces, ..package.package_ref(now_ms) });
        station.updated_at_ms = now_ms;

        let _guard = self.publish_lock.lock().await;
        let key = ArtifactKey::Package(package.sha256.clone());
        if matches!(self.stored_archive(&package.sha256).await, Err(GatewayError::Package(_))) {
            // Damaged. The store would keep it: to it, the same name means the same bytes.
            self.store.remove(&key).await?;
        }
        self.store.put(&key, bytes).await?;
        self.repo.upsert_station(&station).await?;
        let sha256 = package.sha256.clone();
        lock(&self.packages).insert(sha256.clone(), Arc::new(package));
        let detail = json!({ "sha256": sha256, "size_bytes": station.package.as_ref().map(|p| p.size_bytes), "replaces": existing.and_then(|s| s.package).map(|p| p.sha256) });
        self.audit(actor, "package.ingested", Some(station_id), detail).await?;
        Ok(station)
    }

    /// Replaces the station's floor-code and fare-zone maps.
    pub async fn set_station_maps(
        &self,
        station_id: &str,
        floor_map: Option<std::collections::BTreeMap<String, String>>,
        fare_zone_map: Option<std::collections::BTreeMap<String, String>>,
        actor: &str,
    ) -> Result<Station> {
        let mut station = self.require_station(station_id).await?;
        let package = self.package(&station).await?;
        if let Some(map) = floor_map {
            if let Some((code, level_id)) = map.iter().find(|(_, level_id)| package.pkg.levels().index_of(level_id).is_none()) {
                return Err(GatewayError::Invalid(format!("floor code `{code}` maps to `{level_id}`, which is not a level of the package")));
            }
            station.floor_map = map;
        }
        if let Some(map) = fare_zone_map {
            if let Some((flag, zone)) = map.iter().find(|(_, zone)| package.pkg.graph().zone_index(zone).is_none()) {
                return Err(GatewayError::Invalid(format!("fare flag `{flag}` maps to `{zone}`, which is not a fare zone of the package")));
            }
            station.fare_zone_map = map;
        }
        station.updated_at_ms = self.clock.now_ms();
        self.repo.upsert_station(&station).await?;
        self.audit(
            actor,
            "station.maps_updated",
            Some(station_id),
            json!({ "floor_codes": station.floor_map.len(), "fare_zones": station.fare_zone_map.len() }),
        )
        .await?;
        Ok(station)
    }

    async fn rollout(&self, station: Station) -> Result<StationRollout> {
        let now_ms = self.clock.now_ms();
        let alignment = self.repo.alignment(&station.id).await?.map(|a| AlignmentSummary {
            version: a.version,
            rms_m: a.rms_m,
            max_residual_m: a.max_residual_m,
            control_points: a.control_points.iter().filter(|p| p.enabled).count(),
            saved_at_ms: a.saved_at_ms,
            saved_by: a.saved_by,
        });
        Ok(StationRollout {
            alignment,
            publication: self.repo.publication(&station.id).await?,
            upstream: self.upstream_health(&station.id),
            upstream_provider: self.provider(&station.id).map(|provider| provider.kind()),
            last_known_good_at_ms: self.repo.upstream_snapshot(&station.id).await?.map(|s| s.fetched_at_ms),
            active_overrides: self.repo.overrides(&station.id).await?.iter().filter(|o| o.is_active(now_ms)).count(),
            station,
        })
    }

    pub async fn rollouts(&self) -> Result<Vec<StationRollout>> {
        let mut rollouts = Vec::new();
        for station in self.repo.stations().await? {
            rollouts.push(self.rollout(station).await?);
        }
        Ok(rollouts)
    }

    pub async fn station_detail(&self, station_id: &str) -> Result<StationDetail> {
        let station = self.require_station(station_id).await?;
        let (levels, assets) = match self.package(&station).await {
            Ok(package) => (package.levels(), package.assets()),
            Err(GatewayError::NoPackage(_) | GatewayError::UnknownPackage(_)) => (Vec::new(), Vec::new()),
            Err(error) => return Err(error),
        };
        Ok(StationDetail { rollout: self.rollout(station).await?, levels, assets })
    }

    // ----------------------------------------------------------- alignment

    /// Solves `control_points` for the station without saving anything.
    pub async fn test_alignment(&self, station_id: &str, control_points: &[ControlPoint]) -> Result<AlignmentReport> {
        let station = self.require_station(station_id).await?;
        Ok(alignment::evaluate(&self.package(&station).await?.frame, control_points)?)
    }

    /// Saves `control_points` as the station's alignment — if, and only if,
    /// the solve passes the RMS gate. A refusal is itself audited.
    pub async fn save_alignment(&self, station_id: &str, control_points: Vec<ControlPoint>, actor: &str) -> Result<(SavedAlignment, AlignmentReport)> {
        let report = self.test_alignment(station_id, &control_points).await?;
        if !report.passes_gate {
            self.audit(
                actor,
                "alignment.rejected",
                Some(station_id),
                json!({ "rms_mm": mm(report.rms_m), "gate_mm": mm(report.gate_m), "points": report.used_points }),
            )
            .await?;
            return Err(GatewayError::AlignmentGate(Box::new(report)));
        }
        let saved = self
            .repo
            .save_alignment(NewAlignment {
                station_id: station_id.to_owned(),
                control_points,
                params: report.params,
                rms_m: report.rms_m,
                max_residual_m: report.max_residual_m,
                saved_at_ms: self.clock.now_ms(),
                saved_by: actor.to_owned(),
            })
            .await?;
        let detail = json!({ "version": saved.version, "rms_mm": mm(saved.rms_m), "max_residual_mm": mm(saved.max_residual_m), "points": report.used_points });
        self.audit(actor, "alignment.saved", Some(station_id), detail).await?;
        Ok((saved, report))
    }

    pub async fn alignment_view(&self, station_id: &str) -> Result<AlignmentView> {
        let station = self.require_station(station_id).await?;
        let saved = self.repo.alignment(station_id).await?;
        let report = match &saved {
            Some(saved) => Some(alignment::evaluate(&self.package(&station).await?.frame, &saved.control_points)?),
            None => None,
        };
        let snap_audit = self.repo.publication(station_id).await?.map(|p| p.snap_audit).unwrap_or_default();
        Ok(AlignmentView { saved, report, snap_audit })
    }

    // ----------------------------------------------------------- overrides

    /// Records an emergency override and republishes the station's overlay
    /// at once. Needs nothing from the upstream.
    pub async fn create_override(&self, station_id: &str, request: NewOverride, actor: &str) -> Result<EmergencyOverride> {
        let station = self.require_station(station_id).await?;
        let package = self.package(&station).await?;
        let graph = package.pkg.graph();
        let reason = request.reason.trim();
        if reason.is_empty() || reason.chars().count() > MAX_REASON_CHARS {
            return Err(GatewayError::Invalid(format!("a reason of 1 to {MAX_REASON_CHARS} characters is required")));
        }
        let ttl_ms =
            request.ttl_seconds.map_or(self.config.default_override_ttl.as_millis() as i64, |s| i64::try_from(s.saturating_mul(1_000)).unwrap_or(i64::MAX));
        if !(MIN_OVERRIDE_TTL_MS..=self.config.max_override_ttl.as_millis() as i64).contains(&ttl_ms) {
            return Err(GatewayError::Invalid(format!("ttl_seconds must be between 60 and {}", self.config.max_override_ttl.as_secs())));
        }

        // An override that names nothing in the package would publish and
        // silently do nothing. Refuse it, and store the asset's canonical id.
        let canonical_asset = |asset_id: &str| {
            graph
                .resolve_asset(asset_id)
                .map(|asset| (asset, graph.asset(asset).key.to_string()))
                .ok_or_else(|| GatewayError::Invalid(format!("`{asset_id}` is not an asset of this station's package")))
        };
        let kind = match request.kind {
            OverrideKind::Outage { asset_id, status } => OverrideKind::Outage { asset_id: canonical_asset(&asset_id)?.1, status },
            OverrideKind::Direction { asset_id, direction } => {
                let (asset, key) = canonical_asset(&asset_id)?;
                if !graph.asset_edges(asset).iter().any(|&e| graph.edge(e).reversible) {
                    return Err(GatewayError::Invalid(format!("`{key}` is not reversible")));
                }
                OverrideKind::Direction { asset_id: key, direction }
            }
            OverrideKind::Congestion { level_id, multiplier } => {
                if package.pkg.levels().index_of(&level_id).is_none() {
                    return Err(GatewayError::Invalid(format!("`{level_id}` is not a level of this station's package")));
                }
                if !(MULTIPLIER_RANGE.0..=MULTIPLIER_RANGE.1).contains(&multiplier) {
                    return Err(GatewayError::Invalid(format!("multiplier must be between {} and {}", MULTIPLIER_RANGE.0, MULTIPLIER_RANGE.1)));
                }
                OverrideKind::Congestion { level_id, multiplier }
            }
        };

        let mut id_bytes = [0u8; 6];
        getrandom::fill(&mut id_bytes).map_err(no_randomness)?;
        let now_ms = self.clock.now_ms();
        let ovr = EmergencyOverride {
            id: format!("ovr-{}", crate::hex(&id_bytes)),
            station_id: station_id.to_owned(),
            kind,
            reason: reason.to_owned(),
            actor: actor.to_owned(),
            created_at_ms: now_ms,
            expires_at_ms: now_ms + ttl_ms,
            cleared_at_ms: None,
            cleared_by: None,
        };
        self.repo.insert_override(&ovr).await?;
        let mut detail = serde_json::to_value(&ovr.kind).unwrap_or(Value::Null);
        if let Some(map) = detail.as_object_mut() {
            // Kept out of the hashed detail as a float; see `mm`.
            if let Some(multiplier) = map.remove("multiplier").and_then(|m| m.as_f64()) {
                map.insert("multiplier_pct".to_owned(), json!((multiplier * 100.0).round() as i64));
            }
            map.insert("override_id".to_owned(), json!(ovr.id));
            map.insert("reason".to_owned(), json!(ovr.reason));
            map.insert("ttl_seconds".to_owned(), json!(ttl_ms / 1_000));
        }
        self.audit(actor, "override.created", Some(station_id), detail).await?;
        self.republish_overlay(station_id).await?;
        Ok(ovr)
    }

    pub async fn clear_override(&self, station_id: &str, override_id: &str, actor: &str) -> Result<EmergencyOverride> {
        self.require_station(station_id).await?;
        let cleared = self
            .repo
            .clear_override(station_id, override_id, self.clock.now_ms(), actor)
            .await?
            .ok_or_else(|| GatewayError::UnknownOverride(override_id.to_owned()))?;
        self.audit(
            actor,
            "override.cleared",
            Some(station_id),
            json!({ "override_id": cleared.id, "target": cleared.kind.target(), "created_by": cleared.actor }),
        )
        .await?;
        self.republish_overlay(station_id).await?;
        Ok(cleared)
    }

    pub async fn overrides(&self, station_id: &str) -> Result<Vec<EmergencyOverride>> {
        self.require_station(station_id).await?;
        Ok(self.repo.overrides(station_id).await?)
    }

    // ------------------------------------------------------------- overlay

    /// The last overlay stamp for `station_id`: from memory, else the later
    /// of the repository's record and the `overlay.json` already in the store.
    async fn last_overlay_stamp(&self, station_id: &str, key: &ArtifactKey) -> Result<Option<OverlayStamp>> {
        if let Some(stamp) = lock(&self.overlay_stamps).get(station_id) {
            return Ok(Some(*stamp));
        }
        let recorded = self.repo.overlay_stamp(station_id).await?;
        let stored = match self.store.get(key).await? {
            Some(stored) => serde_json::from_slice::<Value>(&stored.bytes).ok().and_then(|doc| {
                let generated_at_ms = doc["generated_at"].as_str().and_then(knz_core::time::parse_rfc3339)?;
                Some(OverlayStamp { generated_at_ms, seq: doc["overlay_seq"].as_u64().unwrap_or(0) })
            }),
            None => None,
        };
        Ok(OverlayStamp::latest(recorded, stored))
    }

    /// Callers hold `publish_lock`: stamps are read and advanced in one step.
    async fn write_overlay(&self, station_id: &str, now_ms: UnixMillis) -> Result<overlay::OverlayDoc> {
        let key = ArtifactKey::overlay(station_id).ok_or_else(|| GatewayError::UnknownStation(station_id.to_owned()))?;
        let stamp = OverlayStamp::next(self.last_overlay_stamp(station_id, &key).await?, now_ms);
        let overrides = self.repo.overrides(station_id).await?;
        let snapshot = self.repo.upstream_snapshot(station_id).await?;
        let stale = self.upstream_health(station_id).status == HealthStatus::Degraded;
        let banners = snapshot.as_ref().map(|s| Banners { operations: &s.data.operations, as_of_ms: s.operations_at_ms, stale });
        let doc = overlay::build(station_id, now_ms, stamp, self.config.overlay_ttl.as_millis() as i64, &overrides, banners);
        // The stamp is recorded before the bytes go out: a failed store write
        // then only skips a number, while the reverse order could reissue one.
        self.repo.put_overlay_stamp(station_id, stamp).await?;
        self.store.put(&key, serde_json::to_vec(&doc).expect("overlay serialises").into()).await?;
        lock(&self.overlay_stamps).insert(station_id.to_owned(), stamp);
        Ok(doc)
    }

    /// Rebuilds and publishes `overlay.json` from the overrides in force now.
    pub async fn republish_overlay(&self, station_id: &str) -> Result<overlay::OverlayDoc> {
        let _guard = self.publish_lock.lock().await;
        self.write_overlay(station_id, self.clock.now_ms()).await
    }

    /// The periodic tick: polls line status, then republishes the overlay so
    /// its `generated_at` stays fresh and lapsed overrides drop out. A failed
    /// poll degrades the upstream and changes nothing else.
    pub async fn refresh(&self, station_id: &str) -> Result<()> {
        self.require_station(station_id).await?;
        if let Some(provider) = self.provider(station_id) {
            let outcome = provider.fetch_operations().await;
            let now_ms = self.clock.now_ms();
            self.record_health(station_id, now_ms, &outcome);
            if let (Ok(operations), Some(mut snapshot)) = (outcome, self.repo.upstream_snapshot(station_id).await?) {
                snapshot.data.operations = operations;
                snapshot.operations_at_ms = now_ms;
                self.repo.put_upstream_snapshot(station_id, &snapshot).await?;
            }
        }
        self.republish_overlay(station_id).await?;
        Ok(())
    }

    /// [`refresh`](Self::refresh) for every station. One station's failure
    /// is logged and does not stop the others.
    pub async fn refresh_all(&self) {
        let stations = match self.repo.stations().await {
            Ok(stations) => stations,
            Err(error) => return tracing::error!(%error, "refresh could not list stations"),
        };
        for station in stations.iter().filter(|s| s.package.is_some()) {
            if let Err(error) = self.refresh(&station.id).await {
                tracing::error!(station_id = %station.id, code = error.code(), "overlay refresh failed");
            }
        }
        self.finish_release().await;
    }

    // -------------------------------------------------------- calibrations

    /// The package a calibration names, whichever one the station has now.
    async fn check_again(&self, saved: &SavedCalibration) -> Result<CheckedCalibration> {
        let doc = calibration::admit(calibration::parse(saved.document.as_bytes())?, self.config.data_mode)?;
        Ok(calibration::check(doc, &*self.open_package(&saved.id.package_sha256).await?, self.config.data_mode)?)
    }

    /// The calibration released last for a package, as far as the store shows:
    /// its private record, or else the signed public file. The latter also
    /// counts when it has a later seq than the record, or another document under
    /// the same one: clients have that already. The record is then written again,
    /// as a publication of its own, which comes after `known_ms` and everything
    /// in the store. Nobody can take it for the earlier one that a repository
    /// has withdrawn. Fails when the record is damaged and there is no such file.
    async fn stored_calibration(&self, package_sha256: &str, known_ms: Option<UnixMillis>) -> Result<Option<SavedCalibration>> {
        let (Some(record_key), Some(key)) = (ArtifactKey::calibration_record(package_sha256), ArtifactKey::transit_calibration(package_sha256)) else {
            return Ok(None);
        };
        let trusted = self.signer.trusted_keys();
        let recorded = match self.store.get(&record_key).await? {
            Some(stored) => match CalibrationRecord::read(&stored.bytes, package_sha256, &trusted) {
                // Written under another key, so it says nothing about this gateway's files.
                Err(VerifyError::UnknownKey) => Ok(None),
                recorded => recorded.map(Some),
            },
            None => Ok(None),
        };
        let public = self.store.get(&key).await?.and_then(|stored| verify_in(SigningDomain::Transit, &stored.bytes, &trusted).ok());
        let document = public.and_then(|document| String::from_utf8(canonical_json(&document).ok()?).ok());
        let signed = document.and_then(|document| Some((calibration::parse(document.as_bytes()).ok()?, document)));
        let Some((doc, document)) = signed.filter(|(doc, _)| doc.package_sha256.as_str() == package_sha256) else {
            return recorded.map_err(|_| StoreError::Record(record_key.path()).into());
        };
        let is_newest = |recorded: &SavedCalibration| match recorded.id.calibration_seq.cmp(&doc.calibration_seq) {
            Ordering::Equal => recorded.document == document,
            order => order.is_gt(),
        };
        if let Some(recorded) = recorded.ok().flatten().filter(is_newest) {
            return Ok(Some(recorded));
        }
        let public = SavedCalibration {
            id: CalibrationId { station_id: doc.station_id, package_sha256: package_sha256.to_owned(), calibration_seq: doc.calibration_seq },
            status: CalibrationStatus::Staged,
            document,
            uploaded_at_ms: self.clock.now_ms(),
            uploaded_by: SELF.to_owned(),
            published_at_ms: None,
            published_by: None,
            withdrawn_at_ms: None,
            withdrawn_by: None,
        };
        // The file does not say when it went out, nor by whom.
        let public = public.published(self.release_time(known_ms).await?, SELF);
        tracing::warn!(station_id = %public.id.station_id, calibration_seq = public.id.calibration_seq, "the record of a calibration is taken from its public file");
        self.store.put(&record_key, self.calibration_record(&public)?).await?;
        Ok(Some(public))
    }

    fn calibration_record(&self, calibration: &SavedCalibration) -> Result<Bytes> {
        CalibrationRecord::write(calibration, &self.signer).map(Bytes::from).map_err(|e| GatewayError::Invalid(e.to_string()))
    }

    /// The later of `known`, which the repository has of a package, and what the
    /// store shows. The repository lacks that when it started empty, came from a
    /// backup, or another gateway has one of its own. It is put on record, unless
    /// the repository does not have the station. Callers hold both release locks.
    async fn catch_up(&self, package_sha256: &str, known: Option<SavedCalibration>) -> Result<Option<SavedCalibration>> {
        let known_ms = known.as_ref().and_then(SavedCalibration::released).map(|(_, at_ms)| at_ms);
        let Some(stored) = self.stored_calibration(package_sha256, known_ms).await? else { return Ok(known) };
        if known.as_ref().is_some_and(|known| !known.is_behind(&stored)) {
            return Ok(known);
        }
        let station_id = &stored.id.station_id;
        if self.repo.station(station_id).await?.is_some() {
            tracing::warn!(station_id, calibration_seq = stored.id.calibration_seq, "a released calibration was missing from the repository");
            let detail = json!({ "package_sha256": package_sha256, "calibration_seq": stored.id.calibration_seq, "status": stored.status });
            self.repo.restore_calibration(&stored, self.audit_entry(SELF, "calibration.restored", Some(station_id), detail)).await?;
        }
        Ok(Some(stored))
    }

    /// Makes sure that the store has on record what the repository has of a
    /// package, before the repository gets ahead of it by another change. See
    /// [`SavedCalibration::is_behind`].
    async fn settle_calibration(&self, known: &ReleasedCalibrations, package_sha256: &str) -> Result<()> {
        known.check_readable(package_sha256)?;
        let (Some(key), Some(Some(saved))) = (ArtifactKey::calibration_record(package_sha256), known.by_package.get(package_sha256)) else { return Ok(()) };
        let record = self.calibration_record(saved)?;
        if self.store.get(&key).await?.is_none_or(|stored| stored.bytes != record) {
            self.store.put(&key, record).await?;
        }
        Ok(())
    }

    /// [`catch_up`](Self::catch_up) for every package that the repository or
    /// the store has a calibration of.
    async fn released_calibrations(&self) -> Result<ReleasedCalibrations> {
        let mut recorded: BTreeMap<String, SavedCalibration> =
            self.repo.released_calibrations().await?.into_iter().map(|saved| (saved.id.package_sha256.clone(), saved)).collect();
        let mut packages = self.store.calibrated_packages().await?;
        packages.extend(recorded.keys().cloned());
        let mut known = ReleasedCalibrations::default();
        for package_sha256 in packages {
            match self.catch_up(&package_sha256, recorded.remove(&package_sha256)).await {
                Ok(saved) => drop(known.by_package.insert(package_sha256, saved)),
                // No reason to hold up other stations.
                Err(GatewayError::Store(error @ StoreError::Record(_))) => {
                    tracing::error!(%error, "left alone: there is no telling which calibration was released last");
                    known.unreadable.insert(package_sha256);
                }
                Err(error) => return Err(error),
            }
        }
        Ok(known)
    }

    /// Compares the store with what is on record. A published calibration is
    /// signed again when its file is missing or another, and its file goes when
    /// it is not fit to be served, as one from a demo is not in production.
    async fn plan_calibrations(&self, known: &ReleasedCalibrations, stations: &ReleasedStations) -> Result<CalibrationPlan> {
        let mut plan = CalibrationPlan { files: Vec::new(), car_advice: HashMap::new() };
        for (sha256, saved) in &known.by_package {
            let (Some(record_key), Some(key)) = (ArtifactKey::calibration_record(sha256), ArtifactKey::transit_calibration(sha256)) else { continue };
            let Some(saved) = saved else {
                // Somebody else's, or not a calibration. It may stay, if it may be seen.
                if self.store.get(&key).await?.is_some_and(|stored| calibration::is_withheld(&stored.bytes, self.config.data_mode)) {
                    plan.files.push((key, None));
                }
                continue;
            };
            // First of all, so that whatever was public once is remembered.
            let record = self.calibration_record(saved)?;
            if self.store.get(&record_key).await?.is_none_or(|stored| stored.bytes != record) {
                plan.files.push((record_key, Some(record)));
            }
            let stored = self.store.get(&key).await?;
            let document = serde_json::from_str(&saved.document).unwrap_or(Value::Null);
            let is_current =
                stored.as_ref().is_some_and(|stored| verify_in(SigningDomain::Transit, &stored.bytes, &self.signer.trusted_keys()).as_ref() == Ok(&document));
            let mut wanted = None;
            if saved.status == CalibrationStatus::Published {
                let is_live = stations.package_sha256(&saved.id.station_id) == Some(sha256.as_str());
                let checked = if is_current && !is_live {
                    // Nobody asks for car advice, so its package need not be opened.
                    let doc = calibration::parse(saved.document.as_bytes()).and_then(|doc| calibration::admit(doc, self.config.data_mode));
                    doc.map(|_| false).map_err(GatewayError::from)
                } else {
                    self.check_again(saved).await.map(|checked| checked.summary.car_advice)
                };
                match checked {
                    Ok(car_advice) => {
                        plan.car_advice.insert(sha256.clone(), Some(car_advice));
                        if is_current {
                            continue;
                        }
                        wanted = Some(self.signer.sign_in(SigningDomain::Transit, &document).map_err(|e| GatewayError::Invalid(e.to_string()))?.into());
                    }
                    Err(error @ GatewayError::Store(_)) => return Err(error),
                    Err(GatewayError::UnknownPackage(_) | GatewayError::Package(_)) => {
                        plan.car_advice.insert(sha256.clone(), None);
                        // Good for clients that have the package already.
                        if is_current {
                            continue;
                        }
                    }
                    Err(error) if stored.is_some() => {
                        tracing::error!(station_id = %saved.id.station_id, %error, "a published calibration is no longer served");
                    }
                    Err(_) => {}
                }
            }
            if wanted.is_some() || stored.is_some() {
                plan.files.push((key, wanted));
            }
        }
        Ok(plan)
    }

    /// Audits a refusal that says something about the calibration, and not
    /// about the gateway or a mistyped path.
    async fn audit_refused_calibration<T>(&self, outcome: Result<T>, operation: &str, station_id: &str, actor: &str) -> Result<T> {
        if let Err(error) = &outcome {
            if !matches!(error, GatewayError::UnknownStation(_) | GatewayError::UnknownCalibration | GatewayError::Repo(_) | GatewayError::Store(_)) {
                self.audit(actor, "calibration.refused", Some(station_id), json!({ "operation": operation, "code": error.code() })).await?;
            }
        }
        outcome
    }

    /// Checks a `transit-calibration.v1` against the package it names and keeps
    /// it for review. Clients see nothing of it until it is published.
    pub async fn upload_calibration(&self, station_id: &str, bytes: &[u8], actor: &str) -> Result<CalibrationReview> {
        let outcome = self.stage_calibration(station_id, bytes, actor).await;
        self.audit_refused_calibration(outcome, "upload", station_id, actor).await
    }

    async fn stage_calibration(&self, station_id: &str, bytes: &[u8], actor: &str) -> Result<CalibrationReview> {
        self.require_station(station_id).await?;
        let doc = calibration::parse(bytes)?;
        if doc.station_id != station_id {
            return Err(CalibrationRefusal::WrongStation.into());
        }
        let id =
            CalibrationId { station_id: station_id.to_owned(), package_sha256: doc.package_sha256.as_str().to_owned(), calibration_seq: doc.calibration_seq };
        let CheckedCalibration { document, summary } = calibration::check(doc, &*self.open_package(&id.package_sha256).await?, self.config.data_mode)?;
        let _guard = self.publish_lock.lock().await;
        let _releases = self.store.lock_releases().await?;
        // The repository then refuses a seq that is not above every one released.
        let released = self.repo.released_calibrations().await?.into_iter().find(|released| released.id.same_package(&id));
        self.catch_up(&id.package_sha256, released).await?;
        let calibration = SavedCalibration {
            id,
            status: CalibrationStatus::Staged,
            document,
            uploaded_at_ms: self.clock.now_ms(),
            uploaded_by: actor.to_owned(),
            published_at_ms: None,
            published_by: None,
            withdrawn_at_ms: None,
            withdrawn_by: None,
        };
        let detail = json!({
            "package_sha256": calibration.id.package_sha256,
            "calibration_seq": calibration.id.calibration_seq,
            "document_sha256": sha256_hex(calibration.document.as_bytes()),
            "tier": summary.tier,
            "faces": summary.faces.len(),
        });
        self.repo
            .insert_calibration(&calibration, self.audit_entry(actor, "calibration.uploaded", Some(station_id), detail))
            .await
            .map_err(stale_calibration)?;
        Ok(Self::review(calibration, summary))
    }

    fn review(calibration: SavedCalibration, summary: CalibrationSummary) -> CalibrationReview {
        let document = serde_json::from_str(&calibration.document).expect("a checked document is JSON");
        CalibrationReview { calibration, summary, document }
    }

    pub async fn calibrations(&self, station_id: &str) -> Result<Vec<SavedCalibration>> {
        self.require_station(station_id).await?;
        Ok(self.repo.calibrations(station_id).await?)
    }

    async fn require_calibration(&self, id: &CalibrationId) -> Result<SavedCalibration> {
        self.require_station(&id.station_id).await?;
        self.repo.calibration(id).await?.ok_or(GatewayError::UnknownCalibration)
    }

    pub async fn calibration_review(&self, id: &CalibrationId) -> Result<CalibrationReview> {
        let calibration = self.require_calibration(id).await?;
        let summary = self.check_again(&calibration).await?.summary;
        Ok(Self::review(calibration, summary))
    }

    /// Signs a reviewed calibration, puts it where clients of its package look
    /// for it, and releases a world index that promises car advice if the
    /// station is published with that package.
    pub async fn publish_calibration(&self, id: &CalibrationId, actor: &str) -> Result<CalibrationReport> {
        let outcome = {
            let _guard = self.publish_lock.lock().await;
            self.publish_calibration_locked(id, actor).await
        };
        let (calibration, car_advice) = self.audit_refused_calibration(outcome, "publish", &id.station_id, actor).await?;
        tracing::info!(station_id = %id.station_id, calibration_seq = id.calibration_seq, car_advice, "calibration published");
        Ok(CalibrationReport { calibration, car_advice, catalog: self.catalog_status().await? })
    }

    async fn publish_calibration_locked(&self, id: &CalibrationId, actor: &str) -> Result<(SavedCalibration, bool)> {
        self.require_station(&id.station_id).await?;
        let _releases = self.store.lock_releases().await?;
        let reviewed = self.repo.calibration(id).await?;
        let known = self.released_calibrations().await?;
        self.settle_calibration(&known, &id.package_sha256).await?;
        let stale = || GatewayError::StaleCalibration(id.calibration_seq);
        let Some(staged) = self.repo.calibration(id).await? else {
            let last = known.by_package.get(&id.package_sha256).cloned().flatten();
            let passed = last.is_some_and(|last| last.id.same_package(id) && last.id.calibration_seq > id.calibration_seq);
            return Err(if passed { stale() } else { GatewayError::UnknownCalibration });
        };
        // Another gateway may have released another document under this seq.
        if staged.status == CalibrationStatus::Superseded || reviewed.is_some_and(|reviewed| reviewed.document != staged.document) {
            return Err(stale());
        }
        // Checked again rather than trusting the row, like an alignment.
        let tier = self.check_again(&staged).await?.summary.tier;
        let at_ms = self.release_time(known.released_ms(&id.package_sha256)).await?;
        let (files, car_advice) = self.calibration_release(at_ms, known, staged.published(at_ms, actor)).await?;
        let detail = json!({ "package_sha256": id.package_sha256, "calibration_seq": id.calibration_seq, "tier": tier, "car_advice": car_advice });
        let entry = self.audit_entry(actor, "calibration.published", Some(&id.station_id), detail);
        let record = async { self.repo.publish_calibration(id, at_ms, actor, entry).await.map_err(stale_calibration)?.ok_or(GatewayError::UnknownCalibration) };
        Ok((self.commit(files, record).await?, car_advice))
    }

    /// Takes a published calibration away from clients. Its package stays as
    /// it is, without car advice.
    pub async fn withdraw_calibration(&self, id: &CalibrationId, actor: &str) -> Result<CalibrationReport> {
        let (calibration, car_advice) = {
            let _guard = self.publish_lock.lock().await;
            self.require_station(&id.station_id).await?;
            let _releases = self.store.lock_releases().await?;
            let known = self.released_calibrations().await?;
            self.settle_calibration(&known, &id.package_sha256).await?;
            let live = self.require_calibration(id).await?;
            if live.status != CalibrationStatus::Published {
                return Err(GatewayError::CalibrationNotPublished);
            }
            let at_ms = self.release_time(known.released_ms(&id.package_sha256)).await?;
            let (files, car_advice) = self.calibration_release(at_ms, known, live.withdrawn(at_ms, actor)).await?;
            let detail = json!({ "package_sha256": id.package_sha256, "calibration_seq": id.calibration_seq });
            let entry = self.audit_entry(actor, "calibration.withdrawn", Some(&id.station_id), detail);
            let record = async { self.repo.withdraw_calibration(id, at_ms, actor, entry).await?.ok_or(GatewayError::CalibrationNotPublished) };
            (self.commit(files, record).await?, car_advice)
        };
        tracing::info!(station_id = %id.station_id, calibration_seq = id.calibration_seq, "calibration withdrawn");
        Ok(CalibrationReport { calibration, car_advice, catalog: self.catalog_status().await? })
    }

    /// The files of the release in which `changed` takes its package's place on
    /// record, and whether its station then has car advice.
    async fn calibration_release(&self, at_ms: UnixMillis, mut known: ReleasedCalibrations, changed: SavedCalibration) -> Result<(Vec<ReleaseFile>, bool)> {
        let (station_id, publishing) = (changed.id.station_id.clone(), changed.status == CalibrationStatus::Published);
        known.by_package.insert(changed.id.package_sha256.clone(), Some(changed));
        let stations = self.released_stations().await?;
        let plan = self.plan_calibrations(&known, &stations).await?;
        let car_advice = stations.package_sha256(&station_id).and_then(|sha256| plan.car_advice(sha256)).unwrap_or(false);
        if let Some(entry) = stations.entries.get(&station_id).filter(|_| publishing) {
            // The release leaves out a station whose entry does not fit. Advice
            // is not worth that; taking it back is.
            match self.open_package(&entry.package.sha256).await {
                Ok(package) => drop(world_index::indoor_station(&station_id, &entry.name, &package, car_advice, &self.config.world)?),
                Err(error @ GatewayError::Store(_)) => return Err(error),
                // The release leaves this station out too, and reports it.
                Err(_) => {}
            }
        }
        let mut files = self.missing_directories(&stations).await?;
        files.extend(self.build_release(at_ms, stations, plan).await?);
        Ok((files, car_advice))
    }

    // ------------------------------------------------------------- publish

    /// Fetches the station's upstream data, falling back to the
    /// last-known-good snapshot. The flag is true when the fallback was used.
    async fn ingest(&self, station_id: &str, now_ms: UnixMillis) -> Result<(UpstreamSnapshot, bool)> {
        let provider = self.provider(station_id);
        let outcome = match &provider {
            Some(provider) => provider.fetch().await,
            None => Err(UpstreamError::NotConfigured),
        };
        self.record_health(station_id, now_ms, &outcome);
        match (outcome, provider) {
            (Ok(data), Some(provider)) => {
                let snapshot = UpstreamSnapshot { provider: provider.kind().to_owned(), fetched_at_ms: now_ms, operations_at_ms: now_ms, data };
                self.repo.put_upstream_snapshot(station_id, &snapshot).await?;
                Ok((snapshot, false))
            }
            (Err(error), _) => match self.repo.upstream_snapshot(station_id).await? {
                Some(snapshot) => Ok((snapshot, true)),
                None => Err(GatewayError::NoUpstreamData(error)),
            },
            (Ok(_), None) => unreachable!("a fetch only succeeds through a provider"),
        }
    }

    async fn signed_release(&self, key: &ArtifactKey) -> Result<Option<(UnixMillis, Value)>> {
        let Some(stored) = self.store.get(key).await? else { return Ok(None) };
        let document = verify_catalog(&stored.bytes, &self.signer.trusted_keys()).ok();
        Ok(document.and_then(|document| Some((knz_core::time::parse_rfc3339(document["generated_at"].as_str()?)?, document))))
    }

    /// The last release: the public catalog, or the private record of a later
    /// one that did not get that far.
    async fn stored_release(&self) -> Result<Option<StoredRelease>> {
        let record = self.signed_release(&ArtifactKey::ReleaseRecord).await?;
        let recorded = record.and_then(|(at_ms, document)| Some((at_ms, serde_json::from_value::<ReleaseRecord>(document).ok()?)));
        let public = self.signed_release(&ArtifactKey::Catalog).await?;
        let public = public.and_then(|(at_ms, document)| Some((at_ms, serde_json::from_value::<Catalog>(document).ok()?)));
        Ok(match (recorded, public) {
            (Some((at_ms, record)), public) if public.as_ref().is_none_or(|(public_ms, _)| at_ms >= *public_ms) => {
                Some(StoredRelease { at_ms, catalog: record.catalog, revisions: record.revisions })
            }
            // Without its record, nobody knows what this release took off the catalog.
            (_, Some((at_ms, catalog))) => {
                let stations = catalog.stations.iter().map(|entry| (entry.station_id.clone(), entry.unrecorded_revision())).collect();
                Some(StoredRelease { at_ms, catalog, revisions: Revisions { complete_after_ms: at_ms, stations } })
            }
            (_, None) => None,
        })
    }

    async fn released_stations(&self) -> Result<ReleasedStations> {
        let mut released = ReleasedStations::default();
        if let Some(StoredRelease { at_ms, catalog, revisions }) = self.stored_release().await? {
            released.stored_ms = Some(at_ms);
            released.entries = catalog.stations.into_iter().map(|entry| (entry.station_id.clone(), entry)).collect();
            released.revisions = revisions;
        }
        for station in self.repo.stations().await? {
            let Some(last) = self.repo.last_publication(&station.id).await? else { continue };
            let station_id = station.id.clone();
            let is_live = last.withdrawn_at_ms.is_none();
            let revision = last.last_revision().map(|revision| revision.id.as_str());
            let unrecorded = released.unrecorded(&station_id);
            // All that there is to go by without a record.
            let is_alike =
                unrecorded.is_some_and(|entry| (entry.published_at_ms(), &entry.package.sha256) == (Some(last.published_at_ms), &last.package_sha256));
            let is_ahead = match released.revision(&station_id) {
                _ if released.stored_ms.is_none() => true,
                Some(stored) if revision == Some(stored) => false,
                // From before there were revisions, when a store had one repository,
                // whose publications were each later than the last.
                Some(_) if is_alike => !is_live,
                Some(_) if last.revision.is_none() && unrecorded.is_some_and(|entry| entry.published_at_ms() < Some(last.published_at_ms)) => true,
                Some(stored) => {
                    let recorded = self.repo.station_revisions(&station_id).await?;
                    recorded.iter().any(|revision| revision.id == stored || revision.replaces.as_deref() == Some(stored))
                }
                // The store never had it, or has lost what it knew up to some release.
                None => last.withdrawn_at_ms.unwrap_or(last.published_at_ms) > released.revisions.complete_after_ms,
            };
            if is_ahead {
                released.ahead = true;
                let entry = if is_live { catalog::entry(&self.as_published(station, &last).await?, last.published_at_ms) } else { None };
                released.apply(&station_id, entry, last.last_revision());
                continue;
            }
            let is_recorded = match released.revision(&station_id) {
                Some(stored) => is_alike || revision.or((!is_live).then_some(UNRECORDED_WITHDRAWAL)) == Some(stored),
                None => !is_live,
            };
            if is_recorded {
                released.on_record.insert(station_id);
            } else if released.revision(&station_id).is_none() {
                // Somebody took it off the catalog, and the record of that is lost.
                let lost = format!("lost-{}", released.revisions.complete_after_ms);
                released.revisions.stations.insert(station_id, lost);
            }
        }
        Ok(released)
    }

    /// `station` with the name and package of `publication`, which are not its
    /// current ones when an upload has not been published yet.
    async fn as_published(&self, mut station: Station, publication: &Publication) -> Result<Station> {
        let listing = match publication.listing.clone() {
            Some(listing) => listing,
            None => {
                let package = self.open_package(&publication.package_sha256).await?;
                Listing { name: package.name(), package: package.package_ref(publication.published_at_ms) }
            }
        };
        station.name = listing.name;
        station.package = Some(listing.package);
        Ok(station)
    }

    async fn signed_time(&self, key: &ArtifactKey, domain: SigningDomain, member: &str) -> Result<Option<UnixMillis>> {
        let stored = self.store.get(key).await?;
        Ok(stored
            .and_then(|stored| verify_in(domain, &stored.bytes, &self.signer.trusted_keys()).ok())
            .and_then(|document| document[member].as_str().and_then(knz_core::time::parse_rfc3339)))
    }

    /// The timestamp of the next release. Clients refuse a catalog or a world
    /// index older than the one they have, so each is later than every one
    /// before it, even when the clock steps back. What is in the store counts
    /// too, for a repository that started empty: every document, since an
    /// interrupted release leaves some newer than others. Also later than
    /// `after_ms`, if given.
    async fn release_time(&self, after_ms: Option<UnixMillis>) -> Result<UnixMillis> {
        let index_ms = self.signed_time(&ArtifactKey::WorldIndex, SigningDomain::World, "catalog_generated_at").await?;
        let last_ms = self.stored_release().await?.map(|release| release.at_ms).max(index_ms).max(after_ms);
        let now_ms = self.clock.now_ms();
        Ok(self.repo.reserve_release_time(last_ms.map_or(now_ms, |last_ms| now_ms.max(last_ms + 1))).await?)
    }

    /// The published directories that are not in the store, because the release
    /// they belong to was interrupted. They go out ahead of any catalog that
    /// lists their station.
    async fn missing_directories(&self, stations: &ReleasedStations) -> Result<Vec<ReleaseFile>> {
        let mut missing = Vec::new();
        // For any other publication the repository does not know which directory it has.
        for station_id in &stations.on_record {
            let Some(publication) = self.repo.publication(station_id).await? else { continue };
            let is_published = |bytes: &[u8]| sha256_hex(bytes) == publication.directory_sha256;
            let Some(key) = ArtifactKey::directory(station_id) else { continue };
            if self.store.get(&key).await?.is_some_and(|stored| is_published(&stored.bytes)) {
                continue;
            }
            match self.repo.published_directory(station_id).await?.filter(|body| is_published(body.as_bytes())) {
                Some(body) => missing.push((key, Some(body.into()))),
                // Published before directories were recorded, and released then:
                // the file was lost later. No reason to hold up other stations.
                None => tracing::error!(station_id, "directory.json is not the one last published; publish the station again"),
            }
        }
        Ok(missing)
    }

    /// What the world index says about a station, if its archive is there.
    async fn indoor_station(&self, station_id: &str, released: &CatalogStation, plan: &CalibrationPlan) -> Result<WorldStation> {
        let package = self.open_package(&released.package.sha256).await?;
        let car_advice = plan.car_advice(&package.sha256).unwrap_or(false);
        Ok(world_index::indoor_station(station_id, &released.name, &package, car_advice, &self.config.world)?.0)
    }

    /// The two signed documents that say which stations exist, after the
    /// calibrations the index promises. They are built together, so they
    /// always agree, and before anything is written.
    async fn build_release(&self, at_ms: UnixMillis, stations: ReleasedStations, plan: CalibrationPlan) -> Result<Vec<ReleaseFile>> {
        let mut indoor = Vec::new();
        for (station_id, released) in &stations.entries {
            match self.indoor_station(station_id, released, &plan).await {
                Ok(entry) => indoor.push(entry),
                // Possibly gone in a moment, so no reason to take a station off the map.
                Err(error @ GatewayError::Store(_)) => return Err(error),
                // One station's damaged package must not stop every other station
                // from publishing. The station being published was checked already.
                Err(error) => tracing::error!(station_id, %error, "published station left out of the world index"),
            }
        }
        let catalog = catalog::build(at_ms, stations.entries.into_values().collect());
        let world_index = world_index::sign(&world_index::build(catalog.generated_at.clone(), indoor, &self.config.world), &self.signer)?;
        let sign = |document: serde_json::Result<Value>| {
            self.signer.sign(&document.expect("catalog serialises")).map(Bytes::from).map_err(|e| GatewayError::Invalid(e.to_string()))
        };
        let public = sign(serde_json::to_value(&catalog))?;
        let record = sign(serde_json::to_value(ReleaseRecord { catalog, revisions: stations.revisions }))?;
        let mut files = plan.files;
        files.extend([(ArtifactKey::ReleaseRecord, Some(record)), (ArtifactKey::WorldIndex, Some(world_index.into())), (ArtifactKey::Catalog, Some(public))]);
        Ok(files)
    }

    /// Stages `files`, runs `record`, which puts the change in the repository,
    /// and only then lets clients see the files, in order. Nobody can read a
    /// release that is not on record, and when staging or `record` fails
    /// nothing has changed. Once it is on record it stands: should a file fail
    /// to go out after that, [`finish_release`](Self::finish_release) follows
    /// up. Callers hold `publish_lock`.
    async fn commit<T>(&self, files: Vec<ReleaseFile>, record: impl Future<Output = Result<T>> + Send) -> Result<T> {
        let mut staged = Vec::new();
        for (key, bytes) in files {
            let file = match bytes {
                Some(bytes) => Some(self.store.stage(&key, bytes).await?),
                None => None,
            };
            staged.push((key, file));
        }
        let recorded = record.await?;
        for (key, file) in staged {
            match file {
                Some(file) => drop(file.promote().await?),
                None => self.store.remove(&key).await?,
            }
        }
        Ok(recorded)
    }

    /// Makes the store agree with what is on record: the process stopped, or
    /// the store failed, after a change was recorded; a file was lost; a backup
    /// was restored; or a demo ran here before. Runs at startup and on every
    /// [`refresh_all`](Self::refresh_all).
    pub async fn finish_release(&self) {
        let _guard = self.publish_lock.lock().await;
        match self.finish_release_locked().await {
            Ok(false) => {}
            Ok(true) => tracing::warn!("finished a release that had been interrupted"),
            Err(error) => tracing::error!(%error, "an interrupted release could not be finished"),
        }
    }

    async fn finish_release_locked(&self) -> Result<bool> {
        let _releases = self.store.lock_releases().await?;
        // Calibrations go first and by themselves. A withdrawn one must not stay
        // public because of some other station.
        let stations = self.released_stations().await?;
        let mut plan = self.plan_calibrations(&self.released_calibrations().await?, &stations).await?;
        let files = std::mem::take(&mut plan.files);
        let changed = !files.is_empty();
        self.commit(files, async { Ok(()) }).await?;
        if !self.release_is_due(&stations, &plan).await? {
            return Ok(changed);
        }
        if stations.stored_ms.is_none() {
            for entry in stations.entries.values() {
                // The store may have lost everything, and a catalog of packages
                // that are gone is no use to anyone.
                self.open_package(&entry.package.sha256).await?;
            }
        }
        let mut files = self.missing_directories(&stations).await?;
        files.extend(self.build_release(self.release_time(None).await?, stations, plan).await?);
        self.commit(files, async { Ok(()) }).await?;
        Ok(true)
    }

    /// Whether the catalog and the world index are missing, belong to different
    /// releases, or are not those of the last change, or the index lacks a
    /// station that could be on it. With nothing on record
    /// and no release signed with this key, whatever is there is left alone.
    async fn release_is_due(&self, stations: &ReleasedStations, plan: &CalibrationPlan) -> Result<bool> {
        if stations.ahead || stations.stored_ms.is_none() {
            return Ok(stations.ahead);
        }
        if self.signed_time(&ArtifactKey::Catalog, SigningDomain::Catalog, "generated_at").await? != stations.stored_ms {
            return Ok(true);
        }
        let Some(stored) = self.store.get(&ArtifactKey::WorldIndex).await? else { return Ok(true) };
        let Ok(index) = world_index::verify(&stored.bytes, &self.signer.trusted_keys(), None) else { return Ok(true) };
        let outdated = |station: &knz_core::world::WorldStation| {
            let car_advice = stations.package_sha256(&station.station_id).and_then(|sha256| plan.car_advice(sha256));
            car_advice.is_some_and(|car_advice| car_advice != station.car_advice)
        };
        if knz_core::time::parse_rfc3339(&index.catalog_generated_at) != stations.stored_ms || index.stations.iter().any(outdated) {
            return Ok(true);
        }
        // A station is left out, or only a dot, while its archive is gone or damaged.
        let document = verify_in(SigningDomain::World, &stored.bytes, &self.signer.trusted_keys()).unwrap_or_default();
        let indexed: HashMap<&str, &Value> =
            document["stations"].as_array().into_iter().flatten().filter_map(|station| Some((station["station_id"].as_str()?, station))).collect();
        for (station_id, entry) in &stations.entries {
            match self.indoor_station(station_id, entry, plan).await {
                Ok(entry) if indexed.get(station_id.as_str()).is_some_and(|indexed| world_index::is_same_indoors(indexed, &entry)) => {}
                Ok(_) => return Ok(true),
                Err(error @ GatewayError::Store(_)) => return Err(error),
                Err(_) => {}
            }
        }
        Ok(false)
    }

    /// Refuses a package that the station had before its last publication or
    /// withdrawal, when the repository does not know of that one: it came from a
    /// backup, or another gateway made it. Uploading the package again says that
    /// it is meant.
    fn check_package_is_news(&self, station: &Station, stations: &ReleasedStations) -> Result<()> {
        let (Some(revision), Some(package)) = (stations.revision(&station.id), &station.package) else { return Ok(()) };
        let is_news = stations.on_record.contains(&station.id)
            || stations.package_sha256(&station.id) == Some(&package.sha256)
            || package.replaces.as_deref() == Some(revision);
        is_news.then_some(()).ok_or_else(|| GatewayError::Overtaken(station.id.clone()))
    }

    async fn publish_locked(&self, station_id: &str, actor: &str) -> Result<Publication> {
        let station = self.require_station(station_id).await?;
        let package = self.package(&station).await?;
        let saved = self.repo.alignment(station_id).await?.ok_or_else(|| GatewayError::NoAlignment(station_id.to_owned()))?;
        // Solved again from the control points rather than trusting the
        // stored figures: the gate holds even if the row was edited by hand.
        let report = alignment::evaluate(&package.frame, &saved.control_points)?;
        if !report.passes_gate {
            return Err(GatewayError::AlignmentGate(Box::new(report)));
        }
        // Advice or not is a few bytes; whether the entry fits is asked before the upstream is.
        world_index::indoor_station(station_id, &station.name, &package, false, &self.config.world)?;
        let prepared_from = self.released_stations().await?;
        self.check_package_is_news(&station, &prepared_from)?;

        let now_ms = self.clock.now_ms();
        let (snapshot, upstream_stale) = self.ingest(station_id, now_ms).await?;

        // Only now, so that a slow upstream holds up no other gateway; and before
        // anything else is read, so that what the others released counts.
        let _releases = self.store.lock_releases().await?;
        let mut stations = self.released_stations().await?;
        let alignment_version = self.repo.alignment(station_id).await?.map(|alignment| alignment.version);
        // A revision never comes back, also if the station was published and withdrawn again.
        if stations.revision(station_id) != prepared_from.revision(station_id)
            || self.require_station(station_id).await? != station
            || alignment_version != Some(saved.version)
        {
            return Err(GatewayError::Overtaken(station_id.to_owned()));
        }
        let at_ms = self.release_time(None).await?;
        let entry = catalog::entry(&station, at_ms).ok_or_else(|| GatewayError::NoPackage(station_id.to_owned()))?;
        // For the calibrations. It is on record with its revision once the directory is built.
        stations.entries.insert(station_id.to_owned(), entry.clone());
        let plan = self.plan_calibrations(&self.released_calibrations().await?, &stations).await?;
        let car_advice = plan.car_advice(&package.sha256).unwrap_or(false);
        let (_, world_warnings) = world_index::indoor_station(station_id, &station.name, &package, car_advice, &self.config.world)?;
        let built = directory::build(&directory::DirectoryInput {
            station: &station,
            package: &package,
            aligner: Aligner { frame: package.frame, params: report.params },
            snapshot: &snapshot,
            stale: upstream_stale,
            now_ms,
            config: &self.config,
        });
        let directory = serde_json::to_string(&built.doc).expect("directory serialises");
        let directory_sha256 = sha256_hex(directory.as_bytes());
        let change = json!({
            "published_at_ms": at_ms, "actor": actor, "package_sha256": package.sha256,
            "alignment_version": saved.version, "directory_sha256": directory_sha256,
        });
        let revision = StationRevision::after(stations.revision(station_id), &change).map_err(no_randomness)?;
        // Its last directory is not missing, but about to be replaced.
        stations.on_record.remove(station_id);
        let mut files = self.missing_directories(&stations).await?;
        stations.apply(station_id, Some(entry), Some(&revision));
        let publication = Publication {
            station_id: station_id.to_owned(),
            published_at_ms: at_ms,
            actor: actor.to_owned(),
            package_sha256: package.sha256.clone(),
            alignment_version: saved.version,
            alignment_rms_m: report.rms_m,
            directory_sha256,
            facility_count: built.doc.facilities.len(),
            store_count: built.doc.stores.len(),
            upstream_as_of_ms: snapshot.fetched_at_ms,
            upstream_stale,
            snap_audit: built.snap_audit,
            warnings: built.warnings.into_iter().chain(world_warnings).collect(),
            listing: station.package.clone().map(|package| Listing { name: station.name.clone(), package }),
            revision: Some(revision),
            withdrawn_at_ms: None,
            withdrawal: None,
        };
        // The catalog goes out last: it never points at artifacts that are not there.
        let directory_key = ArtifactKey::directory(station_id).ok_or_else(|| GatewayError::UnknownStation(station_id.to_owned()))?;
        files.push((directory_key, Some(directory.clone().into())));
        files.extend(self.build_release(at_ms, stations, plan).await?);
        // The archive may have gone since the package was opened.
        self.stored_archive(&package.sha256).await?;

        let snapped = publication.snap_audit.iter().filter(|row| row.outcome == SnapOutcome::Snapped).count();
        let detail = json!({
            "package_sha256": publication.package_sha256,
            "alignment_version": publication.alignment_version,
            "rms_mm": mm(publication.alignment_rms_m),
            "facilities": publication.facility_count,
            "stores": publication.store_count,
            "snapped": snapped,
            "upstream": if publication.upstream_stale { "last_known_good" } else { "live" },
            "directory_sha256": publication.directory_sha256,
        });
        let entry = self.audit_entry(actor, "publish.succeeded", Some(station_id), detail);
        self.write_overlay(station_id, now_ms).await?;
        self.commit(files, async { Ok(self.repo.record_publication(&publication, &directory, entry).await?) }).await?;
        Ok(publication)
    }

    /// Takes a station off the catalog and the world map. Its package,
    /// directory and overlay stay where they are, for clients that have it
    /// open; publishing it again brings it back.
    pub async fn withdraw(&self, station_id: &str, actor: &str) -> Result<WithdrawReport> {
        self.require_station(station_id).await?;
        let publication = {
            let _guard = self.publish_lock.lock().await;
            let _releases = self.store.lock_releases().await?;
            let not_published = || GatewayError::NotPublished(station_id.to_owned());
            let live = self.repo.publication(station_id).await?.ok_or_else(not_published)?;
            let mut stations = self.released_stations().await?;
            // The operator means the one on record here, and that one is gone.
            if !stations.on_record.contains(station_id) {
                return Err(GatewayError::Overtaken(station_id.to_owned()));
            }
            let at_ms = self.release_time(None).await?;
            let change = json!({ "withdrawn_at_ms": at_ms, "actor": actor, "directory_sha256": live.directory_sha256 });
            let revision = StationRevision::after(stations.revision(station_id), &change).map_err(no_randomness)?;
            stations.apply(station_id, None, Some(&revision));
            let entry = self.audit_entry(actor, "publish.withdrawn", Some(station_id), json!({ "package_sha256": live.package_sha256 }));
            let mut files = self.missing_directories(&stations).await?;
            let plan = self.plan_calibrations(&self.released_calibrations().await?, &stations).await?;
            files.extend(self.build_release(at_ms, stations, plan).await?);
            self.commit(files, async { self.repo.withdraw_publication(station_id, at_ms, revision, entry).await?.ok_or_else(not_published) }).await?
        };
        tracing::info!(station_id, "withdrawn");
        Ok(WithdrawReport { publication, catalog: self.catalog_status().await? })
    }

    /// Publishes a station: directory, overlay, and the re-signed catalog
    /// and world index.
    ///
    /// Refused — with nothing written and the refusal audited — when the
    /// station has no package or alignment, when the alignment fails the RMS
    /// gate, when its world map entry cannot be cut to size, or when the
    /// upstream is down and no earlier snapshot exists.
    pub async fn publish(&self, station_id: &str, actor: &str) -> Result<PublishReport> {
        let outcome = {
            let _guard = self.publish_lock.lock().await;
            self.publish_locked(station_id, actor).await
        };
        match outcome {
            Ok(publication) => {
                tracing::info!(station_id, stale = publication.upstream_stale, "published");
                Ok(PublishReport { publication, upstream: self.upstream_health(station_id), catalog: self.catalog_status().await? })
            }
            Err(error) => {
                if !matches!(error, GatewayError::UnknownStation(_) | GatewayError::Repo(_) | GatewayError::Store(_)) {
                    let mut detail = json!({ "code": error.code() });
                    if let GatewayError::AlignmentGate(report) = &error {
                        detail["rms_mm"] = json!(mm(report.rms_m));
                    }
                    self.audit(actor, "publish.refused", Some(station_id), detail).await?;
                }
                Err(error)
            }
        }
    }

    /// Reads the catalog back from the store and verifies it, exactly as a client would.
    pub async fn catalog_status(&self) -> Result<CatalogStatus> {
        let key = self.signer.public_key();
        let Some(artifact) = self.store.get(&ArtifactKey::Catalog).await? else {
            return Ok(CatalogStatus { published: false, signature_valid: false, error: None, generated_at: None, station_count: 0, etag: None, key });
        };
        let verified = verify_catalog(&artifact.bytes, &self.signer.trusted_keys());
        let catalog = verified.as_ref().ok();
        Ok(CatalogStatus {
            published: true,
            signature_valid: verified.is_ok(),
            error: verified.as_ref().err().map(ToString::to_string),
            generated_at: catalog.and_then(|c| c["generated_at"].as_str()).map(str::to_owned),
            station_count: catalog.and_then(|c| c["stations"].as_array()).map_or(0, Vec::len),
            etag: Some(artifact.etag),
            key,
        })
    }

    // --------------------------------------------------------------- audit

    pub async fn audit_page(&self, filter: &AuditFilter) -> Result<AuditPage> {
        let all = self.repo.audit(&AuditFilter::default()).await?;
        let first_broken_seq = first_broken_link(&all);
        let limit = filter.limit.unwrap_or(200).min(1_000);
        let entries = self.repo.audit(&AuditFilter { limit: Some(limit), ..filter.clone() }).await?;
        Ok(AuditPage { entries, chain_intact: first_broken_seq.is_none(), first_broken_seq, total: all.len() })
    }
}

#[cfg(test)]
mod tests {
    use crate::model::OverlayStamp;

    #[test]
    fn overlay_stamps_strictly_increase_even_when_the_clock_stalls_or_steps_back() {
        let first = OverlayStamp::next(None, 5_000);
        assert_eq!(first, OverlayStamp { generated_at_ms: 5_000, seq: 1 });
        let same_instant = OverlayStamp::next(Some(first), 5_000);
        assert_eq!(same_instant, OverlayStamp { generated_at_ms: 5_001, seq: 2 });
        let stepped_back = OverlayStamp::next(Some(same_instant), 4_000);
        assert_eq!(stepped_back, OverlayStamp { generated_at_ms: 5_002, seq: 3 });
        assert_eq!(OverlayStamp::next(Some(stepped_back), 60_000), OverlayStamp { generated_at_ms: 60_000, seq: 4 });
    }
}
