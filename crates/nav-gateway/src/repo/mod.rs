//! Persistence behind one trait.
//!
//! Production runs on PostgreSQL (`migrations/*.sql` is the schema of
//! record). [`MemoryRepository`] and [`SqliteRepository`] implement the same
//! contract with no external service, so the test suites and a laptop run
//! the real pipeline. A PostgreSQL implementation is one more `impl
//! Repository`; the trait is async so it can sit on a connection pool.

mod memory;
mod sqlite;

use async_trait::async_trait;
use serde_json::json;

pub use memory::MemoryRepository;
pub use sqlite::SqliteRepository;

use crate::clock::UnixMillis;
use crate::model::{
    AuditEntry, AuditFilter, CalibrationId, EmergencyOverride, LiveStamp, NewAudit, OverlayStamp, Publication, SavedAlignment, SavedCalibration, Station,
    StationRevision,
};
use crate::signing::canonical_json;
use crate::transit::ledger::{RailLedger, RailOwner};
use crate::upstream::UpstreamSnapshot;
use crate::{helmert, sha256_hex};

/// `prev_hash` of the first audit entry.
pub const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

#[derive(Debug, thiserror::Error)]
pub enum RepoError {
    #[error("alignment for {station_id} has RMS {rms_m:.3} m; the gate is {gate} m", gate = helmert::RMS_GATE_M)]
    AlignmentFailsGate { station_id: String, rms_m: f64 },
    #[error("a publication of {station_id} at {published_at_ms} is not newer than its last one")]
    PublicationNotNewest { station_id: String, published_at_ms: UnixMillis },
    /// An upload has to follow every calibration of its package on record, and a
    /// publish every one that was published.
    #[error("calibration {calibration_seq} of {station_id} is not newer than the last one for its package")]
    CalibrationNotNewest { station_id: String, calibration_seq: u64 },
    #[error("storage backend failed: {0}")]
    Backend(String),
}

impl RepoError {
    fn calibration_not_newest(id: &CalibrationId) -> Self {
        Self::CalibrationNotNewest { station_id: id.station_id.clone(), calibration_seq: id.calibration_seq }
    }
}

pub type RepoResult<T> = Result<T, RepoError>;

/// An alignment about to be saved; the repository assigns its version.
#[derive(Debug, Clone, PartialEq)]
pub struct NewAlignment {
    pub station_id: String,
    pub control_points: Vec<crate::model::ControlPoint>,
    pub params: helmert::HelmertParams,
    pub rms_m: f64,
    pub max_residual_m: f64,
    pub saved_at_ms: UnixMillis,
    pub saved_by: String,
}

#[async_trait]
pub trait Repository: Send + Sync {
    async fn upsert_station(&self, station: &Station) -> RepoResult<()>;
    async fn station(&self, id: &str) -> RepoResult<Option<Station>>;
    /// Ordered by id.
    async fn stations(&self) -> RepoResult<Vec<Station>>;

    /// Saves a new version. Refuses an alignment at or over the RMS gate:
    /// the store itself never holds one that could not be published.
    async fn save_alignment(&self, alignment: NewAlignment) -> RepoResult<SavedAlignment>;
    /// The latest saved version.
    async fn alignment(&self, station_id: &str) -> RepoResult<Option<SavedAlignment>>;

    async fn insert_override(&self, ovr: &EmergencyOverride) -> RepoResult<()>;
    /// Stamps an override cleared. `None` when it does not exist in this
    /// station or was cleared already.
    async fn clear_override(&self, station_id: &str, id: &str, at_ms: UnixMillis, by: &str) -> RepoResult<Option<EmergencyOverride>>;
    /// Every override of the station, newest first, cleared and expired included.
    async fn overrides(&self, station_id: &str) -> RepoResult<Vec<EmergencyOverride>>;

    async fn put_upstream_snapshot(&self, station_id: &str, snapshot: &UpstreamSnapshot) -> RepoResult<()>;
    async fn upstream_snapshot(&self, station_id: &str) -> RepoResult<Option<UpstreamSnapshot>>;

    /// A timestamp for the next release of the catalog and the world index: at
    /// least `at_least_ms`, and after every one handed out before and every
    /// publication on record, whatever the clock does. Never handed out twice.
    async fn reserve_release_time(&self, at_least_ms: UnixMillis) -> RepoResult<UnixMillis>;

    /// Stores the publication, which becomes the live one, the `directory.json`
    /// it goes with and its audit entry: all or nothing. Refuses one that is
    /// not newer than the station's last.
    async fn record_publication(&self, publication: &Publication, directory: &str, entry: NewAudit) -> RepoResult<()>;
    /// The `directory.json` of the station's last publication, byte for byte.
    async fn published_directory(&self, station_id: &str) -> RepoResult<Option<String>>;
    /// The station's most recent publication, which may have been withdrawn.
    async fn last_publication(&self, station_id: &str) -> RepoResult<Option<Publication>>;
    /// The live publication: the most recent one, unless it was withdrawn.
    async fn publication(&self, station_id: &str) -> RepoResult<Option<Publication>> {
        Ok(self.last_publication(station_id).await?.filter(|publication| publication.withdrawn_at_ms.is_none()))
    }
    /// Every change of the station on record, in no particular order.
    async fn station_revisions(&self, station_id: &str) -> RepoResult<Vec<StationRevision>>;
    /// Stamps the live publication withdrawn, stores the audit entry — both or
    /// neither — and returns the publication. `None`, and no entry, when the
    /// station has none. An older publication does not come back to life.
    async fn withdraw_publication(&self, station_id: &str, at_ms: UnixMillis, revision: StationRevision, entry: NewAudit) -> RepoResult<Option<Publication>>;

