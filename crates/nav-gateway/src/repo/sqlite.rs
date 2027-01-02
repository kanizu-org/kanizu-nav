//! The repository on an embedded SQLite database: real SQL, real
//! constraints, no server. The schema mirrors the PostgreSQL migrations
//! table for table.
//!
//! Calls are short and never held across an `.await`, so a plain mutex
//! around one connection is enough here; the PostgreSQL implementation is
//! where a pool belongs.

use std::path::Path;
use std::sync::Mutex;

use async_trait::async_trait;
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction, TransactionBehavior};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

use super::{check_gate, check_newest, seal, NewAlignment, RepoError, RepoResult, Repository};
use crate::clock::UnixMillis;
use crate::helmert::HelmertParams;
use crate::model::{
    AuditEntry, AuditFilter, CalibrationId, CalibrationStatus, EmergencyOverride, L10n, LiveStamp, NewAudit, OverlayStamp, OverrideKind, Publication,
    SavedAlignment, SavedCalibration, Station, StationRevision,
};
use crate::transit::ledger::{RailLedger, RailOwner};
use crate::upstream::UpstreamSnapshot;

const SCHEMA: &str = include_str!("sqlite_schema.sql");

impl From<rusqlite::Error> for RepoError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Backend(error.to_string())
    }
}

impl From<serde_json::Error> for RepoError {
    fn from(error: serde_json::Error) -> Self {
        Self::Backend(format!("stored JSON is not readable: {error}"))
    }
}

fn to_json<T: Serialize>(value: &T) -> RepoResult<String> {
    Ok(serde_json::to_string(value)?)
}

/// Reads a JSON text column. A row this crate wrote always parses; one that
/// does not is reported as a conversion failure of that column.
fn json_column<T: DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<T> {
    let text: String = row.get(index)?;
    serde_json::from_str(&text).map_err(|error| rusqlite::Error::FromSqlConversionFailure(index, rusqlite::types::Type::Text, Box::new(error)))
}

pub struct SqliteRepository {
    connection: Mutex<Connection>,
}

impl SqliteRepository {
    pub fn open(path: impl AsRef<Path>) -> RepoResult<Self> {
        Self::prepare(Connection::open(path)?)
    }

    pub fn in_memory() -> RepoResult<Self> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(connection: Connection) -> RepoResult<Self> {
        connection.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")?;
        connection.execute_batch(SCHEMA)?;
        Ok(Self { connection: Mutex::new(connection) })
    }

