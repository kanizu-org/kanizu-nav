//! Live state laid over the immutable graph: outages, user-reported blocks,
//! escalator direction flips and congestion weights.
//!
//! The mask is two flat per-edge arrays, so the search reads one byte and one
//! float per relaxed edge. Applying an overlay rewrites those arrays in
//! `O(edges of the touched assets)`; the CSR graph is never rebuilt.

use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::{Map, Value};

use super::graph::{AssetIdx, EdgeIdx, Graph};
use crate::package::levels::Levels;
use crate::time::{parse_rfc3339, UnixMillis};

/// ADR-05: outage data older than this is unverified.
pub const STALE_AFTER_MS: i64 = 10 * 60 * 1_000;

/// Bounds on congestion multipliers. The lower bound keeps the heuristic's
/// scale factor away from zero; the upper bound keeps weights finite.
pub const MULTIPLIER_RANGE: (f32, f32) = (0.1, 100.0);

pub(crate) mod edge_flag {
    /// Out of service per the server overlay.
    pub const SERVER_BLOCKED: u8 = 1;
    /// Reported blocked by the traveller in this session.
    pub const USER_BLOCKED: u8 = 1 << 1;
    /// A reversible one-way edge currently runs against its authored direction.
    pub const FLIPPED: u8 = 1 << 2;
    pub const ANY_BLOCK: u8 = SERVER_BLOCKED | USER_BLOCKED;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Freshness {
    Fresh,
    /// No overlay was ever applied (offline, or first launch).
    Missing,
    /// `now` is past `valid_until`.
    Expired,
    /// `generated_at` is more than ten minutes old.
    TooOld,
    /// The overlay lacks `generated_at` or `valid_until`, so its age is unknowable.
    Undated,
}

/// Snapshot of overlay freshness at a given `now`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct OverlayStatus {
    pub freshness: Freshness,
    /// True unless outage data is provably fresh. Drives the stale badge.
    pub stale: bool,
    pub generated_at_unix_ms: Option<UnixMillis>,
    pub valid_until_unix_ms: Option<UnixMillis>,
    pub age_ms: Option<i64>,
}

/// A parsed `overlay.json`.
#[derive(Debug, Clone, Default)]
pub struct Overlay {
    pub station_id: Option<String>,
    pub generated_at_unix_ms: Option<UnixMillis>,
    /// Publisher sequence number, strictly increasing per station. Orders
    /// overlays ahead of `generated_at` when both sides carry it.
    pub overlay_seq: Option<u64>,
    pub valid_until_unix_ms: Option<UnixMillis>,
    /// Assets that are out of service.
    pub outages: Vec<String>,
    /// `(asset, flipped)` for reversible connectors.
    pub directions: Vec<(String, bool)>,
    pub congestion: Vec<Congestion>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Congestion {
    pub target: CongestionTarget,
    pub multiplier: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CongestionTarget {
    Asset(String),
    EdgeKey(String),
    Level(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverlayError {
    Json(String),
    /// A field is present but unusable (unparseable timestamp, bad multiplier).
    Invalid(String),
    StationMismatch {
        expected: String,
        found: String,
    },
}

impl std::fmt::Display for OverlayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(message) => write!(f, "malformed overlay JSON: {message}"),
            Self::Invalid(message) => write!(f, "invalid overlay: {message}"),
            Self::StationMismatch { expected, found } => write!(f, "overlay is for station {found:?}, package is {expected:?}"),
        }
    }
}

impl std::error::Error for OverlayError {}

fn json_err(msg: &str) -> OverlayError {
    OverlayError::Json(msg.into())
}

fn opt_str(obj: &Map<String, Value>, key: &str) -> Result<Option<String>, OverlayError> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(json_err(key)),
    }
}

fn req_str(obj: &Map<String, Value>, key: &str) -> Result<String, OverlayError> {
    match obj.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        _ => Err(json_err(key)),
    }
}

fn opt_array<'a>(obj: &'a Map<String, Value>, key: &str) -> Result<&'a [Value], OverlayError> {
    match obj.get(key) {
        None => Ok(&[]),
        Some(Value::Array(arr)) => Ok(arr.as_slice()),
        Some(_) => Err(json_err(key)),
    }
}

fn as_obj<'a>(v: &'a Value, ctx: &str) -> Result<&'a Map<String, Value>, OverlayError> {
    v.as_object().ok_or_else(|| json_err(ctx))
}

