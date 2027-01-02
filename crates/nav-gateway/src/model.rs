//! Domain types shared by the repository, the publish pipeline and the admin API.
//!
//! Nothing here carries an upstream credential or endpoint: those live only
//! in [`crate::config`] and never reach a serialisable type.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::clock::UnixMillis;
use crate::helmert::HelmertParams;
use crate::{hex, sha256_hex};

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct L10n {
    pub ja: String,
    pub en: String,
}

impl L10n {
    pub fn new(ja: impl Into<String>, en: impl Into<String>) -> Self {
        Self { ja: ja.into(), en: en.into() }
    }
}

/// Station ids appear in URLs and object-store keys: lowercase, digits and
/// hyphens only, so one can never name a path outside its own prefix.
pub fn is_valid_station_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    (1..=63).contains(&bytes.len()) && bytes[0].is_ascii_alphanumeric() && bytes.iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

/// The short name of a railway in public paths, made by the gateway: never an ODPT identifier.
pub fn is_valid_railway_slug(slug: &str) -> bool {
    is_valid_station_id(slug)
}

pub fn is_sha256_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The `(generated_at, overlay_seq)` of the last `overlay.json` published
/// for a station. Persisted so a restarted gateway continues the sequence
/// even when its snapshot store starts empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlayStamp {
    pub generated_at_ms: UnixMillis,
    pub seq: u64,
}

impl OverlayStamp {
    /// The stamp for the next overlay: `generated_at` strictly after the last
    /// one even when the clock stalls or steps back, `seq` one higher.
    pub fn next(last: Option<Self>, now_ms: UnixMillis) -> Self {
        match last {
            None => Self { generated_at_ms: now_ms, seq: 1 },
            Some(last) => Self { generated_at_ms: now_ms.max(last.generated_at_ms + 1), seq: last.seq + 1 },
        }
    }

    /// The later of two stamps, field by field: neither order may go backwards.
    pub fn latest(a: Option<Self>, b: Option<Self>) -> Option<Self> {
        match (a, b) {
            (Some(a), Some(b)) => Some(Self { generated_at_ms: a.generated_at_ms.max(b.generated_at_ms), seq: a.seq.max(b.seq) }),
            (a, b) => a.or(b),
        }
    }
}

/// The `(generated_at, live_seq)` of one railway's `transit-live.v1`, under the
/// same rule: neither ever goes backwards.
pub type LiveStamp = OverlayStamp;

/// The immutable `.knznav` package a station currently rolls out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackageRef {
    /// SHA-256 of the archive bytes; also its content-addressed file name.
    pub sha256: String,
    /// `manifest.content_hash`, when the package declares one.
    pub content_hash: Option<String>,
    pub size_bytes: u64,
    pub schema_version: String,
    pub generated_at: Option<String>,
    pub ingested_at_ms: UnixMillis,
    /// The [`StationRevision`] that clients had when it was uploaded, which it is meant to replace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
    /// `manifest.anchor` as `[lon, lat, elev_m]`.
    pub anchor: [f64; 3],
    /// `[west, south, east, north]` of the walking graph, degrees.
    pub bounds: [f64; 4],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Station {
    pub id: String,
    pub name: L10n,
    /// Upstream floor code → `manifest.floors[].level_id` (contract §2.3).
    #[serde(default)]
    pub floor_map: BTreeMap<String, String>,
    /// Upstream operator fare-flag (`"2"`, `"3"`) → the package's `fare_zone_id`.
    #[serde(default)]
    pub fare_zone_map: BTreeMap<String, String>,
    pub package: Option<PackageRef>,
    pub created_at_ms: UnixMillis,
    pub updated_at_ms: UnixMillis,
}

/// The same place seen by the upstream feed and by the canonical package.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ControlPoint {
    pub id: String,
    #[serde(default)]
    pub label: Option<String>,
    /// Upstream `EPSG:3857` metres.
    pub source_x: f64,
    pub source_y: f64,
    /// Canonical WGS84 degrees, read off the `.knznav` package.
    pub target_lon: f64,
    pub target_lat: f64,
    /// A disabled point is kept on record and left out of the solve.
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
}

fn enabled_by_default() -> bool {
    true
}