    /// Stores a staged calibration and its audit entry: both or neither. Refuses
    /// one whose seq is not above every other of the same package.
    async fn insert_calibration(&self, calibration: &SavedCalibration, entry: NewAudit) -> RepoResult<()>;
    async fn calibration(&self, id: &CalibrationId) -> RepoResult<Option<SavedCalibration>>;
    /// Every calibration of the station, for whichever package, newest upload first.
    async fn calibrations(&self, station_id: &str) -> RepoResult<Vec<SavedCalibration>>;
    /// What clients should have: per package, the calibration published last,
    /// which is either still published or withdrawn.
    async fn released_calibrations(&self) -> RepoResult<Vec<SavedCalibration>>;
    /// Makes a calibration its package's published one, supersedes every one
    /// with a lower seq, and stores the audit entry: all or nothing. Refuses a
    /// superseded one. `None`, and no entry, when there is no such calibration.
    async fn publish_calibration(&self, id: &CalibrationId, at_ms: UnixMillis, by: &str, entry: NewAudit) -> RepoResult<Option<SavedCalibration>>;
    /// Stamps a published calibration withdrawn and stores the audit entry.
    /// `None`, and no entry, when it is not published.
    async fn withdraw_calibration(&self, id: &CalibrationId, at_ms: UnixMillis, by: &str, entry: NewAudit) -> RepoResult<Option<SavedCalibration>>;

    /// Puts a released calibration on record that this repository had lost, in
    /// place of any it has under that seq, supersedes every one with a lower
    /// seq, and stores the audit entry: all or nothing.
    async fn restore_calibration(&self, calibration: &SavedCalibration, entry: NewAudit) -> RepoResult<()>;

    /// Records the stamp of the overlay just published. Never moves a stored
    /// stamp backwards: each field keeps the larger of the stored and new value.
    async fn put_overlay_stamp(&self, station_id: &str, stamp: OverlayStamp) -> RepoResult<()>;
    async fn overlay_stamp(&self, station_id: &str) -> RepoResult<Option<OverlayStamp>>;

    /// The stamp for a railway's next live document: after every one handed out
    /// before and after `published`, the one in the snapshot store, whatever the
    /// clock does. It is on record once this returns, and never handed out twice.
    async fn advance_live_stamp(&self, railway: &str, published: Option<LiveStamp>, now_ms: UnixMillis) -> RepoResult<LiveStamp>;

    /// Which feed may publish trains.
    async fn rail_owner(&self) -> RepoResult<Option<RailOwner>>;
    /// Stores `next` if `last` is still the owner on record. `false` when
    /// another gateway was faster; then nothing changed.
    async fn replace_rail_owner(&self, last: Option<&RailOwner>, next: &RailOwner) -> RepoResult<bool>;
    async fn rail_ledger(&self, railway: &str) -> RepoResult<Option<RailLedger>>;
    /// Stores `next` if `last` is still what is on record. `false` when another
    /// gateway was faster; then nothing changed.
    async fn replace_rail_ledger(&self, railway: &str, last: Option<&RailLedger>, next: &RailLedger) -> RepoResult<bool>;

    /// Appends to the audit log, assigning `seq` and chaining the hash.
    async fn append_audit(&self, entry: NewAudit) -> RepoResult<AuditEntry>;
    /// Matching entries, newest first.
    async fn audit(&self, filter: &AuditFilter) -> RepoResult<Vec<AuditEntry>>;
}

/// The hash that seals one audit entry onto its predecessor.
pub fn chain_hash(prev_hash: &str, seq: u64, entry: &NewAudit) -> String {
    let body =
        json!({ "seq": seq, "at_ms": entry.at_ms, "actor": entry.actor, "action": entry.action, "station_id": entry.station_id, "detail": entry.detail });
    // Audit details are written by this crate and hold no fractional numbers;
    // should one appear, its textual form is hashed instead of failing the write.
    let canonical = canonical_json(&body).unwrap_or_else(|_| body.to_string().into_bytes());
    let mut sealed = prev_hash.as_bytes().to_vec();
    sealed.push(b'\n');
    sealed.extend(canonical);
    sha256_hex(&sealed)
}

fn seal(prev: Option<&AuditEntry>, entry: NewAudit) -> AuditEntry {
    let (seq, prev_hash) = prev.map_or((1, GENESIS_HASH.to_owned()), |p| (p.seq + 1, p.hash.clone()));
    let hash = chain_hash(&prev_hash, seq, &entry);
    AuditEntry { seq, at_ms: entry.at_ms, actor: entry.actor, action: entry.action, station_id: entry.station_id, detail: entry.detail, prev_hash, hash }
}