impl Overlay {
    /// ```json
    /// { "station_id": "…", "generated_at": "….sssZ", "overlay_seq": 42, "valid_until": "…Z",
    ///   "outages":    [{ "asset_id": "…", "status": "out_of_service" }],
    ///   "directions": [{ "asset_id": "…", "direction": "reverse" }],
    ///   "congestion": [{ "level_id": "…", "multiplier": 1.6 }] }
    /// ```
    #[inline(never)]
    pub fn parse(json: &[u8]) -> Result<Self, OverlayError> {
        let root: Value = serde_json::from_slice(json).map_err(|e| OverlayError::Json(e.to_string()))?;
        let obj = as_obj(&root, "overlay")?;
        let timestamp = |field: &str, value: Option<String>| match value {
            None => Ok(None),
            Some(text) => parse_rfc3339(&text).map(Some).ok_or_else(|| OverlayError::Invalid(format!("{field}: not an RFC 3339 timestamp"))),
        };
        let overlay_seq = match obj.get("overlay_seq") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_u64().ok_or_else(|| json_err("overlay_seq"))?),
        };

        let mut overlay = Self {
            station_id: opt_str(obj, "station_id")?,
            generated_at_unix_ms: timestamp("generated_at", opt_str(obj, "generated_at")?)?,
            overlay_seq,
            valid_until_unix_ms: timestamp("valid_until", opt_str(obj, "valid_until")?)?,
            ..Self::default()
        };
        for item in opt_array(obj, "outages")? {
            let o = as_obj(item, "outages")?;
            let asset_id = req_str(o, "asset_id")?;
            let status = opt_str(o, "status")?;
            // Only an explicit all-clear unblocks. An unknown status is treated
            // as an outage: wrongly avoiding a working elevator costs a detour,
            // wrongly trusting a broken one strands a wheelchair user.
            let in_service = matches!(status.as_deref(), Some("operational" | "in_service" | "ok" | "normal"));
            if !in_service {
                overlay.outages.push(asset_id);
            }
        }
        for item in opt_array(obj, "directions")? {
            let o = as_obj(item, "directions")?;
            let asset_id = req_str(o, "asset_id")?;
            let dir = req_str(o, "direction")?;
            let flipped = match dir.as_str() {
                "forward" => false,
                "reverse" => true,
                other => return Err(OverlayError::Invalid(format!("directions: unknown direction {other:?}"))),
            };
            overlay.directions.push((asset_id, flipped));
        }
        for item in opt_array(obj, "congestion")? {
            let o = as_obj(item, "congestion")?;
            let multiplier = o.get("multiplier").and_then(Value::as_f64).ok_or_else(|| json_err("multiplier"))? as f32;
            if !multiplier.is_finite() || multiplier <= 0.0 {
                return Err(OverlayError::Invalid("congestion: multiplier must be a positive number".into()));
            }
            let target = match (opt_str(o, "asset_id")?, opt_str(o, "edge_key")?, opt_str(o, "level_id")?) {
                (Some(asset), _, _) => CongestionTarget::Asset(asset),
                (None, Some(key), _) => CongestionTarget::EdgeKey(key),
                (None, None, Some(level)) => CongestionTarget::Level(level),
                (None, None, None) => return Err(OverlayError::Invalid("congestion: needs asset_id, edge_key or level_id".into())),
            };
            overlay.congestion.push(Congestion { target, multiplier: multiplier.clamp(MULTIPLIER_RANGE.0, MULTIPLIER_RANGE.1) });
        }
        Ok(overlay)
    }
}

/// What applying a server overlay did.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct OverlayReport {
    /// False when the overlay was not newer than the one already applied and was dropped.
    pub applied: bool,
    /// True when applying it changed what routes may use, which moves the
    /// overlay revision. A routine refresh with the same content only renews
    /// freshness and leaves every issued fence current.
    pub changed: bool,
    pub outages_applied: usize,
    pub directions_applied: usize,
    pub congestion_applied: usize,
    /// Ids the overlay names that this package does not contain.
    pub unknown_ids: Vec<String>,
    /// Direction overrides aimed at connectors the package does not mark `reversible`.
    pub not_reversible: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
struct ServerStamp {
    generated_at: Option<UnixMillis>,
    seq: Option<u64>,
    valid_until: Option<UnixMillis>,
}

impl ServerStamp {
    /// Whether an overlay stamped `incoming` supersedes this one. Sequence
    /// numbers decide when both carry one; otherwise `generated_at` must be
    /// strictly later, so of two overlays stamped the same instant the one
    /// applied first stands. An undated side cannot be ordered and is let in.
    fn is_superseded_by(&self, incoming: &Overlay) -> bool {
        match ((self.seq, incoming.overlay_seq), (self.generated_at, incoming.generated_at_unix_ms)) {
            ((Some(current), Some(next)), _) => next > current,
            (_, (Some(current), Some(next))) => next > current,
            _ => true,
        }
    }
}