/// A Helmert alignment that passed the RMS gate and was saved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedAlignment {
    pub station_id: String,
    /// Starts at 1 and grows by one per save.
    pub version: u32,
    pub control_points: Vec<ControlPoint>,
    pub params: HelmertParams,
    pub rms_m: f64,
    pub max_residual_m: f64,
    pub saved_at_ms: UnixMillis,
    pub saved_by: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutageStatus {
    OutOfService,
    /// An explicit all-clear. The only status that unblocks an asset in `knz-core`.
    Operational,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowDirection {
    Forward,
    Reverse,
}

/// What an emergency override changes in `overlay.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OverrideKind {
    /// An elevator, escalator, staircase or fare gate, by `edges[].asset_id`.
    Outage { asset_id: String, status: OutageStatus },
    /// Running direction of a reversible escalator.
    Direction { asset_id: String, direction: FlowDirection },
    /// Crowding on one level: walking there costs `multiplier` times as much.
    Congestion { level_id: String, multiplier: f32 },
}

impl OverrideKind {
    /// The asset or level this override addresses.
    pub fn target(&self) -> &str {
        match self {
            Self::Outage { asset_id, .. } | Self::Direction { asset_id, .. } => asset_id,
            Self::Congestion { level_id, .. } => level_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EmergencyOverride {
    pub id: String,
    pub station_id: String,
    #[serde(flatten)]
    pub kind: OverrideKind,
    /// Shown to riders in `overlay.json`.
    pub reason: String,
    /// The authenticated operator, never a self-declared name.
    pub actor: String,
    pub created_at_ms: UnixMillis,
    pub expires_at_ms: UnixMillis,
    pub cleared_at_ms: Option<UnixMillis>,
    pub cleared_by: Option<String>,
}

impl EmergencyOverride {
    pub fn is_active(&self, now_ms: UnixMillis) -> bool {
        self.cleared_at_ms.is_none() && now_ms < self.expires_at_ms
    }
}

/// One row of the append-only audit log.
///
/// `hash` covers `prev_hash` and every other field, so editing or removing a
/// row breaks the chain from that row onward (see [`crate::repo::chain_hash`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditEntry {
    pub seq: u64,
    pub at_ms: UnixMillis,
    pub actor: String,
    /// Dotted verb: `publish.succeeded`, `override.created`, …
    pub action: String,
    pub station_id: Option<String>,
    pub detail: Value,
    pub prev_hash: String,
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewAudit {
    pub at_ms: UnixMillis,
    pub actor: String,
    pub action: String,
    pub station_id: Option<String>,
    pub detail: Value,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct AuditFilter {
    pub station_id: Option<String>,
    /// Matches `action` itself and anything under it: `override` matches `override.created`.
    pub action: Option<String>,
    pub actor: Option<String>,
    /// Only entries with a smaller `seq`; for paging backwards.
    pub before_seq: Option<u64>,
    pub limit: Option<usize>,
}

impl AuditFilter {
    pub fn matches(&self, entry: &AuditEntry) -> bool {
        self.station_id.as_ref().is_none_or(|id| entry.station_id.as_ref() == Some(id))
            && self.action.as_ref().is_none_or(|a| entry.action == *a || entry.action.strip_prefix(a.as_str()).is_some_and(|rest| rest.starts_with('.')))
            && self.actor.as_ref().is_none_or(|actor| entry.actor == *actor)
            && self.before_seq.is_none_or(|seq| entry.seq < seq)
    }
}

/// How one upstream record was placed in the canonical frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapAuditRow {
    pub entity_id: String,
    pub name: String,
    pub floor_code: String,
    pub level_id: Option<String>,
    /// The upstream fare flag as received, for the operator's eyes only.
    pub rflag: Option<i32>,
    /// Coordinate resolution the upstream record declared, metres.
    pub precision_m: Option<f64>,
    pub outcome: SnapOutcome,
    /// What the record snapped to, and how far it moved.
    pub target_id: Option<String>,
    pub distance_m: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapOutcome {
    /// Precise coordinates: the Helmert position stands.
    Helmert,
    /// Low precision: moved onto the nearest canonical target on its own floor.
    Snapped,
    /// Low precision, and no target on its floor and fare side within reach.
    /// The Helmert position stands and the record is flagged.
    NoTargetInReach,
    /// The floor code maps to no level, so nothing could be locked to.
    FloorUnresolved,
    /// Outside the station; placed by its own WGS84 coordinate.
    External,
    /// The upstream record has no usable coordinate.
    Unplaced,
}

/// The name and package a station was published with. A later upload
/// replaces the station's own, but reaches no client until it is published.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Listing {
    pub name: L10n,
    pub package: PackageRef,
}

/// Names one change of what clients get of a station: a publication or its
/// withdrawal. Ids never repeat, not even for the same change made by two
/// gateways in the same millisecond, and say what they follow. So gateways can
/// tell which of their changes the snapshot store has without comparing clocks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StationRevision {
    pub id: String,
    /// The one that it was made to, as far as the gateway knew. `None` if the
    /// station had none.
    pub replaces: Option<String>,
}

impl StationRevision {
    /// The one that `change` leads to from `current`.
    pub fn after(current: Option<&str>, change: &Value) -> Result<Self, getrandom::Error> {
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce)?;
        let named = format!("{}\n{}\n{change}", hex(&nonce), current.unwrap_or_default());
        Ok(Self { id: sha256_hex(named.as_bytes()), replaces: current.map(str::to_owned) })
    }
}

/// What the last successful publish of a station produced.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Publication {
    pub station_id: String,
    pub published_at_ms: UnixMillis,
    pub actor: String,
    pub package_sha256: String,
    pub alignment_version: u32,
    pub alignment_rms_m: f64,
    pub directory_sha256: String,
    pub facility_count: usize,
    pub store_count: usize,
    /// When the upstream data in this directory was fetched.
    pub upstream_as_of_ms: UnixMillis,
    /// True when the upstream was down and the last-known-good snapshot was used.
    pub upstream_stale: bool,
    pub snap_audit: Vec<SnapAuditRow>,
    pub warnings: Vec<String>,
    /// What the catalog and the world index say about the station until the
    /// next publish. Absent in rows written before it was recorded, for which
    /// the package itself has to say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listing: Option<Listing>,
    /// Absent in rows written before it was recorded, as is the next one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<StationRevision>,
    /// When an operator took the station off the catalog again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withdrawn_at_ms: Option<UnixMillis>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withdrawal: Option<StationRevision>,
}

