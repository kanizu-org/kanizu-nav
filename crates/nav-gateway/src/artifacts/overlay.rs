//! `overlay.json`: short-lived live state laid over a station package.
//!
//! `station_id`, `generated_at`, `overlay_seq`, `valid_until`, `outages`,
//! `directions` and `congestion` are exactly what `knz_core::routing::overlay`
//! parses. The rest (`operation_banners`, `upstream`, the per-outage reason
//! and times) are for the UI; `knz-core` ignores members it does not know.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::clock::{rfc3339, UnixMillis};
use crate::model::{EmergencyOverride, FlowDirection, L10n, OutageStatus, OverlayStamp, OverrideKind};
use crate::upstream::{OperationStatus, UpstreamOperation};

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutageEntry {
    pub asset_id: String,
    /// `out_of_service` or `operational`.
    pub status: String,
    pub reason: String,
    pub since: String,
    /// When the override lapses unless it is renewed.
    pub until: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirectionEntry {
    pub asset_id: String,
    /// `forward` or `reverse`, relative to the direction the package authored.
    pub direction: String,
    pub reason: String,
    pub until: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CongestionEntry {
    pub level_id: String,
    pub multiplier: f32,
    pub reason: String,
    pub until: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OperationBanner {
    pub line_code: String,
    pub line_name: L10n,
    pub status: OperationStatus,
    pub status_label: L10n,
    pub message: L10n,
    pub updated_at: Option<String>,
}

/// How fresh the upstream-sourced part of the overlay is. Outages come from
/// the gateway's own overrides and are always current; banners are only as
/// fresh as the last upstream answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpstreamFreshness {
    /// `live`, `last_known_good` or `none`.
    pub banners: String,
    pub as_of: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlayDoc {
    pub schema_version: u32,
    pub station_id: String,
    /// Millisecond precision, and strictly increasing per station.
    pub generated_at: String,
    /// Strictly increasing per station. Clients order overlays by it before
    /// `generated_at`, so a CDN serving refreshes out of order never lets an
    /// older overlay win.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay_seq: Option<u64>,
    pub valid_until: String,
    pub outages: Vec<OutageEntry>,
    pub directions: Vec<DirectionEntry>,
    pub congestion: Vec<CongestionEntry>,
    pub operation_banners: Vec<OperationBanner>,
    pub upstream: UpstreamFreshness,
}

/// Train-operation state to fold into an overlay.
#[derive(Debug, Clone, Copy)]
pub struct Banners<'a> {
    pub operations: &'a [UpstreamOperation],
    pub as_of_ms: UnixMillis,
    /// The upstream did not answer the last poll; these are the previous answer.
    pub stale: bool,
}

/// Builds the overlay for one station from its overrides in force at the
/// wall-clock `now_ms`, valid until `now_ms + ttl_ms`, and stamped with
/// `stamp`. The stamp's `generated_at` may run ahead of `now_ms` after the
/// clock steps back; it orders overlays and must not decide which overrides
/// are in force, or a fresh override could be dropped as already lapsed.
///
/// When several overrides address the same target, the safest one wins for
/// outages (any `out_of_service` beats an all-clear: avoiding a working
/// elevator costs a detour, trusting a broken one strands a wheelchair
/// user) and the newest one wins for directions and crowding.
pub fn build(
    station_id: &str,
    now_ms: UnixMillis,
    stamp: OverlayStamp,
    ttl_ms: i64,
    overrides: &[EmergencyOverride],
    banners: Option<Banners<'_>>,
) -> OverlayDoc {
    let mut active: Vec<&EmergencyOverride> = overrides.iter().filter(|o| o.station_id == station_id && o.is_active(now_ms)).collect();
    active.sort_by(|a, b| a.created_at_ms.cmp(&b.created_at_ms).then_with(|| a.id.cmp(&b.id)));

    let mut outages: BTreeMap<&str, OutageEntry> = BTreeMap::new();
    let mut directions: BTreeMap<&str, DirectionEntry> = BTreeMap::new();
    let mut congestion: BTreeMap<&str, CongestionEntry> = BTreeMap::new();
    for ovr in active {
        let until = rfc3339(ovr.expires_at_ms);
        match &ovr.kind {
            OverrideKind::Outage { asset_id, status } => {
                let entry = OutageEntry {
                    asset_id: asset_id.clone(),
                    status: match status {
                        OutageStatus::OutOfService => "out_of_service",
                        OutageStatus::Operational => "operational",
                    }
                    .to_owned(),
                    reason: ovr.reason.clone(),
                    since: rfc3339(ovr.created_at_ms),
                    until,
                    source: "ops_override".to_owned(),
                };
                let keeps_outage = outages.get(asset_id.as_str()).is_some_and(|held| held.status == "out_of_service") && *status == OutageStatus::Operational;
                if !keeps_outage {
                    outages.insert(asset_id, entry);
                }
            }
            OverrideKind::Direction { asset_id, direction } => {
                let direction = match direction {
                    FlowDirection::Forward => "forward",
                    FlowDirection::Reverse => "reverse",
                };
                directions.insert(asset_id, DirectionEntry { asset_id: asset_id.clone(), direction: direction.to_owned(), reason: ovr.reason.clone(), until });
            }
            OverrideKind::Congestion { level_id, multiplier } => {
                congestion.insert(level_id, CongestionEntry { level_id: level_id.clone(), multiplier: *multiplier, reason: ovr.reason.clone(), until });
            }
        }
    }

    let (operation_banners, upstream) = match banners {
        Some(banners) => (
            banners
                .operations
                .iter()
                .map(|op| OperationBanner {
                    line_code: op.line_code.clone(),
                    line_name: op.line_name.clone(),
                    status: op.status,
                    status_label: op.status_label.clone(),
                    message: op.message.clone(),
                    updated_at: op.updated_at.clone(),
                })
                .collect(),
            UpstreamFreshness { banners: if banners.stale { "last_known_good" } else { "live" }.to_owned(), as_of: Some(rfc3339(banners.as_of_ms)) },
        ),
        None => (Vec::new(), UpstreamFreshness { banners: "none".to_owned(), as_of: None }),
    };

    OverlayDoc {
        schema_version: SCHEMA_VERSION,
        station_id: station_id.to_owned(),
        generated_at: rfc3339(stamp.generated_at_ms),
        overlay_seq: Some(stamp.seq),
        valid_until: rfc3339(now_ms + ttl_ms),
        outages: outages.into_values().collect(),
        directions: directions.into_values().collect(),
        congestion: congestion.into_values().collect(),
        operation_banners,
        upstream,
    }
}

#[cfg(test)]
mod tests {
    use knz_core::routing::overlay::{CongestionTarget, Overlay};

    use super::*;

    const NOW: UnixMillis = 1_893_456_000_000;
    const STAMP: OverlayStamp = OverlayStamp { generated_at_ms: NOW, seq: 1 };

    fn ovr(id: &str, created_offset_ms: i64, kind: OverrideKind) -> EmergencyOverride {
        EmergencyOverride {
            id: id.into(),
            station_id: "sakuramachi-central".into(),
            kind,
            reason: "定期点検 / Scheduled inspection".into(),
            actor: "mika".into(),
            created_at_ms: NOW + created_offset_ms,
            expires_at_ms: NOW + created_offset_ms + 3_600_000,
            cleared_at_ms: None,
            cleared_by: None,
        }
    }

    fn outage(id: &str, created_offset_ms: i64, asset: &str, status: OutageStatus) -> EmergencyOverride {
        ovr(id, created_offset_ms, OverrideKind::Outage { asset_id: asset.into(), status })
    }

    #[test]
    fn serialises_to_exactly_what_knz_core_parses() {
        let overrides = [
            outage("o1", -1_000, "ev-a", OutageStatus::OutOfService),
            ovr("o2", -900, OverrideKind::Direction { asset_id: "esc-1".into(), direction: FlowDirection::Reverse }),
            ovr("o3", -800, OverrideKind::Congestion { level_id: "level-1f".into(), multiplier: 1.6 }),
            outage("o4", -700, "ev-b", OutageStatus::Operational),
        ];
        let doc = build("sakuramachi-central", NOW, STAMP, 300_000, &overrides, None);
        let parsed = Overlay::parse(&serde_json::to_vec(&doc).unwrap()).unwrap();
        assert_eq!(parsed.station_id.as_deref(), Some("sakuramachi-central"));
        assert_eq!((parsed.generated_at_unix_ms, parsed.valid_until_unix_ms), (Some(NOW), Some(NOW + 300_000)));
        assert_eq!(parsed.overlay_seq, Some(1));
        assert_eq!(parsed.outages, ["ev-a"], "an explicit all-clear is not an outage");
        assert_eq!(parsed.directions, [("esc-1".to_owned(), true)]);
        assert_eq!(parsed.congestion.len(), 1);
        assert_eq!((parsed.congestion[0].target.clone(), parsed.congestion[0].multiplier), (CongestionTarget::Level("level-1f".into()), 1.6));
    }

    #[test]
    fn drops_expired_cleared_and_foreign_overrides() {
        let mut cleared = outage("o1", -1_000, "ev-a", OutageStatus::OutOfService);
        cleared.cleared_at_ms = Some(NOW - 10);
        cleared.cleared_by = Some("ken".into());
        let mut expired = outage("o2", -7_200_000, "ev-b", OutageStatus::OutOfService);
        expired.expires_at_ms = NOW;
        let mut foreign = outage("o3", -1_000, "ev-c", OutageStatus::OutOfService);
        foreign.station_id = "aoba-north".into();
        let live = outage("o4", -1_000, "esc-1", OutageStatus::OutOfService);
        let doc = build("sakuramachi-central", NOW, STAMP, 300_000, &[cleared, expired, foreign, live], None);
        assert_eq!(doc.outages.iter().map(|o| o.asset_id.as_str()).collect::<Vec<_>>(), ["esc-1"]);
        assert_eq!(doc.outages[0].until, rfc3339(NOW - 1_000 + 3_600_000));
    }

    #[test]
    fn an_outage_beats_an_all_clear_whichever_came_first() {
        for (first, second) in [(OutageStatus::OutOfService, OutageStatus::Operational), (OutageStatus::Operational, OutageStatus::OutOfService)] {
            let doc = build("sakuramachi-central", NOW, STAMP, 300_000, &[outage("o1", -2_000, "ev-a", first), outage("o2", -1_000, "ev-a", second)], None);
            assert_eq!(doc.outages.len(), 1);
            assert_eq!(doc.outages[0].status, "out_of_service", "{first:?} then {second:?}");
        }
    }

    #[test]
    fn the_newest_direction_and_crowding_override_wins() {
        let overrides = [
            ovr("d1", -2_000, OverrideKind::Direction { asset_id: "esc-1".into(), direction: FlowDirection::Reverse }),
            ovr("d2", -1_000, OverrideKind::Direction { asset_id: "esc-1".into(), direction: FlowDirection::Forward }),
            ovr("c1", -2_000, OverrideKind::Congestion { level_id: "level-1f".into(), multiplier: 3.0 }),
            ovr("c2", -1_000, OverrideKind::Congestion { level_id: "level-1f".into(), multiplier: 1.5 }),
        ];
        let doc = build("sakuramachi-central", NOW, STAMP, 300_000, &overrides, None);
        assert_eq!(doc.directions.iter().map(|d| d.direction.as_str()).collect::<Vec<_>>(), ["forward"]);
        assert_eq!(doc.congestion.iter().map(|c| c.multiplier).collect::<Vec<_>>(), [1.5]);
    }

    #[test]
    fn banners_say_how_fresh_they_are() {
        let operations = [UpstreamOperation {
            line_code: "AB".into(),
            line_name: L10n::new("青葉線", "Aoba Line"),
            status: OperationStatus::Delayed,
            status_label: L10n::new("遅延", "Delayed"),
            message: L10n::new("信号確認のため遅れています", "Delays due to a signal check"),
            updated_at: None,
        }];
        let live = build("sakuramachi-central", NOW, STAMP, 300_000, &[], Some(Banners { operations: &operations, as_of_ms: NOW - 30_000, stale: false }));
        assert_eq!((live.operation_banners.len(), live.upstream.banners.as_str()), (1, "live"));
        let stale = build("sakuramachi-central", NOW, STAMP, 300_000, &[], Some(Banners { operations: &operations, as_of_ms: NOW - 900_000, stale: true }));
        assert_eq!(stale.upstream.banners, "last_known_good");
        assert_eq!(stale.upstream.as_of.as_deref(), Some(rfc3339(NOW - 900_000).as_str()));
        assert_eq!(stale.generated_at, rfc3339(NOW), "outage freshness is the gateway's own, not the upstream's");
        assert_eq!(build("sakuramachi-central", NOW, STAMP, 300_000, &[], None).upstream.banners, "none");
        assert_eq!(serde_json::to_value(&live).unwrap()["operation_banners"][0]["status"], "delayed");
    }
}