/// Per-edge live state consulted by every search.
#[derive(Debug, Clone)]
pub struct GraphOverlayMask {
    pub(crate) edge_flags: Vec<u8>,
    pub(crate) edge_multiplier: Vec<f32>,
    /// Smallest multiplier in force; scales the time heuristic to stay admissible.
    pub(crate) min_multiplier: f32,
    server_blocked: BTreeSet<AssetIdx>,
    user_blocked: BTreeSet<AssetIdx>,
    flipped: BTreeSet<AssetIdx>,
    server: Option<ServerStamp>,
    revision: u64,
}

impl GraphOverlayMask {
    pub fn new(graph: &Graph) -> Self {
        Self {
            edge_flags: vec![0; graph.edge_count()],
            edge_multiplier: vec![1.0; graph.edge_count()],
            min_multiplier: 1.0,
            server_blocked: BTreeSet::new(),
            user_blocked: BTreeSet::new(),
            flipped: BTreeSet::new(),
            server: None,
            revision: 0,
        }
    }

    /// Bumped on every change that can alter a route. Half of the result fence.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    fn set_flag(&mut self, graph: &Graph, asset: AssetIdx, flag: u8, on: bool) {
        for &edge in graph.asset_edges(asset) {
            let flags = &mut self.edge_flags[edge as usize];
            *flags = if on { *flags | flag } else { *flags & !flag };
        }
    }

    /// Replaces the server-sourced state with `overlay`. User-reported blocks
    /// are session state and survive.
    ///
    /// An overlay that is not newer than the one already applied is dropped:
    /// CDN edges can serve refreshes out of order.
    ///
    /// The revision moves only when the resolved blocked, flipped or
    /// multiplier state changes. A refresh that renews the same state keeps
    /// every route, guidance and estimate fence current.
    pub fn apply_server(&mut self, graph: &Graph, levels: &Levels, overlay: &Overlay) -> OverlayReport {
        let mut report = OverlayReport::default();
        if self.server.is_some_and(|current| !current.is_superseded_by(overlay)) {
            return report;
        }

        // The resolved mask as routing sees it, to tell whether this overlay changes it.
        let before = (self.edge_flags.clone(), self.edge_multiplier.clone());
        for asset in std::mem::take(&mut self.server_blocked) {
            self.set_flag(graph, asset, edge_flag::SERVER_BLOCKED, false);
        }
        for asset in std::mem::take(&mut self.flipped) {
            self.set_flag(graph, asset, edge_flag::FLIPPED, false);
        }
        self.edge_multiplier.fill(1.0);

        for id in &overlay.outages {
            match graph.resolve_asset(id) {
                Some(asset) => {
                    self.set_flag(graph, asset, edge_flag::SERVER_BLOCKED, true);
                    self.server_blocked.insert(asset);
                    report.outages_applied += 1;
                }
                None => report.unknown_ids.push(id.clone()),
            }
        }
        for (id, flipped) in &overlay.directions {
            let Some(asset) = graph.resolve_asset(id) else {
                report.unknown_ids.push(id.clone());
                continue;
            };
            if !graph.asset_edges(asset).iter().any(|&e| graph.edge(e).reversible) {
                report.not_reversible.push(id.clone());
                continue;
            }
            report.directions_applied += 1;
            if *flipped {
                for &edge in graph.asset_edges(asset) {
                    if graph.edge(edge).reversible {
                        self.edge_flags[edge as usize] |= edge_flag::FLIPPED;
                    }
                }
                self.flipped.insert(asset);
            }
        }
        for entry in &overlay.congestion {
            let edges: Vec<EdgeIdx> = match &entry.target {
                CongestionTarget::Asset(id) => graph.resolve_asset(id).map(|a| graph.asset_edges(a).to_vec()).unwrap_or_default(),
                CongestionTarget::EdgeKey(key) => (0..graph.edge_count() as EdgeIdx).filter(|&e| graph.edge(e).key.as_deref() == Some(key.as_str())).collect(),
                // A level's congestion slows walking on it, not the connectors leaving it.
                CongestionTarget::Level(level_id) => match levels.index_of(level_id) {
                    Some(level) => (0..graph.edge_count() as EdgeIdx)
                        .filter(|&e| {
                            let edge = graph.edge(e);
                            edge.connector.is_none() && graph.node_level(edge.from) == level && graph.node_level(edge.to) == level
                        })
                        .collect(),
                    None => Vec::new(),
                },
            };
            if edges.is_empty() {
                report.unknown_ids.push(match &entry.target {
                    CongestionTarget::Asset(id) | CongestionTarget::EdgeKey(id) | CongestionTarget::Level(id) => id.clone(),
                });
                continue;
            }
            for edge in edges {
                self.edge_multiplier[edge as usize] *= entry.multiplier;
            }
            report.congestion_applied += 1;
        }
        for multiplier in &mut self.edge_multiplier {
            *multiplier = multiplier.clamp(MULTIPLIER_RANGE.0, MULTIPLIER_RANGE.1);
        }
        self.min_multiplier = self.edge_multiplier.iter().copied().fold(1.0, f32::min);

        self.server = Some(ServerStamp { generated_at: overlay.generated_at_unix_ms, seq: overlay.overlay_seq, valid_until: overlay.valid_until_unix_ms });
        report.changed = before.0 != self.edge_flags || before.1 != self.edge_multiplier;
        if report.changed {
            self.revision += 1;
        }
        report.applied = true;
        report
    }

    /// Session-local "this is blocked" report. Returns the canonical asset
    /// key, or `None` when `id` names nothing in this package.
    pub fn block_asset<'g>(&mut self, graph: &'g Graph, id: &str) -> Option<&'g str> {
        let asset = graph.resolve_asset(id)?;
        if self.user_blocked.insert(asset) {
            self.set_flag(graph, asset, edge_flag::USER_BLOCKED, true);
            self.revision += 1;
        }
        Some(&graph.asset(asset).key)
    }

    /// Withdraws a session-local block. A server-reported outage on the same
    /// asset stays in force: the traveller cannot overrule the operator.
    pub fn unblock_asset<'g>(&mut self, graph: &'g Graph, id: &str) -> Option<&'g str> {
        let asset = graph.resolve_asset(id)?;
        if self.user_blocked.remove(&asset) {
            self.set_flag(graph, asset, edge_flag::USER_BLOCKED, false);
            self.revision += 1;
        }
        Some(&graph.asset(asset).key)
    }

    pub fn clear_user_blocks(&mut self, graph: &Graph) {
        if self.user_blocked.is_empty() {
            return;
        }
        for asset in std::mem::take(&mut self.user_blocked) {
            self.set_flag(graph, asset, edge_flag::USER_BLOCKED, false);
        }
        self.revision += 1;
    }

    pub fn is_blocked(&self, asset: AssetIdx) -> bool {
        self.server_blocked.contains(&asset) || self.user_blocked.contains(&asset)
    }

    pub fn is_user_blocked(&self, asset: AssetIdx) -> bool {
        self.user_blocked.contains(&asset)
    }

    pub fn is_server_blocked(&self, asset: AssetIdx) -> bool {
        self.server_blocked.contains(&asset)
    }

    pub fn is_flipped(&self, asset: AssetIdx) -> bool {
        self.flipped.contains(&asset)
    }

    /// Every blocked asset, server-reported first, each group in index order.
    pub fn blocked_assets(&self) -> impl Iterator<Item = AssetIdx> + '_ {
        self.server_blocked.iter().copied().chain(self.user_blocked.difference(&self.server_blocked).copied())
    }

    /// Freshness of the server outage data at `now`.
    ///
    /// Stale unless an overlay is applied, carries both timestamps, has not
    /// passed `valid_until`, and was generated at most ten minutes ago.
    /// Stale data keeps masking the outages it reported; it only stops being
    /// trusted to be complete.
    pub fn status(&self, now_unix_ms: UnixMillis) -> OverlayStatus {
        let Some(server) = self.server else {
            return OverlayStatus { freshness: Freshness::Missing, stale: true, generated_at_unix_ms: None, valid_until_unix_ms: None, age_ms: None };
        };
        let age_ms = server.generated_at.map(|generated| now_unix_ms.saturating_sub(generated));
        let freshness = match (server.generated_at, server.valid_until) {
            (None, _) | (_, None) => Freshness::Undated,
            (_, Some(until)) if now_unix_ms > until => Freshness::Expired,
            (Some(generated), _) if now_unix_ms.saturating_sub(generated) > STALE_AFTER_MS => Freshness::TooOld,
            _ => Freshness::Fresh,
        };
        OverlayStatus {
            freshness,
            stale: freshness != Freshness::Fresh,
            generated_at_unix_ms: server.generated_at,
            valid_until_unix_ms: server.valid_until,
            age_ms,
        }
    }
}