impl Publication {
    /// The last change: the withdrawal, if it was withdrawn.
    pub fn last_revision(&self) -> Option<&StationRevision> {
        if self.withdrawn_at_ms.is_some() {
            self.withdrawal.as_ref()
        } else {
            self.revision.as_ref()
        }
    }
}

/// Which calibration: a survey can correct one for the same package, under a higher seq.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalibrationId {
    pub station_id: String,
    /// The archive it belongs to, not its own hash.
    pub package_sha256: String,
    pub calibration_seq: u64,
}

impl CalibrationId {
    pub fn same_package(&self, other: &Self) -> bool {
        self.station_id == other.station_id && self.package_sha256 == other.package_sha256
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalibrationStatus {
    /// Uploaded and checked, waiting for review.
    Staged,
    /// The one clients get for its package.
    Published,
    /// Published last, and then taken back. It can be published again.
    Withdrawn,
    /// A later seq was published, so this one never can be again.
    Superseded,
}

impl CalibrationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Staged => "staged",
            Self::Published => "published",
            Self::Withdrawn => "withdrawn",
            Self::Superseded => "superseded",
        }
    }
}

/// An uploaded `transit-calibration.v1` and what became of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedCalibration {
    #[serde(flatten)]
    pub id: CalibrationId,
    pub status: CalibrationStatus,
    /// Canonical JSON. Long, so the admin API shows it only when asked for it.
    #[serde(skip)]
    pub document: String,
    pub uploaded_at_ms: UnixMillis,
    pub uploaded_by: String,
    /// The release that last made it public, and the one that took it back.
    pub published_at_ms: Option<UnixMillis>,
    pub published_by: Option<String>,
    pub withdrawn_at_ms: Option<UnixMillis>,
    pub withdrawn_by: Option<String>,
}

