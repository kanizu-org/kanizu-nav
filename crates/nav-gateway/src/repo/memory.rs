//! The repository held in process memory. Loses everything on exit; that is
//! what tests want, and what a demo can live with.

use std::collections::BTreeMap;
use std::sync::Mutex;

use async_trait::async_trait;

use super::{check_gate, seal, NewAlignment, RepoResult, Repository};
use crate::clock::UnixMillis;
use crate::model::{AuditEntry, AuditFilter, EmergencyOverride, NewAudit, OverlayStamp, Publication, SavedAlignment, Station};
use crate::upstream::UpstreamSnapshot;

#[derive(Debug, Default)]
struct State {
    stations: BTreeMap<String, Station>,
    alignments: BTreeMap<String, Vec<SavedAlignment>>,
    overrides: Vec<EmergencyOverride>,
    snapshots: BTreeMap<String, UpstreamSnapshot>,
    publications: BTreeMap<String, Vec<Publication>>,
    overlay_stamps: BTreeMap<String, OverlayStamp>,
    audit: Vec<AuditEntry>,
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

    async fn record_publication(&self, publication: &Publication) -> RepoResult<()> {
        self.with(|s| s.publications.entry(publication.station_id.clone()).or_default().push(publication.clone()));
        Ok(())
    }

    async fn publication(&self, station_id: &str) -> RepoResult<Option<Publication>> {
        Ok(self.with(|s| {
            s.publications.get(station_id).and_then(|all| all.iter().max_by_key(|p| p.published_at_ms)).filter(|p| p.withdrawn_at_ms.is_none()).cloned()
        }))
    }

    async fn withdraw_publication(&self, station_id: &str, at_ms: UnixMillis) -> RepoResult<Option<Publication>> {
        Ok(self.with(|s| {
            let live = s.publications.get_mut(station_id)?.iter_mut().max_by_key(|p| p.published_at_ms).filter(|p| p.withdrawn_at_ms.is_none())?;
            live.withdrawn_at_ms = Some(at_ms);
            Some(live.clone())
        }))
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

    async fn append_audit(&self, entry: NewAudit) -> RepoResult<AuditEntry> {
        Ok(self.with(|s| {
            let sealed = seal(s.audit.last(), entry);
            s.audit.push(sealed.clone());
            sealed
        }))
    }

    async fn audit(&self, filter: &AuditFilter) -> RepoResult<Vec<AuditEntry>> {
        Ok(self.with(|s| s.audit.iter().rev().filter(|entry| filter.matches(entry)).take(filter.limit.unwrap_or(usize::MAX)).cloned().collect()))
    }
}