    fn with<T>(&self, f: impl FnOnce(&mut Connection) -> RepoResult<T>) -> RepoResult<T> {
        f(&mut self.connection.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
    }

    /// Runs arbitrary SQL, to show that the schema defends itself.
    #[cfg(test)]
    pub(crate) fn execute_raw(&self, sql: &str) -> Result<(), String> {
        self.with(|c| Ok(c.execute_batch(sql)?)).map_err(|error| error.to_string())
    }
}

fn last_publication(c: &Connection, station_id: &str) -> RepoResult<Option<Publication>> {
    Ok(c.query_row("SELECT report FROM publications WHERE station_id = ?1 ORDER BY published_at DESC LIMIT 1", [station_id], |row| json_column(row, 0))
        .optional()?)
}

/// SQLite integers are signed. A seq that does not fit is on no row, and neither is -1.
fn stored_seq(id: &CalibrationId) -> i64 {
    i64::try_from(id.calibration_seq).unwrap_or(-1)
}

fn calibration(c: &Connection, id: &CalibrationId) -> RepoResult<Option<SavedCalibration>> {
    Ok(c.query_row(
        &format!("SELECT {CALIBRATION_COLUMNS} FROM transit_calibrations WHERE station_id = ?1 AND package_sha256 = ?2 AND calibration_seq = ?3"),
        params![id.station_id, id.package_sha256, stored_seq(id)],
        calibration_of,
    )
    .optional()?)
}

fn add_calibration(c: &Connection, calibration: &SavedCalibration) -> RepoResult<()> {
    let id = &calibration.id;
    c.execute(
        &format!("INSERT INTO transit_calibrations ({CALIBRATION_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)"),
        params![
            id.station_id,
            id.package_sha256,
            stored_seq(id),
            calibration.status.as_str(),
            calibration.document,
            calibration.uploaded_at_ms,
            calibration.uploaded_by,
            calibration.published_at_ms,
            calibration.published_by,
            calibration.withdrawn_at_ms,
            calibration.withdrawn_by
        ],
    )?;
    Ok(())
}

/// None of the package's calibrations before `id` can be published any more.
fn supersede_before(c: &Connection, id: &CalibrationId) -> RepoResult<()> {
    c.execute(
        "UPDATE transit_calibrations SET status = 'superseded' WHERE station_id = ?1 AND package_sha256 = ?2 AND calibration_seq < ?3",
        params![id.station_id, id.package_sha256, stored_seq(id)],
    )?;
    Ok(())
}

/// Stores the status and the release stamps of `calibration`.
fn update_calibration(c: &Connection, calibration: &SavedCalibration) -> RepoResult<()> {
    c.execute(
        "UPDATE transit_calibrations SET status = ?4, published_at = ?5, published_by = ?6, withdrawn_at = ?7, withdrawn_by = ?8
         WHERE station_id = ?1 AND package_sha256 = ?2 AND calibration_seq = ?3",
        params![
            calibration.id.station_id,
            calibration.id.package_sha256,
            stored_seq(&calibration.id),
            calibration.status.as_str(),
            calibration.published_at_ms,
            calibration.published_by,
            calibration.withdrawn_at_ms,
            calibration.withdrawn_by
        ],
    )?;
    Ok(())
}

fn rail_owner(c: &Connection) -> RepoResult<Option<RailOwner>> {
    let owner = |row: &Row<'_>| Ok(RailOwner { epoch: row.get::<_, i64>(0)?.max(0) as u64, feed: json_column(row, 1)? });
    Ok(c.query_row("SELECT epoch, feed FROM transit_owner", [], owner).optional()?)
}

fn rail_ledger(c: &Connection, railway: &str) -> RepoResult<Option<RailLedger>> {
    Ok(c.query_row("SELECT ledger FROM transit_ledgers WHERE railway = ?1", [railway], |row| json_column(row, 0)).optional()?)
}

/// Appends to the audit log. Reading the tail and inserting in one
/// transaction keeps the chain linear.
fn append_audit(tx: &Transaction<'_>, entry: NewAudit) -> RepoResult<AuditEntry> {
    let last = tx.query_row(&format!("SELECT {AUDIT_COLUMNS} FROM audit_log ORDER BY seq DESC LIMIT 1"), [], audit_of).optional()?;
    let sealed = seal(last.as_ref(), entry);
    tx.execute(
        &format!("INSERT INTO audit_log ({AUDIT_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)"),
        params![sealed.seq as i64, sealed.at_ms, sealed.actor, sealed.action, sealed.station_id, sealed.detail.to_string(), sealed.prev_hash, sealed.hash],
    )?;
    Ok(sealed)
}

fn station_of(row: &Row<'_>) -> rusqlite::Result<Station> {
    let package: Option<String> = row.get(5)?;
    Ok(Station {
        id: row.get(0)?,
        name: L10n { ja: row.get(1)?, en: row.get(2)? },
        floor_map: json_column(row, 3)?,
        fare_zone_map: json_column(row, 4)?,
        package: package.and_then(|text| serde_json::from_str(&text).ok()),
        created_at_ms: row.get(6)?,
        updated_at_ms: row.get(7)?,
    })
}

fn alignment_of(row: &Row<'_>) -> rusqlite::Result<SavedAlignment> {
    Ok(SavedAlignment {
        station_id: row.get(0)?,
        version: row.get(1)?,
        control_points: json_column(row, 2)?,
        params: HelmertParams { tx_m: row.get(3)?, ty_m: row.get(4)?, scale: row.get(5)?, rotation_rad: row.get(6)? },
        rms_m: row.get(7)?,
        max_residual_m: row.get(8)?,
        saved_at_ms: row.get(9)?,
        saved_by: row.get(10)?,
    })
}

/// The column `emergency_overrides.payload`: the override's kind-specific
/// fields, without the `kind` tag and target id that have columns of their own.
fn override_payload(kind: &OverrideKind) -> RepoResult<(String, &'static str, String)> {
    let (name, target_key) = match kind {
        OverrideKind::Outage { .. } => ("outage", "asset_id"),
        OverrideKind::Direction { .. } => ("direction", "asset_id"),
        OverrideKind::Congestion { .. } => ("congestion", "level_id"),
    };
    let mut fields = serde_json::to_value(kind)?;
    if let Some(map) = fields.as_object_mut() {
        map.remove("kind");
        map.remove(target_key);
    }
    Ok((fields.to_string(), name, target_key.to_owned()))
}

fn override_of(row: &Row<'_>) -> rusqlite::Result<EmergencyOverride> {
    let (kind, target_id): (String, String) = (row.get(2)?, row.get(3)?);
    let mut fields: Value = json_column(row, 4)?;
    if let Some(map) = fields.as_object_mut() {
        map.insert(if kind == "congestion" { "level_id" } else { "asset_id" }.to_owned(), Value::String(target_id));
        map.insert("kind".to_owned(), Value::String(kind));
    }
    let kind = serde_json::from_value(fields).map_err(|error| rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(error)))?;
    Ok(EmergencyOverride {
        id: row.get(0)?,
        station_id: row.get(1)?,
        kind,
        reason: row.get(5)?,
        actor: row.get(6)?,
        created_at_ms: row.get(7)?,
        expires_at_ms: row.get(8)?,
        cleared_at_ms: row.get(9)?,
        cleared_by: row.get(10)?,
    })
}