/// Position of the first entry that breaks the chain, if any. `entries` is
/// the whole log in any order.
pub fn first_broken_link(entries: &[AuditEntry]) -> Option<u64> {
    let mut ordered: Vec<&AuditEntry> = entries.iter().collect();
    ordered.sort_unstable_by_key(|e| e.seq);
    let mut prev_hash = GENESIS_HASH.to_owned();
    for (index, entry) in ordered.into_iter().enumerate() {
        let expected_seq = index as u64 + 1;
        let unsealed = NewAudit {
            at_ms: entry.at_ms,
            actor: entry.actor.clone(),
            action: entry.action.clone(),
            station_id: entry.station_id.clone(),
            detail: entry.detail.clone(),
        };
        if entry.seq != expected_seq || entry.prev_hash != prev_hash || entry.hash != chain_hash(&prev_hash, entry.seq, &unsealed) {
            return Some(expected_seq);
        }
        prev_hash.clone_from(&entry.hash);
    }
    None
}

fn check_newest(publication: &Publication, last_ms: Option<UnixMillis>) -> RepoResult<()> {
    if last_ms.is_some_and(|last_ms| publication.published_at_ms <= last_ms) {
        return Err(RepoError::PublicationNotNewest { station_id: publication.station_id.clone(), published_at_ms: publication.published_at_ms });
    }
    Ok(())
}