impl SavedCalibration {
    /// Orders what was released for one package: by seq, and for one seq by the
    /// release that published it or took it back. `None` if it never was public
    /// or a later one replaced it.
    pub fn released(&self) -> Option<(u64, UnixMillis)> {
        let at_ms = match self.status {
            CalibrationStatus::Published => self.published_at_ms,
            CalibrationStatus::Withdrawn => self.withdrawn_at_ms,
            CalibrationStatus::Staged | CalibrationStatus::Superseded => None,
        };
        Some((self.id.calibration_seq, at_ms?))
    }

    /// Whether `self`, which the repository has as released last for a package,
    /// has to give way to what the snapshot store has on record. Every change
    /// starts from what the store has, so the repository is ahead only by one
    /// change whose release was interrupted: a later seq, or the withdrawal of
    /// the very publication in the store. Times are only compared for equality,
    /// as two gateways' clocks may differ, and who published it tells one that
    /// was read from the public file from the publication that it stands for. Publishing a withdrawn calibration
    /// again cannot be told from never having heard of the withdrawal, which
    /// then stands.
    pub fn is_behind(&self, stored: &Self) -> bool {
        if self.id.calibration_seq != stored.id.calibration_seq {
            return self.id.calibration_seq < stored.id.calibration_seq;
        }
        let withdraws_it = (self.status, stored.status) == (CalibrationStatus::Withdrawn, CalibrationStatus::Published)
            && (self.published_at_ms, &self.published_by) == (stored.published_at_ms, &stored.published_by);
        self != stored && !withdraws_it
    }

    /// The same calibration once `by` has published it.
    pub fn published(self, at_ms: UnixMillis, by: &str) -> Self {
        Self {
            status: CalibrationStatus::Published,
            published_at_ms: Some(at_ms),
            published_by: Some(by.to_owned()),
            withdrawn_at_ms: None,
            withdrawn_by: None,
            ..self
        }
    }

    /// The same calibration once `by` has withdrawn it.
    pub fn withdrawn(self, at_ms: UnixMillis, by: &str) -> Self {
        Self { status: CalibrationStatus::Withdrawn, withdrawn_at_ms: Some(at_ms), withdrawn_by: Some(by.to_owned()), ..self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn station_ids_cannot_escape_their_prefix() {
        for good in ["sakuramachi-central", "aoba-north", "a", "st-01"] {
            assert!(is_valid_station_id(good), "{good}");
        }
        for bad in ["", "../etc", "a/b", "Aoba", "-lead", "a.b", "a b", "駅", &"x".repeat(64)] {
            assert!(!is_valid_station_id(bad), "{bad}");
        }
    }

    #[test]
    fn overrides_expire_and_clear() {
        let mut ovr = EmergencyOverride {
            id: "ovr-1".into(),
            station_id: "aoba-north".into(),
            kind: OverrideKind::Outage { asset_id: "ev-a".into(), status: OutageStatus::OutOfService },
            reason: "inspection".into(),
            actor: "ops".into(),
            created_at_ms: 1_000,
            expires_at_ms: 2_000,
            cleared_at_ms: None,
            cleared_by: None,
        };
        assert!(ovr.is_active(1_999));
        assert!(!ovr.is_active(2_000));
        ovr.cleared_at_ms = Some(1_500);
        assert!(!ovr.is_active(1_600));
        let wire = serde_json::to_value(&ovr).unwrap();
        assert_eq!(wire["kind"], "outage");
        assert_eq!(wire["asset_id"], "ev-a");
        assert_eq!(serde_json::from_value::<EmergencyOverride>(wire).unwrap(), ovr);
    }

    #[test]
    fn audit_filter_matches_action_families() {
        let entry = AuditEntry {
            seq: 5,
            at_ms: 0,
            actor: "mika".into(),
            action: "override.created".into(),
            station_id: Some("aoba-north".into()),
            detail: Value::Null,
            prev_hash: String::new(),
            hash: String::new(),
        };
        let filter = |action: &str| AuditFilter { action: Some(action.into()), ..AuditFilter::default() };
        assert!(filter("override").matches(&entry));
        assert!(filter("override.created").matches(&entry));
        assert!(!filter("over").matches(&entry));
        assert!(!filter("publish").matches(&entry));
        assert!(!AuditFilter { before_seq: Some(5), ..AuditFilter::default() }.matches(&entry));
        assert!(!AuditFilter { station_id: Some("other".into()), ..AuditFilter::default() }.matches(&entry));
    }
}