fn calibration_of(row: &Row<'_>) -> rusqlite::Result<SavedCalibration> {
    let status: String = row.get(3)?;
    let status = serde_json::from_value(Value::String(status))
        .map_err(|error| rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, Box::new(error)))?;
    Ok(SavedCalibration {
        id: CalibrationId { station_id: row.get(0)?, package_sha256: row.get(1)?, calibration_seq: row.get::<_, i64>(2)?.max(0) as u64 },
        status,
        document: row.get(4)?,
        uploaded_at_ms: row.get(5)?,
        uploaded_by: row.get(6)?,
        published_at_ms: row.get(7)?,
        published_by: row.get(8)?,
        withdrawn_at_ms: row.get(9)?,
        withdrawn_by: row.get(10)?,
    })
}

fn audit_of(row: &Row<'_>) -> rusqlite::Result<AuditEntry> {
    Ok(AuditEntry {
        // SQLite integers are signed; `seq` starts at 1 and only grows.
        seq: row.get::<_, i64>(0)? as u64,
        at_ms: row.get(1)?,
        actor: row.get(2)?,
        action: row.get(3)?,
        station_id: row.get(4)?,
        detail: json_column(row, 5)?,
        prev_hash: row.get(6)?,
        hash: row.get(7)?,
    })
}

const OVERRIDE_COLUMNS: &str = "id, station_id, kind, target_id, payload, reason, actor, created_at, expires_at, cleared_at, cleared_by";
const CALIBRATION_COLUMNS: &str =
    "station_id, package_sha256, calibration_seq, status, document, uploaded_at, uploaded_by, published_at, published_by, withdrawn_at, withdrawn_by";
const AUDIT_COLUMNS: &str = "seq, at, actor, action, station_id, detail, prev_hash, hash";

#[async_trait]
impl Repository for SqliteRepository {
    async fn upsert_station(&self, station: &Station) -> RepoResult<()> {
        let package = station.package.as_ref().map(to_json).transpose()?;
        self.with(|c| {
            c.execute(
                "INSERT INTO stations (id, name_ja, name_en, floor_map, fare_zone_map, package, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT (id) DO UPDATE SET name_ja = ?2, name_en = ?3, floor_map = ?4, fare_zone_map = ?5, package = ?6, updated_at = ?8",
                params![
                    station.id,
                    station.name.ja,
                    station.name.en,
                    to_json(&station.floor_map)?,
                    to_json(&station.fare_zone_map)?,
                    package,
                    station.created_at_ms,
                    station.updated_at_ms
                ],
            )?;
            Ok(())
        })
    }

    async fn station(&self, id: &str) -> RepoResult<Option<Station>> {
        self.with(|c| {
            Ok(c.query_row(
                "SELECT id, name_ja, name_en, floor_map, fare_zone_map, package, created_at, updated_at FROM stations WHERE id = ?1",
                [id],
                station_of,
            )
            .optional()?)
        })
    }

    async fn stations(&self) -> RepoResult<Vec<Station>> {
        self.with(|c| {
            let mut statement =
                c.prepare("SELECT id, name_ja, name_en, floor_map, fare_zone_map, package, created_at, updated_at FROM stations ORDER BY id")?;
            let rows = statement.query_map([], station_of)?.collect::<rusqlite::Result<_>>()?;
            Ok(rows)
        })
    }