fn check_gate(alignment: &NewAlignment) -> RepoResult<()> {
    // `!(x < gate)` also catches NaN.
    if !(alignment.rms_m >= 0.0 && alignment.rms_m < helmert::RMS_GATE_M) {
        return Err(RepoError::AlignmentFailsGate { station_id: alignment.station_id.clone(), rms_m: alignment.rms_m });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;
    use crate::model::{CalibrationStatus, ControlPoint, L10n, OutageStatus, OverrideKind, SnapAuditRow, SnapOutcome};
    use crate::transit::{ledger::RailFeed, HostTier};
    use crate::upstream::UpstreamData;

    fn station(id: &str) -> Station {
        Station {
            id: id.into(),
            name: L10n::new("青葉北", "Aoba North"),
            floor_map: BTreeMap::from([("F1".to_owned(), "level-1f".to_owned())]),
            fare_zone_map: BTreeMap::new(),
            package: None,
            created_at_ms: 1_000,
            updated_at_ms: 1_000,
        }
    }

    fn alignment(station_id: &str, rms_m: f64) -> NewAlignment {
        NewAlignment {
            station_id: station_id.into(),
            control_points: vec![ControlPoint {
                id: "cp-1".into(),
                label: Some("gate".into()),
                source_x: 1.5,
                source_y: 2.5,
                target_lon: 10.0,
                target_lat: 45.0,
                enabled: true,
            }],
            params: helmert::HelmertParams { tx_m: 1.0, ty_m: -2.0, scale: 1.0005, rotation_rad: 0.01 },
            rms_m,
            max_residual_m: rms_m * 1.5,
            saved_at_ms: 2_000,
            saved_by: "mika".into(),
        }
    }

    fn outage(id: &str, station_id: &str, created_at_ms: UnixMillis) -> EmergencyOverride {
        EmergencyOverride {
            id: id.into(),
            station_id: station_id.into(),
            kind: OverrideKind::Outage { asset_id: "ev-a".into(), status: OutageStatus::OutOfService },
            reason: "点検 / inspection".into(),
            actor: "mika".into(),
            created_at_ms,
            expires_at_ms: created_at_ms + 60_000,
            cleared_at_ms: None,
            cleared_by: None,
        }
    }

    fn audit(action: &str, station_id: Option<&str>) -> NewAudit {
        NewAudit {
            at_ms: 5_000,
            actor: "mika".into(),
            action: action.into(),
            station_id: station_id.map(str::to_owned),
            detail: json!({ "n": 1, "why": "テスト" }),
        }
    }

    /// The behaviour every `Repository` must share.
    async fn contract(repo: &dyn Repository) {
        // Stations.
        assert!(repo.station("aoba-north").await.unwrap().is_none());
        repo.upsert_station(&station("sakuramachi-central")).await.unwrap();
        repo.upsert_station(&station("aoba-north")).await.unwrap();
        let mut renamed = station("aoba-north");
        renamed.name.en = "Aoba North Station".into();
        renamed.updated_at_ms = 9_000;
        repo.upsert_station(&renamed).await.unwrap();
        assert_eq!(repo.station("aoba-north").await.unwrap().unwrap(), renamed);
        assert_eq!(repo.stations().await.unwrap().iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["aoba-north", "sakuramachi-central"]);

        // Alignments: versions count up per station; the gate holds at the storage layer.
        assert!(repo.alignment("aoba-north").await.unwrap().is_none());
        assert_eq!(repo.save_alignment(alignment("aoba-north", 0.31)).await.unwrap().version, 1);
        let second = repo.save_alignment(alignment("aoba-north", 0.12)).await.unwrap();
        assert_eq!((second.version, second.rms_m), (2, 0.12));
        assert_eq!(repo.save_alignment(alignment("sakuramachi-central", 0.5)).await.unwrap().version, 1);
        assert_eq!(repo.alignment("aoba-north").await.unwrap().unwrap(), second);
        for failing in [1.0, 1.7, f64::NAN, -0.1] {
            assert!(matches!(repo.save_alignment(alignment("aoba-north", failing)).await, Err(RepoError::AlignmentFailsGate { .. })), "{failing}");
        }
        assert_eq!(repo.alignment("aoba-north").await.unwrap().unwrap().version, 2, "a refused save leaves the last good version current");

        // Overrides: newest first, cleared once, scoped to their station.
        repo.insert_override(&outage("ovr-1", "aoba-north", 10_000)).await.unwrap();
        repo.insert_override(&outage("ovr-2", "aoba-north", 20_000)).await.unwrap();
        repo.insert_override(&outage("ovr-3", "sakuramachi-central", 30_000)).await.unwrap();
        assert_eq!(repo.overrides("aoba-north").await.unwrap().iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["ovr-2", "ovr-1"]);
        assert!(repo.clear_override("sakuramachi-central", "ovr-1", 25_000, "ken").await.unwrap().is_none(), "wrong station");
        let cleared = repo.clear_override("aoba-north", "ovr-1", 25_000, "ken").await.unwrap().unwrap();
        assert_eq!((cleared.cleared_at_ms, cleared.cleared_by.as_deref()), (Some(25_000), Some("ken")));
        assert!(repo.clear_override("aoba-north", "ovr-1", 26_000, "ken").await.unwrap().is_none(), "already cleared");
        assert_eq!(repo.overrides("aoba-north").await.unwrap()[1], cleared);

        // Last-known-good upstream snapshot.
        assert!(repo.upstream_snapshot("aoba-north").await.unwrap().is_none());
        let mut snapshot = UpstreamSnapshot { provider: "v0200".into(), fetched_at_ms: 40_000, operations_at_ms: 40_000, data: UpstreamData::default() };
        repo.put_upstream_snapshot("aoba-north", &snapshot).await.unwrap();
        snapshot.operations_at_ms = 41_000;
        snapshot.data.warnings.push("one record repaired".into());
        repo.put_upstream_snapshot("aoba-north", &snapshot).await.unwrap();
        assert_eq!(repo.upstream_snapshot("aoba-north").await.unwrap().unwrap(), snapshot);

        // Publications.
        let revision = |id: &str| StationRevision { id: id.into(), replaces: Some(format!("before {id}")) };
        assert!(repo.publication("aoba-north").await.unwrap().is_none());
        let mut publication = Publication {
            station_id: "aoba-north".into(),
            published_at_ms: 50_000,
            actor: "mika".into(),
            package_sha256: "ab".repeat(32),
            alignment_version: 2,
            alignment_rms_m: 0.12,
            directory_sha256: "cd".repeat(32),
            facility_count: 12,
            store_count: 4,
            upstream_as_of_ms: 40_000,
            upstream_stale: false,
            snap_audit: vec![SnapAuditRow {
                entity_id: "F-01".into(),
                name: "コインロッカー".into(),
                floor_code: "F1".into(),
                level_id: Some("level-1f".into()),
                rflag: Some(0),
                precision_m: Some(1.0),
                outcome: SnapOutcome::Snapped,
                target_id: Some("node:104".into()),
                distance_m: Some(0.75),
            }],
            warnings: vec![],
            listing: None,
            revision: Some(revision("1")),
            withdrawn_at_ms: None,
            withdrawal: None,
        };
        // Release times only ever go up, and start after what is on record.
        assert_eq!(repo.reserve_release_time(45_000).await.unwrap(), 45_000);
        let published = || audit("publish.succeeded", Some("aoba-north"));
        let withdrawal = || audit("publish.withdrawn", Some("aoba-north"));
        assert!(repo.last_publication("aoba-north").await.unwrap().is_none(), "a reservation is not a release");
        repo.record_publication(&publication, "{ \"v\": 1 }", published()).await.unwrap();
        assert_eq!(repo.reserve_release_time(45_000).await.unwrap(), 50_001, "after the publication");
        assert_eq!(repo.reserve_release_time(1_000).await.unwrap(), 50_002, "after the last reservation");
        publication.published_at_ms = 60_000;
        publication.revision = None;
        publication.upstream_stale = true;
        assert!(repo.published_directory("sakuramachi-central").await.unwrap().is_none());
        assert_eq!(repo.published_directory("aoba-north").await.unwrap().as_deref(), Some("{ \"v\": 1 }"));
        repo.record_publication(&publication, "{ \"v\": 2 }", published()).await.unwrap();
        assert_eq!(repo.publication("aoba-north").await.unwrap().unwrap(), publication);
        assert_eq!(repo.audit(&AuditFilter::default()).await.unwrap().len(), 2);

        let withdrawn = repo.withdraw_publication("aoba-north", 70_000, revision("2"), withdrawal()).await.unwrap().unwrap();
        assert_eq!(repo.last_publication("aoba-north").await.unwrap(), Some(withdrawn.clone()));
        assert_eq!(withdrawn, Publication { withdrawn_at_ms: Some(70_000), withdrawal: Some(revision("2")), ..publication.clone() });
        let mut revisions = repo.station_revisions("aoba-north").await.unwrap();
        revisions.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(revisions, [revision("1"), revision("2")], "also of publications that were replaced");
        assert!(repo.station_revisions("sakuramachi-central").await.unwrap().is_empty());
        assert!(repo.publication("aoba-north").await.unwrap().is_none(), "the older publication stays superseded");
        assert!(repo.withdraw_publication("aoba-north", 71_000, revision("3"), withdrawal()).await.unwrap().is_none());
        assert!(repo.withdraw_publication("no-such-station", 71_000, revision("3"), withdrawal()).await.unwrap().is_none());
        // One that could not become the live publication is refused, not lost.
        for published_at_ms in [55_000, 60_000] {
            let late = Publication { published_at_ms, ..publication.clone() };
            assert!(matches!(repo.record_publication(&late, "{}", published()).await, Err(RepoError::PublicationNotNewest { .. })), "{published_at_ms}");
        }
        assert_eq!(repo.published_directory("aoba-north").await.unwrap().as_deref(), Some("{ \"v\": 2 }"), "a refused one leaves no directory either");
        publication.published_at_ms = 80_000;
        repo.record_publication(&publication, "{ \"v\": 3 }", published()).await.unwrap();
        assert_eq!(repo.publication("aoba-north").await.unwrap().unwrap(), publication);
        let so_far = repo.audit(&AuditFilter::default()).await.unwrap();
        let actions: Vec<&str> = so_far.iter().map(|entry| entry.action.as_str()).collect();
        assert_eq!(actions, ["publish.succeeded", "publish.withdrawn", "publish.succeeded", "publish.succeeded"], "one entry per change, none for a refusal");

        // Calibrations: per package, seqs only go up, and one at a time is published.
        let id = |package: &str, calibration_seq| CalibrationId { station_id: "aoba-north".into(), package_sha256: package.repeat(64), calibration_seq };
        let staged = |id: &CalibrationId| SavedCalibration {
            id: id.clone(),
            status: CalibrationStatus::Staged,
            document: format!("{{\"seq\":{}}}", id.calibration_seq),
            uploaded_at_ms: 81_000 + id.calibration_seq as i64,
            uploaded_by: "mika".into(),
            published_at_ms: None,
            published_by: None,
            withdrawn_at_ms: None,
            withdrawn_by: None,
        };
        let entry = || audit("calibration.test", Some("aoba-north"));
        let not_newest = |outcome: RepoResult<()>| matches!(outcome, Err(RepoError::CalibrationNotNewest { .. }));
        let (first, second, third, other) = (id("a", 1), id("a", 2), id("a", 4), id("b", 1));
        for id in [&second, &third, &other] {
            repo.insert_calibration(&staged(id), entry()).await.unwrap();
        }
        for low in [&first, &second, &id("a", 3), &third] {
            assert!(not_newest(repo.insert_calibration(&staged(low), entry()).await), "{low:?}");
        }
        assert_eq!(repo.calibration(&second).await.unwrap(), Some(staged(&second)));
        assert_eq!(repo.calibration(&first).await.unwrap(), None);
        assert_eq!(repo.calibrations("aoba-north").await.unwrap(), [staged(&third), staged(&second), staged(&other)]);
        assert!(repo.calibrations("sakuramachi-central").await.unwrap().is_empty());
        assert!(repo.released_calibrations().await.unwrap().is_empty());
        assert!(repo.publish_calibration(&first, 85_000, "ken", entry()).await.unwrap().is_none(), "unknown");
        assert!(repo.withdraw_calibration(&second, 85_000, "ken", entry()).await.unwrap().is_none(), "not published");

        let live = staged(&second).published(85_000, "ken");
        assert_eq!(repo.publish_calibration(&second, 85_000, "ken", entry()).await.unwrap(), Some(live.clone()));
        assert_eq!(repo.released_calibrations().await.unwrap(), std::slice::from_ref(&live));
        let taken_back = live.withdrawn(86_000, "mika");
        assert_eq!(repo.withdraw_calibration(&second, 86_000, "mika", entry()).await.unwrap(), Some(taken_back.clone()));
        assert!(repo.withdraw_calibration(&second, 87_000, "mika", entry()).await.unwrap().is_none(), "already withdrawn");
        assert_eq!(repo.released_calibrations().await.unwrap(), std::slice::from_ref(&taken_back));
        // Nothing later was published, so it may come back.
        assert_eq!(repo.publish_calibration(&second, 87_000, "ken", entry()).await.unwrap(), Some(taken_back.published(87_000, "ken")));
        repo.publish_calibration(&third, 88_000, "ken", entry()).await.unwrap().unwrap();
        assert_eq!(repo.calibration(&second).await.unwrap().unwrap().status, CalibrationStatus::Superseded);
        // Not even once the later one is withdrawn.
        repo.withdraw_calibration(&third, 89_000, "ken", entry()).await.unwrap().unwrap();
        assert!(not_newest(repo.publish_calibration(&second, 90_000, "ken", entry()).await.map(|_| ())));
        assert_eq!(repo.calibration(&other).await.unwrap(), Some(staged(&other)), "another package's are left alone");
        repo.publish_calibration(&other, 91_000, "ken", entry()).await.unwrap().unwrap();
        let released: Vec<_> = repo.released_calibrations().await.unwrap().into_iter().map(|c| (c.id, c.status)).collect();
        assert_eq!(released, [(third, CalibrationStatus::Withdrawn), (other, CalibrationStatus::Published)]);
        let so_far = repo.audit(&AuditFilter::default()).await.unwrap();
        assert_eq!(so_far.iter().filter(|e| e.action == "calibration.test").count(), 9, "one entry per change, none for a refusal");

        // One that only the snapshot store remembered takes its place again.
        let (lost, next) = (id("b", 5), id("b", 6));
        for id in [&id("b", 2), &lost, &next] {
            repo.insert_calibration(&staged(id), entry()).await.unwrap();
        }
        let found = SavedCalibration { document: "{\"seq\":5,\"found\":true}".into(), ..staged(&lost).published(92_000, "ken").withdrawn(93_000, "ken") };
        repo.restore_calibration(&found, entry()).await.unwrap();
        assert_eq!(repo.calibration(&lost).await.unwrap(), Some(found.clone()));
        assert_eq!(repo.released_calibrations().await.unwrap()[1..], [found]);
        for (id, status) in [(id("b", 1), CalibrationStatus::Superseded), (id("b", 2), CalibrationStatus::Superseded), (next, CalibrationStatus::Staged)] {
            assert_eq!(repo.calibration(&id).await.unwrap().unwrap().status, status);
        }
        let unseen = staged(&id("c", 3)).published(94_000, "ken");
        repo.restore_calibration(&unseen, entry()).await.unwrap();
        assert_eq!(repo.calibration(&unseen.id).await.unwrap(), Some(unseen));
        let so_far = repo.audit(&AuditFilter::default()).await.unwrap();

        // Overlay stamps: per station, and never moved backwards.
        assert!(repo.overlay_stamp("aoba-north").await.unwrap().is_none());
        repo.put_overlay_stamp("aoba-north", OverlayStamp { generated_at_ms: 70_000, seq: 7 }).await.unwrap();
        repo.put_overlay_stamp("aoba-north", OverlayStamp { generated_at_ms: 70_005, seq: 8 }).await.unwrap();
        repo.put_overlay_stamp("aoba-north", OverlayStamp { generated_at_ms: 69_000, seq: 3 }).await.unwrap();
        assert_eq!(repo.overlay_stamp("aoba-north").await.unwrap(), Some(OverlayStamp { generated_at_ms: 70_005, seq: 8 }));
        assert!(repo.overlay_stamp("sakuramachi-central").await.unwrap().is_none());

        // Live stamps: each later than the last and than what is published, per railway.
        let (line, other) = ("odpt.Railway:Toei.Paper", "odpt.Railway:Toei.Ink");
        let stamp = |generated_at_ms, seq| LiveStamp { generated_at_ms, seq };
        assert_eq!(repo.advance_live_stamp(line, None, 70_000).await.unwrap(), stamp(70_000, 1));
        assert_eq!(repo.advance_live_stamp(line, None, 90_000).await.unwrap(), stamp(90_000, 2));
        assert_eq!(repo.advance_live_stamp(line, None, 80_000).await.unwrap(), stamp(90_001, 3), "the clock stepped back");
        assert_eq!(repo.advance_live_stamp(line, Some(stamp(95_000, 9)), 80_000).await.unwrap(), stamp(95_001, 10), "the store is ahead");
        assert_eq!(repo.advance_live_stamp(line, Some(stamp(1_000, 2)), 99_000).await.unwrap(), stamp(99_000, 11), "the store is behind");
        assert_eq!(repo.advance_live_stamp(other, Some(stamp(95_000, 41)), 80_000).await.unwrap(), stamp(95_001, 42));

        // The rail feed's owner, and its ledger per railway.
        let feed = |operator: &str| RailFeed { operator: operator.into(), tier: HostTier::Public, attribution_id: "paper".into() };
        assert!(repo.rail_owner().await.unwrap().is_none() && repo.rail_ledger(line).await.unwrap().is_none());
        let owner = |epoch, operator: &str| RailOwner { epoch, feed: Some(feed(operator)) };
        for (last, next, replaced) in [
            (Some(owner(1, "a")), owner(2, "b"), false),
            (None, owner(1, "a"), true),
            (None, owner(2, "b"), false),
            (Some(owner(1, "b")), owner(2, "b"), false),
            (Some(owner(1, "a")), owner(2, "b"), true),
        ] {
            let before = repo.rail_owner().await.unwrap();
            assert_eq!(repo.replace_rail_owner(last.as_ref(), &next).await.unwrap(), replaced);
            assert_eq!(repo.rail_owner().await.unwrap(), if replaced { Some(next) } else { before });
        }
        let ledger = |epoch| RailLedger::next(None, &feed("a"), epoch, &[], 5, 0);
        assert!(!repo.replace_rail_ledger(line, Some(&ledger(1)), &ledger(2)).await.unwrap(), "there is none to replace");
        assert!(repo.replace_rail_ledger(line, None, &ledger(1)).await.unwrap());
        assert!(!repo.replace_rail_ledger(line, None, &ledger(2)).await.unwrap(), "another gateway was faster");
        assert!(repo.replace_rail_ledger(line, Some(&ledger(1)), &ledger(2)).await.unwrap());
        assert_eq!(repo.rail_ledger(line).await.unwrap(), Some(ledger(2)));
        assert!(repo.rail_ledger(other).await.unwrap().is_none());

        // Audit log: sequential, chained, filterable, newest first.
        let first = repo.append_audit(audit("publish.succeeded", Some("aoba-north"))).await.unwrap();
        let second = repo.append_audit(audit("override.created", Some("aoba-north"))).await.unwrap();
        let third = repo.append_audit(audit("override.cleared", Some("sakuramachi-central"))).await.unwrap();
        assert_eq!((first.seq, second.seq, third.seq), (19, 20, 21));
        assert_eq!((&first.prev_hash, &second.prev_hash, &third.prev_hash), (&so_far[0].hash, &first.hash, &second.hash));
        assert_eq!(so_far.last().unwrap().prev_hash, GENESIS_HASH);
        let all = repo.audit(&AuditFilter::default()).await.unwrap();
        assert_eq!(all[..3], [third.clone(), second.clone(), first.clone()]);
        assert_eq!(first_broken_link(&all), None);
        let by = |filter: AuditFilter| async move { repo.audit(&filter).await.unwrap().iter().map(|e| e.seq).collect::<Vec<_>>() };
        assert_eq!(by(AuditFilter { action: Some("override".into()), ..AuditFilter::default() }).await, [21, 20]);
        assert_eq!(by(AuditFilter { station_id: Some("aoba-north".into()), ..AuditFilter::default() }).await, (1..=20).rev().collect::<Vec<_>>());
        assert_eq!(by(AuditFilter { limit: Some(1), ..AuditFilter::default() }).await, [21]);
        assert_eq!(by(AuditFilter { before_seq: Some(21), limit: Some(1), ..AuditFilter::default() }).await, [20]);
        assert_eq!(by(AuditFilter { actor: Some("nobody".into()), ..AuditFilter::default() }).await, [] as [u64; 0]);
    }

    #[tokio::test]
    async fn memory_repository_contract() {
        contract(&MemoryRepository::new()).await;
    }

    #[tokio::test]
    async fn sqlite_repository_contract() {
        contract(&SqliteRepository::in_memory().unwrap()).await;
    }

    #[tokio::test]
    async fn sqlite_repository_survives_a_restart() {
        let path = std::env::temp_dir().join(format!("nav-gateway-repo-test-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let repo = SqliteRepository::open(&path).unwrap();
            repo.upsert_station(&station("aoba-north")).await.unwrap();
            repo.append_audit(audit("station.created", Some("aoba-north"))).await.unwrap();
            repo.advance_live_stamp("odpt.Railway:Toei.Paper", None, 5_000).await.unwrap();
        }
        let repo = SqliteRepository::open(&path).unwrap();
        let stamp = repo.advance_live_stamp("odpt.Railway:Toei.Paper", None, 4_000).await.unwrap();
        assert_eq!(stamp, LiveStamp { generated_at_ms: 5_001, seq: 2 });
        assert_eq!(repo.station("aoba-north").await.unwrap().unwrap(), station("aoba-north"));
        let next = repo.append_audit(audit("publish.succeeded", Some("aoba-north"))).await.unwrap();
        assert_eq!(next.seq, 2, "the chain continues from what is on disk");
        assert_eq!(first_broken_link(&repo.audit(&AuditFilter::default()).await.unwrap()), None);
        std::fs::remove_file(&path).unwrap();
    }

    #[tokio::test]
    async fn sqlite_audit_log_cannot_be_rewritten_and_the_gate_is_in_the_schema() {
        let repo = SqliteRepository::in_memory().unwrap();
        repo.upsert_station(&station("aoba-north")).await.unwrap();
        repo.append_audit(audit("publish.succeeded", Some("aoba-north"))).await.unwrap();
        for statement in ["UPDATE audit_log SET actor = 'someone-else'", "DELETE FROM audit_log"] {
            let error = repo.execute_raw(statement).unwrap_err();
            assert!(error.contains("append-only"), "{statement}: {error}");
        }
        assert_eq!(repo.audit(&AuditFilter::default()).await.unwrap().len(), 1);
        // Bypassing the application check, the CHECK constraint still refuses a failing alignment.
        let error = repo.execute_raw("INSERT INTO helmert_alignments VALUES ('aoba-north', 1, '[]', 0, 0, 1, 0, 1.4, 2.0, 0, 'rogue')").unwrap_err();
        assert!(error.contains("CHECK"), "{error}");
    }

    /// Every way SQL has of changing or removing a stored row is refused by
    /// the schema itself, whatever the application code above it does.
    #[tokio::test]
    async fn sqlite_audit_log_rejects_update_and_delete() {
        let repo = SqliteRepository::in_memory().unwrap();
        repo.upsert_station(&station("aoba-north")).await.unwrap();
        for action in ["publish.succeeded", "override.created", "override.cleared"] {
            repo.append_audit(audit(action, Some("aoba-north"))).await.unwrap();
        }
        let before = repo.audit(&AuditFilter::default()).await.unwrap();
        assert_eq!(before.len(), 3);

        let rewrites = [
            "UPDATE audit_log SET actor = 'someone-else' WHERE seq = 2",
            "UPDATE audit_log SET detail = '{}', hash = 'forged' WHERE seq = 3",
            "UPDATE OR REPLACE audit_log SET seq = 1 WHERE seq = 2",
            "DELETE FROM audit_log WHERE seq = 1",
            "DELETE FROM audit_log",
            // REPLACE deletes the conflicting row first; that delete has to hit the trigger too.
            "INSERT OR REPLACE INTO audit_log VALUES (2, 0, 'rogue', 'override.created', 'aoba-north', '{}', 'x', 'forged')",
            "REPLACE INTO audit_log SELECT seq, at, 'rogue', action, station_id, detail, prev_hash, hash FROM audit_log",
        ];
        for statement in rewrites {
            let error = repo.execute_raw(statement).unwrap_err();
            assert!(error.contains("append-only"), "{statement}: {error}");
            assert_eq!(repo.audit(&AuditFilter::default()).await.unwrap(), before, "{statement}");
        }
        assert_eq!(first_broken_link(&before), None);

        // Appending is still allowed, and continues the same chain.
        let next = repo.append_audit(audit("publish.succeeded", Some("aoba-north"))).await.unwrap();
        assert_eq!((next.seq, next.prev_hash.as_str()), (4, before[0].hash.as_str()));
        // Deleting the station does not take its audit trail with it.
        repo.execute_raw("DELETE FROM stations WHERE id = 'aoba-north'").unwrap();
        assert_eq!(repo.audit(&AuditFilter::default()).await.unwrap().len(), 4);
    }

    #[test]
    fn tampering_with_any_entry_breaks_the_chain() {
        let mut log = Vec::new();
        for action in ["publish.succeeded", "override.created", "override.cleared", "publish.succeeded"] {
            let entry = seal(log.last(), audit(action, Some("aoba-north")));
            log.push(entry);
        }
        assert_eq!(first_broken_link(&log), None);

        let mut edited = log.clone();
        edited[1].detail = json!({ "n": 2, "why": "テスト" });
        assert_eq!(first_broken_link(&edited), Some(2));
        let mut reattributed = log.clone();
        reattributed[2].actor = "someone-else".into();
        assert_eq!(first_broken_link(&reattributed), Some(3));
        let mut removed = log.clone();
        removed.remove(1);
        assert_eq!(first_broken_link(&removed), Some(2));
        let mut truncated_head = log.clone();
        truncated_head.remove(0);
        assert_eq!(first_broken_link(&truncated_head), Some(1));
    }

    /// `CREATE TABLE name (` … `);` → table → column names.
    fn tables(sql: &str) -> BTreeMap<String, BTreeSet<String>> {
        let mut tables = BTreeMap::new();
        let mut current: Option<String> = None;
        for line in sql.lines().map(str::trim) {
            if let Some(rest) = line.strip_prefix("CREATE TABLE ") {
                current = Some(rest.trim_start_matches("IF NOT EXISTS ").trim_end_matches('(').trim().to_owned());
            } else if line.starts_with(')') {
                current = None;
            } else if let Some(table) = &current {
                let word = line.split_whitespace().next().unwrap_or("");
                if !word.is_empty() && !word.starts_with("--") && !["CHECK", "PRIMARY", "FOREIGN", "UNIQUE", "CONSTRAINT"].contains(&word) {
                    tables.entry(table.clone()).or_insert_with(BTreeSet::new).insert(word.to_owned());
                }
            }
        }
        tables
    }

    #[test]
    fn sqlite_schema_mirrors_the_postgres_migrations() {
        let mut names: Vec<_> = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")).unwrap().map(|e| e.unwrap().path()).collect();
        names.sort();
        assert_eq!(names.len(), 10);
        let postgres_sql: String = names.iter().map(|path| std::fs::read_to_string(path).unwrap()).collect();
        let (postgres, sqlite) = (tables(&postgres_sql), tables(include_str!("sqlite_schema.sql")));
        assert_eq!(
            postgres.keys().collect::<Vec<_>>(),
            [
                "audit_log",
                "emergency_overrides",
                "helmert_alignments",
                "overlay_stamps",
                "publications",
                "published_directories",
                "release_stamp",
                "stations",
                "transit_calibrations",
                "transit_ledgers",
                "transit_owner",
                "transit_stamps",
                "upstream_snapshots"
            ]
        );
        assert_eq!(postgres, sqlite);
        // Both dialects make the audit log append-only in the schema itself.
        for (dialect, sql) in [("postgres", postgres_sql.as_str()), ("sqlite", include_str!("sqlite_schema.sql"))] {
            for trigger in ["BEFORE UPDATE ON audit_log", "BEFORE DELETE ON audit_log"] {
                assert!(sql.contains(trigger), "{dialect} is missing `{trigger}`");
            }
        }
        // The credentials that must stay out of the database really are out of it.
        let all_columns: Vec<&String> = postgres.values().flatten().collect();
        for forbidden in ["api_user_id", "base_url", "token", "secret", "signing_key"] {
            assert!(all_columns.iter().all(|column| !column.contains(forbidden)), "a column named like {forbidden}");
        }
    }
}
