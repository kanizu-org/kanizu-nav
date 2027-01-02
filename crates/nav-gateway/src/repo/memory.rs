//! The repository held in process memory. Loses everything on exit; that is
//! what tests want, and what a demo can live with.

use std::collections::BTreeMap;
use std::sync::Mutex;

use async_trait::async_trait;

use super::{check_gate, check_newest, seal, NewAlignment, RepoError, RepoResult, Repository};
use crate::clock::UnixMillis;
use crate::model::{
    AuditEntry, AuditFilter, CalibrationId, CalibrationStatus, EmergencyOverride, LiveStamp, NewAudit, OverlayStamp, Publication, SavedAlignment,
    SavedCalibration, Station, StationRevision,
};
use crate::transit::ledger::{RailLedger, RailOwner};
use crate::upstream::UpstreamSnapshot;

#[derive(Debug, Default)]
struct State {
    stations: BTreeMap<String, Station>,
    alignments: BTreeMap<String, Vec<SavedAlignment>>,
    overrides: Vec<EmergencyOverride>,
    snapshots: BTreeMap<String, UpstreamSnapshot>,
    /// Oldest first, per station.
    publications: BTreeMap<String, Vec<Publication>>,
    directories: BTreeMap<String, String>,
    last_release_ms: Option<UnixMillis>,
    /// In the order they were uploaded.
    calibrations: Vec<SavedCalibration>,
    overlay_stamps: BTreeMap<String, OverlayStamp>,
    live_stamps: BTreeMap<String, LiveStamp>,
    rail_owner: Option<RailOwner>,
    rail_ledgers: BTreeMap<String, RailLedger>,
    audit: Vec<AuditEntry>,
}

impl State {
    fn append_audit(&mut self, entry: NewAudit) -> AuditEntry {
        let sealed = seal(self.audit.last(), entry);
        self.audit.push(sealed.clone());
        sealed
    }
}

#[derive(Debug, Default)]
pub struct MemoryRepository {
    state: Mutex<State>,
}

impl MemoryRepository {
    pub fn new() -> Self {
        Self::default()
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
    }
}

#[async_trait]
impl Repository for MemoryRepository {
    async fn upsert_station(&self, station: &Station) -> RepoResult<()> {
        self.with(|s| s.stations.insert(station.id.clone(), station.clone()));
        Ok(())
    }

    async fn station(&self, id: &str) -> RepoResult<Option<Station>> {
        Ok(self.with(|s| s.stations.get(id).cloned()))
    }

    async fn stations(&self) -> RepoResult<Vec<Station>> {
        Ok(self.with(|s| s.stations.values().cloned().collect()))
    }

    async fn save_alignment(&self, alignment: NewAlignment) -> RepoResult<SavedAlignment> {
        check_gate(&alignment)?;
        Ok(self.with(|s| {
            let versions = s.alignments.entry(alignment.station_id.clone()).or_default();
            let saved = SavedAlignment {
                station_id: alignment.station_id,
                version: versions.len() as u32 + 1,
                control_points: alignment.control_points,
                params: alignment.params,
                rms_m: alignment.rms_m,
                max_residual_m: alignment.max_residual_m,
                saved_at_ms: alignment.saved_at_ms,
                saved_by: alignment.saved_by,
            };
            versions.push(saved.clone());
            saved
        }))
    }

    async fn alignment(&self, station_id: &str) -> RepoResult<Option<SavedAlignment>> {
        Ok(self.with(|s| s.alignments.get(station_id).and_then(|versions| versions.last().cloned())))
    }

    async fn insert_override(&self, ovr: &EmergencyOverride) -> RepoResult<()> {
        self.with(|s| s.overrides.push(ovr.clone()));
        Ok(())
    }

    async fn clear_override(&self, station_id: &str, id: &str, at_ms: UnixMillis, by: &str) -> RepoResult<Option<EmergencyOverride>> {
        Ok(self.with(|s| {
            let ovr = s.overrides.iter_mut().find(|o| o.id == id && o.station_id == station_id && o.cleared_at_ms.is_none())?;
            ovr.cleared_at_ms = Some(at_ms);
            ovr.cleared_by = Some(by.to_owned());
            Some(ovr.clone())
        }))
    }