    async fn save_alignment(&self, alignment: NewAlignment) -> RepoResult<SavedAlignment> {
        check_gate(&alignment)?;
        self.with(|c| {
            // One transaction: two concurrent saves cannot take the same version.
            let tx = c.transaction()?;
            let version: u32 = tx.query_row("SELECT COALESCE(MAX(version), 0) + 1 FROM helmert_alignments WHERE station_id = ?1", [&alignment.station_id], |row| row.get(0))?;
            tx.execute(
                "INSERT INTO helmert_alignments (station_id, version, control_points, tx_m, ty_m, scale, rotation_rad, rms_m, max_residual_m, saved_at, saved_by)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    alignment.station_id,
                    version,
                    to_json(&alignment.control_points)?,
                    alignment.params.tx_m,
                    alignment.params.ty_m,
                    alignment.params.scale,
                    alignment.params.rotation_rad,
                    alignment.rms_m,
                    alignment.max_residual_m,
                    alignment.saved_at_ms,
                    alignment.saved_by
                ],
            )?;
            tx.commit()?;
            Ok(SavedAlignment {
                station_id: alignment.station_id,
                version,
                control_points: alignment.control_points,
                params: alignment.params,
                rms_m: alignment.rms_m,
                max_residual_m: alignment.max_residual_m,
                saved_at_ms: alignment.saved_at_ms,
                saved_by: alignment.saved_by,
            })
        })
    }

    async fn alignment(&self, station_id: &str) -> RepoResult<Option<SavedAlignment>> {
        self.with(|c| {
            Ok(c.query_row(
                "SELECT station_id, version, control_points, tx_m, ty_m, scale, rotation_rad, rms_m, max_residual_m, saved_at, saved_by
                 FROM helmert_alignments WHERE station_id = ?1 ORDER BY version DESC LIMIT 1",
                [station_id],
                alignment_of,
            )
            .optional()?)
        })
    }

    async fn insert_override(&self, ovr: &EmergencyOverride) -> RepoResult<()> {
        let (payload, kind, _) = override_payload(&ovr.kind)?;
        self.with(|c| {
            c.execute(
                &format!("INSERT INTO emergency_overrides ({OVERRIDE_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)"),
                params![
                    ovr.id,
                    ovr.station_id,
                    kind,
                    ovr.kind.target(),
                    payload,
                    ovr.reason,
                    ovr.actor,
                    ovr.created_at_ms,
                    ovr.expires_at_ms,
                    ovr.cleared_at_ms,
                    ovr.cleared_by
                ],
            )?;
            Ok(())
        })
    }

    async fn clear_override(&self, station_id: &str, id: &str, at_ms: UnixMillis, by: &str) -> RepoResult<Option<EmergencyOverride>> {
        self.with(|c| {
            let changed = c.execute(
                "UPDATE emergency_overrides SET cleared_at = ?1, cleared_by = ?2 WHERE id = ?3 AND station_id = ?4 AND cleared_at IS NULL",
                params![at_ms, by, id, station_id],
            )?;
            if changed == 0 {
                return Ok(None);
            }
            Ok(c.query_row(&format!("SELECT {OVERRIDE_COLUMNS} FROM emergency_overrides WHERE id = ?1"), [id], override_of).optional()?)
        })
    }

    async fn overrides(&self, station_id: &str) -> RepoResult<Vec<EmergencyOverride>> {
        self.with(|c| {
            let mut statement =
                c.prepare(&format!("SELECT {OVERRIDE_COLUMNS} FROM emergency_overrides WHERE station_id = ?1 ORDER BY created_at DESC, id DESC"))?;
            let rows = statement.query_map([station_id], override_of)?.collect::<rusqlite::Result<_>>()?;
            Ok(rows)
        })
    }

    async fn put_upstream_snapshot(&self, station_id: &str, snapshot: &UpstreamSnapshot) -> RepoResult<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO upstream_snapshots (station_id, provider, fetched_at, operations_at, data) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (station_id) DO UPDATE SET provider = ?2, fetched_at = ?3, operations_at = ?4, data = ?5",
                params![station_id, snapshot.provider, snapshot.fetched_at_ms, snapshot.operations_at_ms, to_json(&snapshot.data)?],
            )?;
            Ok(())
        })
    }

    async fn upstream_snapshot(&self, station_id: &str) -> RepoResult<Option<UpstreamSnapshot>> {
        self.with(|c| {
            Ok(c.query_row("SELECT provider, fetched_at, operations_at, data FROM upstream_snapshots WHERE station_id = ?1", [station_id], |row| {
                Ok(UpstreamSnapshot { provider: row.get(0)?, fetched_at_ms: row.get(1)?, operations_at_ms: row.get(2)?, data: json_column(row, 3)? })
            })
            .optional()?)
        })
    }

    async fn reserve_release_time(&self, at_least_ms: UnixMillis) -> RepoResult<UnixMillis> {
        self.with(|c| {
            let tx = c.transaction()?;
            let last_ms: Option<UnixMillis> = tx.query_row(
                "SELECT MAX(at) FROM (SELECT last_generated_at AS at FROM release_stamp UNION ALL SELECT published_at FROM publications)",
                [],
                |row| row.get(0),
            )?;
            let next_ms = last_ms.map_or(at_least_ms, |last_ms| at_least_ms.max(last_ms + 1));
            tx.execute("INSERT INTO release_stamp (id, last_generated_at) VALUES (1, ?1) ON CONFLICT (id) DO UPDATE SET last_generated_at = ?1", [next_ms])?;
            tx.commit()?;
            Ok(next_ms)
        })
    }

    async fn record_publication(&self, publication: &Publication, directory: &str, entry: NewAudit) -> RepoResult<()> {
        self.with(|c| {
            let tx = c.transaction()?;
            check_newest(publication, tx.query_row("SELECT MAX(published_at) FROM publications WHERE station_id = ?1", [&publication.station_id], |row| row.get(0))?)?;
            tx.execute(
                "INSERT INTO publications (station_id, published_at, actor, package_sha256, alignment_version, alignment_rms_m, directory_sha256, report) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    publication.station_id,
                    publication.published_at_ms,
                    publication.actor,
                    publication.package_sha256,
                    publication.alignment_version,
                    publication.alignment_rms_m,
                    publication.directory_sha256,
                    to_json(publication)?
                ],
            )?;
            tx.execute(
                "INSERT INTO published_directories (station_id, body) VALUES (?1, ?2) ON CONFLICT (station_id) DO UPDATE SET body = ?2",
                params![publication.station_id, directory],
            )?;
            append_audit(&tx, entry)?;
            tx.commit()?;
            Ok(())
        })
    }

    async fn published_directory(&self, station_id: &str) -> RepoResult<Option<String>> {
        self.with(|c| Ok(c.query_row("SELECT body FROM published_directories WHERE station_id = ?1", [station_id], |row| row.get(0)).optional()?))
    }

    async fn last_publication(&self, station_id: &str) -> RepoResult<Option<Publication>> {
        self.with(|c| last_publication(c, station_id))
    }

    async fn station_revisions(&self, station_id: &str) -> RepoResult<Vec<StationRevision>> {
        self.with(|c| {
            let of = |member: &str| format!("SELECT json_extract(report, '$.{member}') AS revision FROM publications WHERE station_id = ?1");
            let sql = format!("SELECT revision FROM ({} UNION ALL {}) WHERE revision IS NOT NULL", of("revision"), of("withdrawal"));
            let mut statement = c.prepare(&sql)?;
            let rows = statement.query_map([station_id], |row| json_column(row, 0))?.collect::<rusqlite::Result<_>>()?;
            Ok(rows)
        })
    }

    async fn withdraw_publication(&self, station_id: &str, at_ms: UnixMillis, revision: StationRevision, entry: NewAudit) -> RepoResult<Option<Publication>> {
        self.with(|c| {
            let tx = c.transaction()?;
            let Some(mut live) = last_publication(&tx, station_id)?.filter(|last| last.withdrawn_at_ms.is_none()) else { return Ok(None) };
            live.withdrawn_at_ms = Some(at_ms);
            live.withdrawal = Some(revision);
            tx.execute(
                "UPDATE publications SET report = ?3 WHERE station_id = ?1 AND published_at = ?2",
                params![station_id, live.published_at_ms, to_json(&live)?],
            )?;
            append_audit(&tx, entry)?;
            tx.commit()?;
            Ok(Some(live))
        })
    }

    async fn insert_calibration(&self, calibration: &SavedCalibration, entry: NewAudit) -> RepoResult<()> {
        let id = &calibration.id;
        self.with(|c| {
            // Immediate: no other gateway may write between the read and the write.
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let last_seq: Option<i64> = tx.query_row(
                "SELECT MAX(calibration_seq) FROM transit_calibrations WHERE station_id = ?1 AND package_sha256 = ?2",
                [&id.station_id, &id.package_sha256],
                |row| row.get(0),
            )?;
            if last_seq.is_some_and(|last_seq| stored_seq(id) <= last_seq) {
                return Err(RepoError::calibration_not_newest(id));
            }
            add_calibration(&tx, calibration)?;
            append_audit(&tx, entry)?;
            tx.commit()?;
            Ok(())
        })
    }

    async fn calibration(&self, id: &CalibrationId) -> RepoResult<Option<SavedCalibration>> {
        self.with(|c| calibration(c, id))
    }

    async fn calibrations(&self, station_id: &str) -> RepoResult<Vec<SavedCalibration>> {
        self.with(|c| {
            let mut statement = c.prepare(&format!(
                "SELECT {CALIBRATION_COLUMNS} FROM transit_calibrations WHERE station_id = ?1 ORDER BY uploaded_at DESC, calibration_seq DESC"
            ))?;
            let rows = statement.query_map([station_id], calibration_of)?.collect::<rusqlite::Result<_>>()?;
            Ok(rows)
        })
    }

    async fn released_calibrations(&self) -> RepoResult<Vec<SavedCalibration>> {
        self.with(|c| {
            let mut statement = c.prepare(&format!(
                "SELECT {CALIBRATION_COLUMNS} FROM transit_calibrations WHERE status IN ('published', 'withdrawn') ORDER BY station_id, package_sha256"
            ))?;
            let rows = statement.query_map([], calibration_of)?.collect::<rusqlite::Result<_>>()?;
            Ok(rows)
        })
    }

    async fn publish_calibration(&self, id: &CalibrationId, at_ms: UnixMillis, by: &str, entry: NewAudit) -> RepoResult<Option<SavedCalibration>> {
        self.with(|c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let Some(found) = calibration(&tx, id)? else { return Ok(None) };
            if found.status == CalibrationStatus::Superseded {
                return Err(RepoError::calibration_not_newest(id));
            }
            supersede_before(&tx, id)?;
            let published = found.published(at_ms, by);
            update_calibration(&tx, &published)?;
            append_audit(&tx, entry)?;
            tx.commit()?;
            Ok(Some(published))
        })
    }

    async fn withdraw_calibration(&self, id: &CalibrationId, at_ms: UnixMillis, by: &str, entry: NewAudit) -> RepoResult<Option<SavedCalibration>> {
        self.with(|c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let Some(live) = calibration(&tx, id)?.filter(|found| found.status == CalibrationStatus::Published) else { return Ok(None) };
            let withdrawn = live.withdrawn(at_ms, by);
            update_calibration(&tx, &withdrawn)?;
            append_audit(&tx, entry)?;
            tx.commit()?;
            Ok(Some(withdrawn))
        })
    }

    async fn restore_calibration(&self, calibration: &SavedCalibration, entry: NewAudit) -> RepoResult<()> {
        let id = &calibration.id;
        self.with(|c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            supersede_before(&tx, id)?;
            tx.execute(
                "DELETE FROM transit_calibrations WHERE station_id = ?1 AND package_sha256 = ?2 AND calibration_seq = ?3",
                params![id.station_id, id.package_sha256, stored_seq(id)],
            )?;
            add_calibration(&tx, calibration)?;
            append_audit(&tx, entry)?;
            tx.commit()?;
            Ok(())
        })
    }

    async fn put_overlay_stamp(&self, station_id: &str, stamp: OverlayStamp) -> RepoResult<()> {
        let seq = i64::try_from(stamp.seq).map_err(|_| RepoError::Backend(format!("overlay_seq {} out of range", stamp.seq)))?;
        self.with(|c| {
            c.execute(
                "INSERT INTO overlay_stamps (station_id, last_generated_at, last_overlay_seq) VALUES (?1, ?2, ?3)
                 ON CONFLICT (station_id) DO UPDATE SET
                     last_generated_at = MAX(last_generated_at, excluded.last_generated_at),
                     last_overlay_seq  = MAX(last_overlay_seq, excluded.last_overlay_seq)",
                params![station_id, stamp.generated_at_ms, seq],
            )?;
            Ok(())
        })
    }

    async fn overlay_stamp(&self, station_id: &str) -> RepoResult<Option<OverlayStamp>> {
        self.with(|c| {
            Ok(c.query_row("SELECT last_generated_at, last_overlay_seq FROM overlay_stamps WHERE station_id = ?1", [station_id], |row| {
                Ok(OverlayStamp { generated_at_ms: row.get(0)?, seq: row.get::<_, i64>(1)?.max(0) as u64 })
            })
            .optional()?)
        })
    }

    async fn advance_live_stamp(&self, railway: &str, published: Option<LiveStamp>, now_ms: UnixMillis) -> RepoResult<LiveStamp> {
        let least = LiveStamp::next(published, now_ms);
        let seq = i64::try_from(least.seq).map_err(|_| RepoError::Backend(format!("live_seq {} out of range", least.seq)))?;
        self.with(|c| {
            // One statement: two gateways on one database cannot take the same number.
            Ok(c.query_row(
                "INSERT INTO transit_stamps (railway, last_live_seq, last_generated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT (railway) DO UPDATE SET
                     last_live_seq     = MAX(last_live_seq + 1, excluded.last_live_seq),
                     last_generated_at = MAX(last_generated_at + 1, excluded.last_generated_at)
                 RETURNING last_generated_at, last_live_seq",
                params![railway, seq, least.generated_at_ms],
                |row| Ok(LiveStamp { generated_at_ms: row.get(0)?, seq: row.get::<_, i64>(1)?.max(0) as u64 }),
            )?)
        })
    }

    async fn rail_owner(&self) -> RepoResult<Option<RailOwner>> {
        self.with(|c| rail_owner(c))
    }

    async fn replace_rail_owner(&self, last: Option<&RailOwner>, next: &RailOwner) -> RepoResult<bool> {
        let epoch = i64::try_from(next.epoch).map_err(|_| RepoError::Backend(format!("epoch {} out of range", next.epoch)))?;
        self.with(|c| {
            // Immediate: no other gateway may write between the read and the write.
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if rail_owner(&tx)?.as_ref() != last {
                return Ok(false);
            }
            tx.execute(
                "INSERT INTO transit_owner (id, epoch, feed) VALUES (1, ?1, ?2) ON CONFLICT (id) DO UPDATE SET epoch = ?1, feed = ?2",
                params![epoch, to_json(&next.feed)?],
            )?;
            tx.commit()?;
            Ok(true)
        })
    }

    async fn rail_ledger(&self, railway: &str) -> RepoResult<Option<RailLedger>> {
        self.with(|c| rail_ledger(c, railway))
    }

    async fn replace_rail_ledger(&self, railway: &str, last: Option<&RailLedger>, next: &RailLedger) -> RepoResult<bool> {
        self.with(|c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if rail_ledger(&tx, railway)?.as_ref() != last {
                return Ok(false);
            }
            tx.execute(
                "INSERT INTO transit_ledgers (railway, ledger) VALUES (?1, ?2) ON CONFLICT (railway) DO UPDATE SET ledger = ?2",
                params![railway, to_json(next)?],
            )?;
            tx.commit()?;
            Ok(true)
        })
    }

    async fn append_audit(&self, entry: NewAudit) -> RepoResult<AuditEntry> {
        self.with(|c| {
            let tx = c.transaction()?;
            let sealed = append_audit(&tx, entry)?;
            tx.commit()?;
            Ok(sealed)
        })
    }

    async fn audit(&self, filter: &AuditFilter) -> RepoResult<Vec<AuditEntry>> {
        self.with(|c| {
            let mut statement = c.prepare(&format!(
                "SELECT {AUDIT_COLUMNS} FROM audit_log
                 WHERE (?1 IS NULL OR station_id = ?1) AND (?2 IS NULL OR action = ?2 OR action LIKE ?2 || '.%') AND (?3 IS NULL OR actor = ?3) AND (?4 IS NULL OR seq < ?4)
                 ORDER BY seq DESC LIMIT ?5"
            ))?;
            let limit = filter.limit.map_or(-1, |limit| limit as i64);
            let rows = statement.query_map(params![filter.station_id, filter.action, filter.actor, filter.before_seq.map(|seq| seq as i64), limit], audit_of)?.collect::<rusqlite::Result<_>>()?;
            Ok(rows)
        })
    }
}