    async fn overrides(&self, station_id: &str) -> RepoResult<Vec<EmergencyOverride>> {
        Ok(self.with(|s| {
            let mut found: Vec<EmergencyOverride> = s.overrides.iter().filter(|o| o.station_id == station_id).cloned().collect();
            found.sort_by(|a, b| b.created_at_ms.cmp(&a.created_at_ms).then_with(|| b.id.cmp(&a.id)));
            found
        }))
    }

    async fn put_upstream_snapshot(&self, station_id: &str, snapshot: &UpstreamSnapshot) -> RepoResult<()> {
        self.with(|s| s.snapshots.insert(station_id.to_owned(), snapshot.clone()));
        Ok(())
    }

    async fn upstream_snapshot(&self, station_id: &str) -> RepoResult<Option<UpstreamSnapshot>> {
        Ok(self.with(|s| s.snapshots.get(station_id).cloned()))
    }

    async fn reserve_release_time(&self, at_least_ms: UnixMillis) -> RepoResult<UnixMillis> {
        Ok(self.with(|s| {
            let published = s.publications.values().flatten().map(|p| p.published_at_ms);
            let last_ms = published.chain(s.last_release_ms).max();
            let next_ms = last_ms.map_or(at_least_ms, |last_ms| at_least_ms.max(last_ms + 1));
            s.last_release_ms = Some(next_ms);
            next_ms
        }))
    }

    async fn record_publication(&self, publication: &Publication, directory: &str, entry: NewAudit) -> RepoResult<()> {
        self.with(|s| {
            let all = s.publications.entry(publication.station_id.clone()).or_default();
            check_newest(publication, all.last().map(|p| p.published_at_ms))?;
            all.push(publication.clone());
            s.directories.insert(publication.station_id.clone(), directory.to_owned());
            s.append_audit(entry);
            Ok(())
        })
    }

    async fn published_directory(&self, station_id: &str) -> RepoResult<Option<String>> {
        Ok(self.with(|s| s.directories.get(station_id).cloned()))
    }

    async fn last_publication(&self, station_id: &str) -> RepoResult<Option<Publication>> {
        Ok(self.with(|s| s.publications.get(station_id)?.last().cloned()))
    }

    async fn station_revisions(&self, station_id: &str) -> RepoResult<Vec<StationRevision>> {
        Ok(self.with(|s| s.publications.get(station_id).into_iter().flatten().flat_map(|p| [&p.revision, &p.withdrawal]).flatten().cloned().collect()))
    }

    async fn withdraw_publication(&self, station_id: &str, at_ms: UnixMillis, revision: StationRevision, entry: NewAudit) -> RepoResult<Option<Publication>> {
        Ok(self.with(|s| {
            let live = s.publications.get_mut(station_id)?.last_mut().filter(|p| p.withdrawn_at_ms.is_none())?;
            live.withdrawn_at_ms = Some(at_ms);
            live.withdrawal = Some(revision);
            let withdrawn = live.clone();
            s.append_audit(entry);
            Some(withdrawn)
        }))
    }

    async fn insert_calibration(&self, calibration: &SavedCalibration, entry: NewAudit) -> RepoResult<()> {
        self.with(|s| {
            if s.calibrations.iter().any(|c| c.id.same_package(&calibration.id) && c.id.calibration_seq >= calibration.id.calibration_seq) {
                return Err(RepoError::calibration_not_newest(&calibration.id));
            }
            s.calibrations.push(calibration.clone());
            s.append_audit(entry);
            Ok(())
        })
    }

    async fn calibration(&self, id: &CalibrationId) -> RepoResult<Option<SavedCalibration>> {
        Ok(self.with(|s| s.calibrations.iter().find(|c| &c.id == id).cloned()))
    }

    async fn calibrations(&self, station_id: &str) -> RepoResult<Vec<SavedCalibration>> {
        Ok(self.with(|s| {
            let mut found: Vec<_> = s.calibrations.iter().filter(|c| c.id.station_id == station_id).cloned().collect();
            found.sort_by_key(|c| std::cmp::Reverse((c.uploaded_at_ms, c.id.calibration_seq)));
            found
        }))
    }

    async fn released_calibrations(&self) -> RepoResult<Vec<SavedCalibration>> {
        Ok(self.with(|s| {
            let released = |c: &&SavedCalibration| matches!(c.status, CalibrationStatus::Published | CalibrationStatus::Withdrawn);
            let mut found: Vec<_> = s.calibrations.iter().filter(released).cloned().collect();
            found.sort_by(|a, b| (&a.id.station_id, &a.id.package_sha256).cmp(&(&b.id.station_id, &b.id.package_sha256)));
            found
        }))
    }

    async fn publish_calibration(&self, id: &CalibrationId, at_ms: UnixMillis, by: &str, entry: NewAudit) -> RepoResult<Option<SavedCalibration>> {
        self.with(|s| {
            let Some(index) = s.calibrations.iter().position(|c| &c.id == id) else { return Ok(None) };
            if s.calibrations[index].status == CalibrationStatus::Superseded {
                return Err(RepoError::calibration_not_newest(id));
            }
            for earlier in s.calibrations.iter_mut().filter(|c| c.id.same_package(id) && c.id.calibration_seq < id.calibration_seq) {
                earlier.status = CalibrationStatus::Superseded;
            }
            let published = s.calibrations[index].clone().published(at_ms, by);
            s.calibrations[index] = published.clone();
            s.append_audit(entry);
            Ok(Some(published))
        })
    }

    async fn withdraw_calibration(&self, id: &CalibrationId, at_ms: UnixMillis, by: &str, entry: NewAudit) -> RepoResult<Option<SavedCalibration>> {
        Ok(self.with(|s| {
            let live = s.calibrations.iter_mut().find(|c| &c.id == id && c.status == CalibrationStatus::Published)?;
            *live = live.clone().withdrawn(at_ms, by);
            let withdrawn = live.clone();
            s.append_audit(entry);
            Some(withdrawn)
        }))
    }

    async fn restore_calibration(&self, calibration: &SavedCalibration, entry: NewAudit) -> RepoResult<()> {
        self.with(|s| {
            s.calibrations.retain(|c| c.id != calibration.id);
            for earlier in s.calibrations.iter_mut().filter(|c| c.id.same_package(&calibration.id) && c.id.calibration_seq < calibration.id.calibration_seq) {
                earlier.status = CalibrationStatus::Superseded;
            }
            s.calibrations.push(calibration.clone());
            s.append_audit(entry);
        });
        Ok(())
    }

    async fn put_overlay_stamp(&self, station_id: &str, stamp: OverlayStamp) -> RepoResult<()> {
        self.with(|s| {
            let latest = OverlayStamp::latest(s.overlay_stamps.get(station_id).copied(), Some(stamp)).unwrap_or(stamp);
            s.overlay_stamps.insert(station_id.to_owned(), latest);
        });
        Ok(())
    }

    async fn overlay_stamp(&self, station_id: &str) -> RepoResult<Option<OverlayStamp>> {
        Ok(self.with(|s| s.overlay_stamps.get(station_id).copied()))
    }

    async fn advance_live_stamp(&self, railway: &str, published: Option<LiveStamp>, now_ms: UnixMillis) -> RepoResult<LiveStamp> {
        Ok(self.with(|s| {
            let next = LiveStamp::next(LiveStamp::latest(s.live_stamps.get(railway).copied(), published), now_ms);
            s.live_stamps.insert(railway.to_owned(), next);
            next
        }))
    }

    async fn rail_owner(&self) -> RepoResult<Option<RailOwner>> {
        Ok(self.with(|s| s.rail_owner.clone()))
    }

    async fn replace_rail_owner(&self, last: Option<&RailOwner>, next: &RailOwner) -> RepoResult<bool> {
        Ok(self.with(|s| {
            let current = s.rail_owner.as_ref() == last;
            if current {
                s.rail_owner = Some(next.clone());
            }
            current
        }))
    }

    async fn rail_ledger(&self, railway: &str) -> RepoResult<Option<RailLedger>> {
        Ok(self.with(|s| s.rail_ledgers.get(railway).cloned()))
    }

    async fn replace_rail_ledger(&self, railway: &str, last: Option<&RailLedger>, next: &RailLedger) -> RepoResult<bool> {
        Ok(self.with(|s| {
            let current = s.rail_ledgers.get(railway) == last;
            if current {
                s.rail_ledgers.insert(railway.to_owned(), next.clone());
            }
            current
        }))
    }

    async fn append_audit(&self, entry: NewAudit) -> RepoResult<AuditEntry> {
        Ok(self.with(|s| s.append_audit(entry)))
    }

    async fn audit(&self, filter: &AuditFilter) -> RepoResult<Vec<AuditEntry>> {
        Ok(self.with(|s| s.audit.iter().rev().filter(|entry| filter.matches(entry)).take(filter.limit.unwrap_or(usize::MAX)).cloned().collect()))
    }
}
