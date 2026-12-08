//! Offline field-trace replay & quantitative gate scorer for `knz-position`.
//!
//! ```text
//! cargo run --release -p knz-position --example knz_trace_replay -- \
//!     <trace.jsonl> <station.knznav> [--json] [--gt-csv <checkpoints.csv>]
//! ```
//!
//! Replays `knz-field-trace-v1` and `knz-field-trace-v2` JSONL field walks
//! chronologically through a real [`PositionEngine`] on the target `.knznav`
//! package and scores the four positioning quality gates:
//!
//! - **Gate 1 — Floor Accuracy (`>= 99.0%`)**
//! - **Gate 2 — Piston / False Floor Flips (`0` false flips)**
//! - **Gate 3 — Horizontal Error (`CE50`, `CE75 <= 2.0 m`, `CE95`)**
//! - **Gate 4 — Floor Transition Latency (`<= 3.0 s`)**

use std::collections::HashMap;
use std::process::ExitCode;
use std::sync::Arc;

use knz_core::package::levels::LevelIdx;
use knz_core::package::{OpenOptions, Verify};
use knz_core::routing::graph::NodeIdx;
use knz_core::routing::overlay::GraphOverlayMask;
use knz_core::routing::spatial::LevelScope;
use knz_core::LoadedPackage;
use knz_position::radio::RadioSource;
use knz_position::{BaroSample, EngineConfig, PdrStep, PositionEngine, PositionEstimate, RadioObservation};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const DEFAULT_SNAP_RADIUS_M: f32 = 30.0;
const GATE1_FLOOR_ACC_MIN_PCT: f64 = 99.0;
const GATE3_CE75_MAX_M: f64 = 2.0;
const GATE4_TRANSITION_MAX_S: f64 = 3.0;
const TRANSITION_LOOKAHEAD_MS: i64 = 30_000;
const GRAVITY_MPS2: f64 = 9.80665;

/// Host-only mirror of mobile 50 Hz `ElevatorImpulseDetector` for v2 trace replay
/// (`imu_chunks` element `[7]` = upward-positive `lin_az_g`).
#[derive(Debug, Default)]
struct ReplayElevatorImpulseDetector {
    filtered_mps2: f64,
    last_ts_ms: Option<i64>,
    sustained_since_ms: Option<i64>,
    sustained_sign: i8,
    last_step_ms: Option<i64>,
    last_trigger_ms: Option<i64>,
}

impl ReplayElevatorImpulseDetector {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn note_step(&mut self, ts_ms: i64) {
        self.last_step_ms = Some(self.last_step_ms.map_or(ts_ms, |p| p.max(ts_ms)));
        self.sustained_since_ms = None;
        self.sustained_sign = 0;
    }

    fn update(&mut self, ts_ms: i64, vertical_mps2: f64) -> bool {
        if !vertical_mps2.is_finite() {
            self.sustained_since_ms = None;
            self.sustained_sign = 0;
            return false;
        }
        let dt_ms = match self.last_ts_ms {
            None => {
                self.last_ts_ms = Some(ts_ms);
                self.filtered_mps2 = 0.0;
                return false;
            }
            Some(prev) => {
                let d = ts_ms - prev;
                if d <= 0 {
                    return false;
                }
                if d > 250 {
                    self.last_ts_ms = Some(ts_ms);
                    self.filtered_mps2 = 0.0;
                    self.sustained_since_ms = None;
                    self.sustained_sign = 0;
                    return false;
                }
                d
            }
        };
        self.last_ts_ms = Some(ts_ms);
        let alpha = dt_ms as f64 / (250.0 + dt_ms as f64);
        self.filtered_mps2 += alpha * (vertical_mps2 - self.filtered_mps2);

        let step_quiet = self.last_step_ms.is_none_or(|s| ts_ms - s >= 1_000);
        let in_cooldown = self.last_trigger_ms.is_some_and(|t| ts_ms - t < 1_500);
        let mag = self.filtered_mps2.abs();
        let sign = if self.filtered_mps2 >= 0.0 { 1i8 } else { -1i8 };
        if step_quiet && !in_cooldown && (0.30..=2.50).contains(&mag) {
            if self.sustained_sign == sign {
                if let Some(since) = self.sustained_since_ms {
                    if ts_ms - since >= 400 {
                        self.last_trigger_ms = Some(ts_ms);
                        self.sustained_since_ms = None;
                        self.sustained_sign = 0;
                        return true;
                    }
                } else {
                    self.sustained_since_ms = Some(ts_ms);
                }
            } else {
                self.sustained_sign = sign;
                self.sustained_since_ms = Some(ts_ms);
            }
        } else {
            self.sustained_since_ms = None;
            self.sustained_sign = 0;
        }
        false
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GateStatus {
    Pass,
    Fail,
    NotApplicable,
}

impl GateStatus {
    pub fn as_display(&self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Fail => "FAIL",
            Self::NotApplicable => "N/A (no GT)",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct TraceMetadata {
    pub schema: String,
    pub platform: String,
    pub station_id: String,
    pub package_generation: Option<i64>,
    pub device_model: Option<String>,
    pub duration_ms: i64,
    pub lines_total: usize,
    pub malformed_lines: usize,
    pub user_fix_events: usize,
    pub raw_sensor_events: usize,
    pub raw_location_events: usize,
    pub steps_replayed: usize,
    pub baro_replayed: usize,
    pub radio_replayed: usize,
    pub imu_chunks_seen: usize,
    pub live_snapshots: usize,
    pub marks: usize,
    pub gt_checkpoints: usize,
    pub replayed_estimates: usize,
    pub seeded_from_initial_snapshot: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LiveVsReplayAgreement {
    pub floor_samples: usize,
    pub floor_matches: usize,
    pub floor_agreement_pct: Option<f64>,
    pub horizontal_samples: usize,
    pub ce50_m: Option<f64>,
    pub ce75_m: Option<f64>,
    pub ce95_m: Option<f64>,
    pub max_m: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Gate1FloorAccuracy {
    pub status: GateStatus,
    pub threshold_pct: f64,
    pub evaluated: usize,
    pub correct: usize,
    pub accuracy_pct: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Gate2FalseFlips {
    pub status: GateStatus,
    pub max_allowed: usize,
    pub same_floor_intervals: usize,
    pub false_floor_flips: usize,
    pub piston_spike_rejected_events: usize,
    pub baro_spikes_rejected_total: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Gate3HorizontalError {
    pub status: GateStatus,
    pub ce75_threshold_m: f64,
    pub evaluated: usize,
    pub ce50_m: Option<f64>,
    pub ce75_m: Option<f64>,
    pub ce95_m: Option<f64>,
    pub mean_m: Option<f64>,
    pub max_m: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Gate4TransitionLatency {
    pub status: GateStatus,
    pub max_threshold_s: f64,
    pub transitions_total: usize,
    pub transitions_matched: usize,
    pub missed_transitions: usize,
    pub median_s: Option<f64>,
    pub max_s: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayReport {
    pub metadata: TraceMetadata,
    pub live_vs_replay: LiveVsReplayAgreement,
    pub gate1_floor_accuracy: Gate1FloorAccuracy,
    pub gate2_false_flips: Gate2FalseFlips,
    pub gate3_horizontal_error: Gate3HorizontalError,
    pub gate4_transition_latency: Gate4TransitionLatency,
    pub all_applicable_gates_passed: bool,
}

#[derive(Debug, Clone)]
pub struct GtCheckpoint {
    pub elapsed_ms: i64,
    pub mark_seq: Option<usize>,
    pub label: Option<String>,
    pub floor_id: Option<String>,
    pub node_id: Option<u32>,
    pub x_m: Option<f64>,
    pub y_m: Option<f64>,
}

#[derive(Debug, Clone)]
struct LiveSnapshotRecord {
    elapsed_ms: i64,
    floor_id: Option<String>,
    x_m: Option<f64>,
    y_m: Option<f64>,
}

#[derive(Debug, Clone)]
struct ReplayedEstimate {
    elapsed_ms: i64,
    estimate: PositionEstimate,
}

#[derive(Debug, Clone)]
struct TraceRecord {
    kind: String,
    unix_ms: i64,
    monotonic_ms: i64,
    elapsed_ms: i64,
    raw: Value,
}

#[derive(Debug, Deserialize)]
struct PinLocation {
    node_id: Option<u32>,
    poi_id: Option<String>,
    x: Option<f32>,
    y: Option<f32>,
    lon: Option<f64>,
    lat: Option<f64>,
    level_id: Option<String>,
    #[serde(default)]
    exact_level: bool,
    max_distance_m: Option<f32>,
}

/// Parses optional ground-truth checkpoints from CSV text.
///
/// Supported schemas (auto-detected via optional header row):
/// - `elapsed_ms,floor_id,x_m,y_m[,label]`
/// - `mark_seq,floor_id,x_m,y_m[,label]`
pub fn parse_gt_csv(csv_text: &str) -> Result<Vec<GtCheckpoint>, String> {
    let mut by_mark_seq = false;
    let mut header_checked = false;
    let mut out = Vec::new();

    for (line_idx, raw_line) in csv_text.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split(',').map(str::trim).collect();
        if !header_checked {
            header_checked = true;
            let first = cols.first().copied().unwrap_or("").to_ascii_lowercase();
            if first == "elapsed_ms" {
                by_mark_seq = false;
                continue;
            }
            if first == "mark_seq" || first == "seq" {
                by_mark_seq = true;
                continue;
            }
        }
        if cols.len() < 2 {
            return Err(format!("gt-csv line {}: expected at least 2 columns", line_idx + 1));
        }
        let key: i64 = cols[0].parse().map_err(|_| format!("gt-csv line {}: invalid integer {:?}", line_idx + 1, cols[0]))?;
        let floor_id = (!cols[1].is_empty()).then(|| cols[1].to_owned());
        let x_m = cols.get(2).and_then(|s| if s.is_empty() { None } else { s.parse::<f64>().ok() }).filter(|v| v.is_finite());
        let y_m = cols.get(3).and_then(|s| if s.is_empty() { None } else { s.parse::<f64>().ok() }).filter(|v| v.is_finite());
        let label = cols.get(4).and_then(|s| if s.is_empty() { None } else { Some((*s).to_owned()) });

        if by_mark_seq {
            if key <= 0 {
                return Err(format!("gt-csv line {}: mark_seq must be >= 1", line_idx + 1));
            }
            out.push(GtCheckpoint { elapsed_ms: 0, mark_seq: Some(key as usize), label, floor_id, node_id: None, x_m, y_m });
        } else {
            out.push(GtCheckpoint { elapsed_ms: key.max(0), mark_seq: None, label, floor_id, node_id: None, x_m, y_m });
        }
    }

    Ok(out)
}

fn resolve_location_node(pkg: &LoadedPackage, loc: &PinLocation) -> Option<NodeIdx> {
    if let Some(id) = loc.node_id {
        return pkg.graph().node_index(id);
    }
    if let Some(id) = &loc.poi_id {
        let poi = pkg.pois().index_of(id)?;
        return Some(pkg.pois().get(poi).node);
    }
    let level_id = loc.level_id.as_deref()?;
    let level: LevelIdx = pkg.levels().index_of(level_id)?;
    let z_m = pkg.levels().get(level).z_m;
    let (x, y) = match (loc.x, loc.y, loc.lon, loc.lat) {
        (Some(x), Some(y), None, None) => (x, y),
        (None, None, Some(lon), Some(lat)) => {
            let [e, n, _] = pkg.projector().to_enu(lon, lat, z_m);
            (e as f32, n as f32)
        }
        _ => return None,
    };
    let scope = if loc.exact_level { LevelScope::Exact } else { LevelScope::Floor };
    let radius = loc.max_distance_m.unwrap_or(DEFAULT_SNAP_RADIUS_M);
    pkg.snap_xy(x, y, level, scope, radius).map(|snap| snap.node)
}

fn canonical_level_of(pkg: &LoadedPackage, level_id: &str) -> Option<LevelIdx> {
    let idx = pkg.levels().index_of(level_id)?;
    Some(pkg.levels().group_of(idx).canonical_level)
}

fn same_floor(pkg: &LoadedPackage, a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    match (canonical_level_of(pkg, a), canonical_level_of(pkg, b)) {
        (Some(ga), Some(gb)) => ga == gb,
        _ => false,
    }
}

fn percentile(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    if sorted.len() == 1 {
        return Some(sorted[0]);
    }
    let rank = (p.clamp(0.0, 100.0) / 100.0) * (sorted.len() - 1) as f64;
    let lo = rank.floor() as usize;
    let hi = rank.ceil() as usize;
    let frac = rank - lo as f64;
    Some(sorted[lo] * (1.0 - frac) + sorted[hi] * frac)
}

fn effective_ts(rec: &TraceRecord, last_engine_ts: Option<i64>) -> i64 {
    let uses_mono = last_engine_ts.is_some_and(|t| t > 0 && t < 1_000_000_000_000);
    if uses_mono && rec.monotonic_ms > 0 {
        rec.monotonic_ms
    } else if rec.unix_ms > 0 {
        rec.unix_ms
    } else if rec.monotonic_ms > 0 {
        rec.monotonic_ms
    } else {
        rec.elapsed_ms
    }
}

fn latest_estimate_at(timeline: &[ReplayedEstimate], elapsed_ms: i64) -> Option<&ReplayedEstimate> {
    let idx = timeline.partition_point(|r| r.elapsed_ms <= elapsed_ms);
    if idx > 0 {
        Some(&timeline[idx - 1])
    } else {
        None
    }
}

/// Replays a `knz-field-trace-v1` or `knz-field-trace-v2` JSONL string through a real
/// [`PositionEngine`] on `pkg` and returns the structured [`ReplayReport`].
///
/// Note: replay runs with an empty `GraphOverlayMask::new(pkg.graph())`, so live out-of-service
/// asset closures active during a walk may differ from offline replay.
pub fn replay_trace(pkg: &Arc<LoadedPackage>, trace_jsonl: &str, external_gt: &[GtCheckpoint]) -> ReplayReport {
    let mut meta = TraceMetadata::default();
    let mut records: Vec<TraceRecord> = Vec::new();
    let mut saw_radio_batch = false;

    for raw_line in trace_jsonl.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        meta.lines_total += 1;
        let val: Value = match serde_json::from_str::<Value>(trimmed) {
            Ok(v) if v.is_object() => v,
            _ => {
                meta.malformed_lines += 1;
                continue;
            }
        };
        let kind = val.get("type").and_then(Value::as_str).unwrap_or("").to_owned();
        if kind.is_empty() {
            meta.malformed_lines += 1;
            continue;
        }
        let unix_ms = val.get("unix_ms").and_then(Value::as_i64).unwrap_or(0);
        let monotonic_ms = val.get("monotonic_ms").and_then(Value::as_i64).unwrap_or(0);
        let elapsed_ms = val.get("elapsed_ms").and_then(Value::as_i64).unwrap_or(0);
        if elapsed_ms > meta.duration_ms {
            meta.duration_ms = elapsed_ms;
        }
        if kind == "raw_sensors" && val.get("radio_batch").and_then(Value::as_array).is_some_and(|a| !a.is_empty()) {
            saw_radio_batch = true;
        }
        records.push(TraceRecord { kind, unix_ms, monotonic_ms, elapsed_ms, raw: val });
    }

    struct ReplayTimeline {
        entries: Vec<ReplayedEstimate>,
        last_engine_ts: Option<i64>,
        piston_spike_rejected_events: usize,
        max_spikes_rejected_total: u32,
    }
    impl ReplayTimeline {
        fn push(&mut self, elapsed_ms: i64, est: PositionEstimate) {
            self.last_engine_ts = Some(est.timestamp_ms);
            if let Some(baro) = est.baro {
                if baro.piston_spike_rejected {
                    self.piston_spike_rejected_events += 1;
                }
                self.max_spikes_rejected_total = self.max_spikes_rejected_total.max(baro.spikes_rejected_total);
            }
            self.entries.push(ReplayedEstimate { elapsed_ms, estimate: est });
        }
    }

    let mask = GraphOverlayMask::new(pkg.graph());
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    let mut tl = ReplayTimeline {
        entries: Vec::new(),
        last_engine_ts: None,
        piston_spike_rejected_events: 0,
        max_spikes_rejected_total: 0,
    };
    let mut live_snapshots: Vec<LiveSnapshotRecord> = Vec::new();
    let mut mark_elapsed_by_seq: HashMap<usize, i64> = HashMap::new();
    let mut gt_checkpoints: Vec<GtCheckpoint> = Vec::new();
    let mut last_v1_baro_kpa: Option<f64> = None;
    let mut last_v1_baro_elapsed: i64 = -10_000;
    let mut impulse_detector = ReplayElevatorImpulseDetector::default();
    let mut last_imu_ts_ms: Option<i64> = None;

    for rec in &records {
        match rec.kind.as_str() {
            "header" => {
                if let Some(s) = rec.raw.get("schema").and_then(Value::as_str) {
                    meta.schema = s.to_owned();
                }
                if let Some(p) = rec.raw.get("platform").and_then(Value::as_str) {
                    meta.platform = p.to_owned();
                }
                if let Some(st) = rec.raw.get("station_id").and_then(Value::as_str) {
                    meta.station_id = st.to_owned();
                }
                meta.package_generation = rec.raw.get("package_generation").and_then(Value::as_i64);
                meta.device_model = rec.raw.get("device_model").and_then(Value::as_str).map(ToOwned::to_owned);
            }
            "user_fix" => {
                meta.user_fix_events += 1;
                let fix_kind = rec.raw.get("kind").and_then(Value::as_str).unwrap_or("");
                let payload = rec.raw.get("payload").cloned().unwrap_or(Value::Null);
                let ts = payload.get("timestamp_ms").and_then(Value::as_i64).unwrap_or_else(|| effective_ts(rec, tl.last_engine_ts));
                match fix_kind {
                    "pin" => {
                        if let Some(at_val) = payload.get("at") {
                            if let Ok(loc) = serde_json::from_value::<PinLocation>(at_val.clone()) {
                                if let Some(node) = resolve_location_node(pkg, &loc) {
                                    let est = engine.pin_node(&mask, node, ts);
                                    tl.push(rec.elapsed_ms, est);
                                }
                            }
                        }
                    }
                    "quick_pick" => {
                        let poi_id = payload.get("poi_id").and_then(Value::as_str);
                        let node_id = payload.get("node_id").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok());
                        if let Ok(est) = engine.quick_pick(&mask, poi_id, node_id, ts) {
                            tl.push(rec.elapsed_ms, est);
                        }
                    }
                    "scan_anchor" => {
                        let raw_payload = payload.get("payload").and_then(Value::as_str);
                        let raw_code = payload.get("code").and_then(Value::as_str);
                        let effective = match (raw_payload, raw_code) {
                            (Some(p), None) => Some(p.to_owned()),
                            (None, Some(c)) => {
                                let trimmed = c.trim();
                                if trimmed.contains("://") {
                                    Some(trimmed.to_owned())
                                } else {
                                    Some(format!("code:{trimmed}"))
                                }
                            }
                            _ => None,
                        };
                        let current_level_id = payload.get("current_level_id").and_then(Value::as_str);
                        let pressure_hpa = payload.get("pressure_hpa").and_then(Value::as_f64).map(|v| v as f32);
                        if let Some(eff) = effective {
                            if let Ok((_, est)) = engine.scan_anchor_with_level(&mask, &eff, ts, pressure_hpa, current_level_id) {
                                tl.push(rec.elapsed_ms, est);
                            }
                        }
                    }
                    "confirm_floor" => {
                        if let Some(level_id) = payload.get("level_id").and_then(Value::as_str) {
                            let via_edge = payload.get("via_edge_id").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok());
                            let pressure_hpa = payload.get("pressure_hpa").and_then(Value::as_f64).map(|v| v as f32);
                            if let Ok(est) = engine.confirm_floor(&mask, level_id, via_edge, ts, pressure_hpa) {
                                tl.push(rec.elapsed_ms, est);
                            }
                        }
                    }
                    "confirm_zone" => {
                        let zone_paid = match payload.get("zone").and_then(Value::as_str) {
                            Some("inside") => Some(true),
                            Some("outside") => Some(false),
                            _ => None,
                        };
                        let paid_field = payload.get("paid").and_then(Value::as_bool);
                        let zone_id = payload.get("zone_id").and_then(Value::as_str);
                        let paid = zone_paid.or(paid_field).or_else(|| zone_id.map(|id| !id.is_empty()));
                        if let Some(paid) = paid {
                            if let Ok(est) = engine.confirm_zone(&mask, paid, zone_id, ts) {
                                tl.push(rec.elapsed_ms, est);
                            }
                        }
                    }
                    "clear" => {
                        engine.reset();
                        impulse_detector.reset();
                        last_imu_ts_ms = None;
                        tl.last_engine_ts = None;
                    }
                    _ => {}
                }
            }
            "raw_sensors" => {
                meta.raw_sensor_events += 1;

                enum SensorInput {
                    Baro(BaroSample),
                    Step(PdrStep),
                    Radio(RadioObservation),
                }
                // Match `knz-ffi` equal-timestamp ordering: baro (0) -> steps (1) -> radio (2).
                let mut inputs: Vec<(i64, u8, SensorInput)> = Vec::new();

                let mut had_baro_batch = false;
                if let Some(baros) = rec.raw.get("baro_batch").and_then(Value::as_array) {
                    for b in baros {
                        if let Ok(sample) = serde_json::from_value::<BaroSample>(b.clone()) {
                            had_baro_batch = true;
                            inputs.push((sample.timestamp_ms, 0, SensorInput::Baro(sample)));
                        }
                    }
                }
                // v1 fallback: synthesize BaroSample from scalar baro_kpa when baro_batch is absent.
                if !had_baro_batch {
                    if let Some(kpa) = rec.raw.get("baro_kpa").and_then(Value::as_f64).filter(|v| v.is_finite() && *v > 0.0) {
                        let changed = last_v1_baro_kpa.is_none_or(|prev| (prev - kpa).abs() > 1e-6);
                        let due = rec.elapsed_ms.saturating_sub(last_v1_baro_elapsed) >= 1_000;
                        if changed || due {
                            let ts = effective_ts(rec, tl.last_engine_ts);
                            inputs.push((ts, 0, SensorInput::Baro(BaroSample { timestamp_ms: ts, pressure_hpa: (kpa * 10.0) as f32 })));
                            last_v1_baro_kpa = Some(kpa);
                            last_v1_baro_elapsed = rec.elapsed_ms;
                        }
                    }
                }
                if let Some(steps) = rec.raw.get("steps_batch").and_then(Value::as_array) {
                    for s in steps {
                        if let Ok(step) = serde_json::from_value::<PdrStep>(s.clone()) {
                            impulse_detector.note_step(step.timestamp_ms);
                            inputs.push((step.timestamp_ms, 1, SensorInput::Step(step)));
                        }
                    }
                }
                if let Some(radios) = rec.raw.get("radio_batch").and_then(Value::as_array) {
                    for r in radios {
                        if let Ok(obs) = serde_json::from_value::<RadioObservation>(r.clone()) {
                            inputs.push((obs.timestamp_ms, 2, SensorInput::Radio(obs)));
                        }
                    }
                }

                // Stable chronological order within the flush batch (baro -> steps -> radio on ties).
                inputs.sort_by_key(|(ts, rank, _)| (*ts, *rank));

                // Detect sustained vertical elevator acceleration impulses from v2 50 Hz `imu_chunks`
                // (`[dt_ms, ax_g, ay_g, az_g, gx, gy, gz, lin_az_g]`) BEFORE feeding baro samples.
                if let Some(chunks) = rec.raw.get("imu_chunks").and_then(Value::as_array) {
                    meta.imu_chunks_seen += chunks.len();
                    if !chunks.is_empty() {
                        let total_dt_ms: f64 = chunks
                            .iter()
                            .filter_map(|c| c.as_array().and_then(|a| a.first()).and_then(Value::as_f64))
                            .filter(|d| d.is_finite() && *d >= 0.0)
                            .sum();
                        let rec_ts = effective_ts(rec, tl.last_engine_ts);
                        let batch_end_ts = inputs.last().map_or(rec_ts, |(ts, _, _)| rec_ts.max(*ts));
                        let mut chunk_ts = last_imu_ts_ms
                            .filter(|&prev| batch_end_ts.saturating_sub(prev) <= 2_000 && prev <= batch_end_ts)
                            .unwrap_or_else(|| batch_end_ts.saturating_sub(total_dt_ms.round() as i64));
                        for chunk in chunks {
                            let Some(arr) = chunk.as_array() else { continue };
                            let dt_ms = arr.first().and_then(Value::as_f64).filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(20.0);
                            let step_dt = dt_ms.round() as i64;
                            if step_dt > 0 {
                                chunk_ts = chunk_ts.saturating_add(step_dt);
                            } else if last_imu_ts_ms.is_some() {
                                chunk_ts = chunk_ts.saturating_add(20);
                            }
                            if let Some(lin_az_g) = arr.get(7).and_then(Value::as_f64).filter(|v| v.is_finite()) {
                                if impulse_detector.update(chunk_ts, lin_az_g * GRAVITY_MPS2) {
                                    engine.note_elevator_impulse(chunk_ts);
                                }
                            }
                        }
                        last_imu_ts_ms = Some(chunk_ts);
                    }
                }
                for (_, _, input) in inputs {
                    let est = match input {
                        SensorInput::Baro(b) => {
                            meta.baro_replayed += 1;
                            engine.on_barometer(&mask, b)
                        }
                        SensorInput::Step(s) => {
                            meta.steps_replayed += 1;
                            engine.on_step(&mask, s)
                        }
                        SensorInput::Radio(r) => {
                            meta.radio_replayed += 1;
                            engine.on_radio(&mask, &r)
                        }
                    };
                    if let Some(est) = est {
                        tl.push(rec.elapsed_ms, est);
                    }
                }
            }
            "raw_location" => {
                meta.raw_location_events += 1;
                if !saw_radio_batch {
                    let lat = rec.raw.get("lat").and_then(Value::as_f64);
                    let lon = rec.raw.get("lon").and_then(Value::as_f64);
                    let acc = rec.raw.get("horizontal_accuracy_m").and_then(Value::as_f64);
                    if let (Some(lat), Some(lon), Some(acc)) = (lat, lon, acc) {
                        if lat.is_finite() && lon.is_finite() && acc.is_finite() && acc > 0.0 && acc <= 30.0 {
                            let floor_level = rec.raw.get("floor_level").and_then(Value::as_i64).and_then(|v| i32::try_from(v).ok());
                            let heading_deg = rec.raw.get("course_deg").and_then(Value::as_f64).filter(|v| v.is_finite() && *v >= 0.0).map(|v| v as f32);
                            let ts = effective_ts(rec, tl.last_engine_ts);
                            let obs = RadioObservation {
                                timestamp_ms: ts,
                                lon,
                                lat,
                                accuracy_m: acc as f32,
                                level_id: None,
                                floor_level,
                                source: if floor_level.is_some() { RadioSource::AppleIndoor } else { RadioSource::GnssOutdoor },
                                heading_deg,
                            };
                            meta.radio_replayed += 1;
                            if let Some(est) = engine.on_radio(&mask, &obs) {
                                tl.push(rec.elapsed_ms, est);
                            }
                        }
                    }
                }
            }
            "engine_snapshot" => {
                meta.live_snapshots += 1;
                let floor_id = rec.raw.get("floor_id").and_then(Value::as_str).map(ToOwned::to_owned);
                let x_m = rec.raw.get("x_m").and_then(Value::as_f64).filter(|v| v.is_finite());
                let y_m = rec.raw.get("y_m").and_then(Value::as_f64).filter(|v| v.is_finite());

                // Seed once from the first valid `engine_snapshot` when recording started after an
                // existing pin (no preceding `user_fix` on v2, or v1 traces without `user_fix`).
                // Prefer `pin_node` via snapshot `node_id`, falling back to `pin_point`.
                if meta.user_fix_events == 0 && engine.estimate().is_none() {
                    let ts = effective_ts(rec, tl.last_engine_ts);
                    let seeded_est = rec
                        .raw
                        .get("node_id")
                        .and_then(Value::as_u64)
                        .and_then(|v| u32::try_from(v).ok())
                        .and_then(|ext| pkg.graph().node_index(ext))
                        .map(|node_idx| engine.pin_node(&mask, node_idx, ts))
                        .or_else(|| {
                            let (Some(fid), Some(x), Some(y)) = (floor_id.as_deref(), x_m, y_m) else { return None };
                            let level = pkg.levels().index_of(fid)?;
                            engine.pin_point(&mask, [x as f32, y as f32], level, ts).ok()
                        });
                    if let Some(est) = seeded_est {
                        meta.seeded_from_initial_snapshot = true;
                        tl.push(rec.elapsed_ms, est);
                    }
                }

                live_snapshots.push(LiveSnapshotRecord { elapsed_ms: rec.elapsed_ms, floor_id, x_m, y_m });
            }
            "mark" => {
                meta.marks += 1;
                let seq = rec.raw.get("seq").and_then(Value::as_u64).map(|v| v as usize);
                if let Some(s) = seq {
                    mark_elapsed_by_seq.insert(s, rec.elapsed_ms);
                }
                let gt_label = rec.raw.get("gt_label").and_then(Value::as_str).map(ToOwned::to_owned);
                let gt_node_id = rec.raw.get("gt_node_id").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok());
                let gt_floor_id = rec.raw.get("gt_floor_id").and_then(Value::as_str).map(ToOwned::to_owned);
                let gt_x_m = rec.raw.get("gt_x_m").and_then(Value::as_f64).filter(|v| v.is_finite());
                let gt_y_m = rec.raw.get("gt_y_m").and_then(Value::as_f64).filter(|v| v.is_finite());
                if gt_floor_id.is_some() || gt_node_id.is_some() || (gt_x_m.is_some() && gt_y_m.is_some()) {
                    gt_checkpoints.push(GtCheckpoint {
                        elapsed_ms: rec.elapsed_ms,
                        mark_seq: seq,
                        label: gt_label.or_else(|| rec.raw.get("label").and_then(Value::as_str).map(ToOwned::to_owned)),
                        floor_id: gt_floor_id,
                        node_id: gt_node_id,
                        x_m: gt_x_m,
                        y_m: gt_y_m,
                    });
                }
            }
            _ => {}
        }
    }

    // Merge external `--gt-csv` checkpoints (resolving `mark_seq` against trace marks).
    for ext in external_gt {
        let mut cp = ext.clone();
        if let Some(seq) = cp.mark_seq {
            if let Some(&elapsed) = mark_elapsed_by_seq.get(&seq) {
                cp.elapsed_ms = elapsed;
            } else {
                continue;
            }
            if let Some(existing) = gt_checkpoints.iter_mut().find(|g| g.mark_seq == Some(seq)) {
                if cp.floor_id.is_some() {
                    existing.floor_id = cp.floor_id;
                }
                if cp.x_m.is_some() {
                    existing.x_m = cp.x_m;
                }
                if cp.y_m.is_some() {
                    existing.y_m = cp.y_m;
                }
                if cp.label.is_some() {
                    existing.label = cp.label;
                }
                continue;
            }
        }
        gt_checkpoints.push(cp);
    }

    // Resolve `gt_node_id` into floor + (x_m, y_m) when explicit values weren't supplied.
    for cp in &mut gt_checkpoints {
        if let Some(node_ext) = cp.node_id {
            if let Some(node_idx) = pkg.graph().node_index(node_ext) {
                let xyz = pkg.graph().node_xyz(node_idx);
                if cp.x_m.is_none() {
                    cp.x_m = Some(f64::from(xyz[0]));
                }
                if cp.y_m.is_none() {
                    cp.y_m = Some(f64::from(xyz[1]));
                }
                if cp.floor_id.is_none() {
                    let level = pkg.graph().node_level(node_idx);
                    cp.floor_id = Some(pkg.levels().get(level).level_id.clone());
                }
            }
        }
    }
    gt_checkpoints.sort_by_key(|cp| cp.elapsed_ms);

    let timeline = tl.entries;
    let piston_spike_rejected_events = tl.piston_spike_rejected_events;
    let mut max_spikes_rejected_total = tl.max_spikes_rejected_total;

    meta.gt_checkpoints = gt_checkpoints.len();
    meta.replayed_estimates = timeline.len();
    max_spikes_rejected_total = max_spikes_rejected_total.max(engine.stats().spikes_rejected);

    // Live-vs-replay agreement across recorded engine snapshots.
    let mut live_floor_samples = 0usize;
    let mut live_floor_matches = 0usize;
    let mut live_horiz_errs: Vec<f64> = Vec::new();
    for snap in &live_snapshots {
        let Some(rep) = latest_estimate_at(&timeline, snap.elapsed_ms) else { continue };
        if let Some(live_floor) = snap.floor_id.as_deref() {
            live_floor_samples += 1;
            if same_floor(pkg, live_floor, &rep.estimate.level_id) {
                live_floor_matches += 1;
            }
        }
        if let (Some(lx), Some(ly)) = (snap.x_m, snap.y_m) {
            let err = (f64::from(rep.estimate.xyz[0]) - lx).hypot(f64::from(rep.estimate.xyz[1]) - ly);
            if err.is_finite() {
                live_horiz_errs.push(err);
            }
        }
    }
    live_horiz_errs.sort_by(|a, b| a.total_cmp(b));
    let live_vs_replay = LiveVsReplayAgreement {
        floor_samples: live_floor_samples,
        floor_matches: live_floor_matches,
        floor_agreement_pct: if live_floor_samples > 0 { Some(100.0 * live_floor_matches as f64 / live_floor_samples as f64) } else { None },
        horizontal_samples: live_horiz_errs.len(),
        ce50_m: percentile(&live_horiz_errs, 50.0),
        ce75_m: percentile(&live_horiz_errs, 75.0),
        ce95_m: percentile(&live_horiz_errs, 95.0),
        max_m: live_horiz_errs.last().copied(),
    };

    // Gate 1: Floor Accuracy (>= 99.0%)
    let mut g1_eval = 0usize;
    let mut g1_correct = 0usize;
    for cp in &gt_checkpoints {
        let Some(gt_floor) = cp.floor_id.as_deref() else { continue };
        g1_eval += 1;
        if let Some(rep) = latest_estimate_at(&timeline, cp.elapsed_ms) {
            if same_floor(pkg, gt_floor, &rep.estimate.level_id) {
                g1_correct += 1;
            }
        }
    }
    let g1_acc = if g1_eval > 0 { Some(100.0 * g1_correct as f64 / g1_eval as f64) } else { None };
    let g1_status = match g1_acc {
        Some(acc) if acc >= GATE1_FLOOR_ACC_MIN_PCT => GateStatus::Pass,
        Some(_) => GateStatus::Fail,
        None => GateStatus::NotApplicable,
    };
    let gate1 = Gate1FloorAccuracy {
        status: g1_status,
        threshold_pct: GATE1_FLOOR_ACC_MIN_PCT,
        evaluated: g1_eval,
        correct: g1_correct,
        accuracy_pct: g1_acc,
    };

    // Gate 2: Piston / False Floor Flips (0 false flips between consecutive same-floor GT checkpoints)
    let mut same_floor_intervals = 0usize;
    let mut false_floor_flips = 0usize;
    let floor_gts: Vec<&GtCheckpoint> = gt_checkpoints.iter().filter(|cp| cp.floor_id.is_some()).collect();
    for win in floor_gts.windows(2) {
        let (a, b) = (win[0], win[1]);
        let (fa, fb) = (a.floor_id.as_deref().unwrap(), b.floor_id.as_deref().unwrap());
        if a.elapsed_ms >= b.elapsed_ms || !same_floor(pkg, fa, fb) {
            continue;
        }
        same_floor_intervals += 1;
        let mut on_expected = true;
        for tick in timeline.iter().filter(|t| t.elapsed_ms >= a.elapsed_ms && t.elapsed_ms <= b.elapsed_ms) {
            let matches = same_floor(pkg, fa, &tick.estimate.level_id);
            if !matches && on_expected {
                false_floor_flips += 1;
            }
            on_expected = matches;
        }
    }
    let g2_status = if same_floor_intervals == 0 {
        GateStatus::NotApplicable
    } else if false_floor_flips == 0 {
        GateStatus::Pass
    } else {
        GateStatus::Fail
    };
    let gate2 = Gate2FalseFlips {
        status: g2_status,
        max_allowed: 0,
        same_floor_intervals,
        false_floor_flips,
        piston_spike_rejected_events,
        baro_spikes_rejected_total: max_spikes_rejected_total,
    };

    // Gate 3: Horizontal Error (CE50, CE75 <= 2.0 m, CE95)
    let mut gt_horiz_errs: Vec<f64> = Vec::new();
    for cp in &gt_checkpoints {
        let (Some(gx), Some(gy)) = (cp.x_m, cp.y_m) else { continue };
        let Some(rep) = latest_estimate_at(&timeline, cp.elapsed_ms) else { continue };
        let err = (f64::from(rep.estimate.xyz[0]) - gx).hypot(f64::from(rep.estimate.xyz[1]) - gy);
        if err.is_finite() {
            gt_horiz_errs.push(err);
        }
    }
    gt_horiz_errs.sort_by(|a, b| a.total_cmp(b));
    let g3_ce50 = percentile(&gt_horiz_errs, 50.0);
    let g3_ce75 = percentile(&gt_horiz_errs, 75.0);
    let g3_ce95 = percentile(&gt_horiz_errs, 95.0);
    let g3_mean = if gt_horiz_errs.is_empty() { None } else { Some(gt_horiz_errs.iter().sum::<f64>() / gt_horiz_errs.len() as f64) };
    let g3_max = gt_horiz_errs.last().copied();
    let g3_status = match g3_ce75 {
        Some(ce75) if ce75 <= GATE3_CE75_MAX_M => GateStatus::Pass,
        Some(_) => GateStatus::Fail,
        None => GateStatus::NotApplicable,
    };
    let gate3 = Gate3HorizontalError {
        status: g3_status,
        ce75_threshold_m: GATE3_CE75_MAX_M,
        evaluated: gt_horiz_errs.len(),
        ce50_m: g3_ce50,
        ce75_m: g3_ce75,
        ce95_m: g3_ce95,
        mean_m: g3_mean,
        max_m: g3_max,
    };

    // Gate 4: Floor Transition Latency (<= 3.0 s)
    let mut transitions_total = 0usize;
    let mut missed_transitions = 0usize;
    let mut latencies_s: Vec<f64> = Vec::new();
    for win in floor_gts.windows(2) {
        let (a, b) = (win[0], win[1]);
        let (fa, fb) = (a.floor_id.as_deref().unwrap(), b.floor_id.as_deref().unwrap());
        if a.elapsed_ms >= b.elapsed_ms || same_floor(pkg, fa, fb) {
            continue;
        }
        transitions_total += 1;
        let window_end = b.elapsed_ms.saturating_add(TRANSITION_LOOKAHEAD_MS);
        // Start searching after the last tick still on departure floor `fa` (up to arrival `b`),
        // so an earlier transient flip near `a` cannot be misread as the genuine transition lock.
        let search_after_ms = timeline
            .iter()
            .filter(|t| t.elapsed_ms >= a.elapsed_ms && t.elapsed_ms <= b.elapsed_ms && same_floor(pkg, fa, &t.estimate.level_id))
            .map(|t| t.elapsed_ms)
            .next_back()
            .unwrap_or(a.elapsed_ms);
        let first_lock = timeline.iter().find(|t| {
            t.elapsed_ms > search_after_ms
                && t.elapsed_ms <= window_end
                && same_floor(pkg, fb, &t.estimate.level_id)
                && t.estimate.floor_locked
        });
        match first_lock {
            Some(tick) => {
                let lat_ms = tick.elapsed_ms.saturating_sub(b.elapsed_ms).max(0);
                latencies_s.push(lat_ms as f64 / 1000.0);
            }
            None => missed_transitions += 1,
        }
    }
    latencies_s.sort_by(|a, b| a.total_cmp(b));
    let g4_median = percentile(&latencies_s, 50.0);
    let g4_max = latencies_s.last().copied();
    let g4_status = if transitions_total == 0 {
        GateStatus::NotApplicable
    } else if missed_transitions == 0 && g4_max.is_some_and(|m| m <= GATE4_TRANSITION_MAX_S) {
        GateStatus::Pass
    } else {
        GateStatus::Fail
    };
    let gate4 = Gate4TransitionLatency {
        status: g4_status,
        max_threshold_s: GATE4_TRANSITION_MAX_S,
        transitions_total,
        transitions_matched: latencies_s.len(),
        missed_transitions,
        median_s: g4_median,
        max_s: g4_max,
    };

    let all_applicable_gates_passed = [
        &gate1.status,
        &gate2.status,
        &gate3.status,
        &gate4.status,
    ]
    .into_iter()
    .all(|s| *s != GateStatus::Fail);

    ReplayReport {
        metadata: meta,
        live_vs_replay,
        gate1_floor_accuracy: gate1,
        gate2_false_flips: gate2,
        gate3_horizontal_error: gate3,
        gate4_transition_latency: gate4,
        all_applicable_gates_passed,
    }
}

pub fn format_human_report(r: &ReplayReport) -> String {
    let mut out = String::new();
    let m = &r.metadata;
    out.push_str("=== knz_trace_replay ===\n");
    out.push_str(&format!(
        "Schema: {} | Platform: {} | Station: {} | Duration: {:.1}s\n",
        if m.schema.is_empty() { "unknown" } else { &m.schema },
        if m.platform.is_empty() { "unknown" } else { &m.platform },
        if m.station_id.is_empty() { "unknown" } else { &m.station_id },
        m.duration_ms as f64 / 1000.0
    ));
    out.push_str(&format!(
        "Events: user_fix={} raw_sensors={} (steps={}, baro={}, radio={}, imu_chunks={}) raw_loc={} snapshots={} marks={} gt={} malformed={}\n",
        m.user_fix_events,
        m.raw_sensor_events,
        m.steps_replayed,
        m.baro_replayed,
        m.radio_replayed,
        m.imu_chunks_seen,
        m.raw_location_events,
        m.live_snapshots,
        m.marks,
        m.gt_checkpoints,
        m.malformed_lines
    ));
    out.push_str(&format!("Replayed estimates: {}\n\n", m.replayed_estimates));

    out.push_str("| Gate | Metric | Result | Target | Status |\n");
    out.push_str("|---|---|---|---|---|\n");

    let g1_val = r.gate1_floor_accuracy.accuracy_pct.map_or_else(|| "—".to_owned(), |v| format!("{v:.2}% ({}/{})", r.gate1_floor_accuracy.correct, r.gate1_floor_accuracy.evaluated));
    out.push_str(&format!(
        "| Gate 1 | Floor Accuracy | {g1_val} | >= {:.1}% | {} |\n",
        r.gate1_floor_accuracy.threshold_pct,
        r.gate1_floor_accuracy.status.as_display()
    ));

    let g2_val = format!(
        "{} flips ({} intervals; baro spikes rejected: {})",
        r.gate2_false_flips.false_floor_flips,
        r.gate2_false_flips.same_floor_intervals,
        r.gate2_false_flips.baro_spikes_rejected_total
    );
    out.push_str(&format!(
        "| Gate 2 | False Floor Flips | {g2_val} | {} | {} |\n",
        r.gate2_false_flips.max_allowed,
        r.gate2_false_flips.status.as_display()
    ));

    let g3_val = match (r.gate3_horizontal_error.ce50_m, r.gate3_horizontal_error.ce75_m, r.gate3_horizontal_error.ce95_m) {
        (Some(c50), Some(c75), Some(c95)) => format!("CE50={c50:.2}m CE75={c75:.2}m CE95={c95:.2}m (n={})", r.gate3_horizontal_error.evaluated),
        _ => "—".to_owned(),
    };
    out.push_str(&format!(
        "| Gate 3 | Horizontal Error | {g3_val} | CE75 <= {:.1}m | {} |\n",
        r.gate3_horizontal_error.ce75_threshold_m,
        r.gate3_horizontal_error.status.as_display()
    ));

    let g4_val = match (r.gate4_transition_latency.median_s, r.gate4_transition_latency.max_s) {
        (Some(med), Some(mx)) => format!("median={med:.2}s max={mx:.2}s (missed={}/{})", r.gate4_transition_latency.missed_transitions, r.gate4_transition_latency.transitions_total),
        _ if r.gate4_transition_latency.transitions_total > 0 => format!("missed={}/{}", r.gate4_transition_latency.missed_transitions, r.gate4_transition_latency.transitions_total),
        _ => "—".to_owned(),
    };
    out.push_str(&format!(
        "| Gate 4 | Floor Transition Latency | {g4_val} | <= {:.1}s | {} |\n",
        r.gate4_transition_latency.max_threshold_s,
        r.gate4_transition_latency.status.as_display()
    ));

    let lvr = &r.live_vs_replay;
    let lvr_floor = lvr.floor_agreement_pct.map_or_else(|| "—".to_owned(), |v| format!("{v:.2}% ({}/{})", lvr.floor_matches, lvr.floor_samples));
    let lvr_horiz = match (lvr.ce50_m, lvr.ce75_m, lvr.max_m) {
        (Some(c50), Some(c75), Some(mx)) => format!("CE50={c50:.2}m CE75={c75:.2}m max={mx:.2}m (n={})", lvr.horizontal_samples),
        _ => "—".to_owned(),
    };
    out.push_str(&format!("\nLive-vs-Replay agreement: floor={lvr_floor} | horiz={lvr_horiz}\n"));
    out
}

struct CliArgs {
    trace_path: String,
    package_path: String,
    json: bool,
    gt_csv: Option<String>,
}

fn parse_cli_args<I: IntoIterator<Item = String>>(args: I) -> Result<CliArgs, String> {
    let mut positional: Vec<String> = Vec::new();
    let mut json = false;
    let mut gt_csv: Option<String> = None;
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--gt-csv" => {
                let path = it.next().ok_or_else(|| "--gt-csv requires a file path".to_owned())?;
                gt_csv = Some(path);
            }
            "-h" | "--help" => return Err(String::new()),
            other if other.starts_with('-') => return Err(format!("unknown flag: {other}")),
            _ => positional.push(arg),
        }
    }
    if positional.len() != 2 {
        return Err("expected <trace.jsonl> <station.knznav>".to_owned());
    }
    Ok(CliArgs { trace_path: positional.remove(0), package_path: positional.remove(0), json, gt_csv })
}

fn main() -> ExitCode {
    let args = match parse_cli_args(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(msg) => {
            if !msg.is_empty() {
                eprintln!("error: {msg}");
            }
            eprintln!("usage: knz_trace_replay <trace.jsonl> <station.knznav> [--json] [--gt-csv <checkpoints.csv>]");
            return ExitCode::from(2);
        }
    };

    let trace_text = match std::fs::read_to_string(&args.trace_path) {
        Ok(t) => t,
        Err(err) => {
            eprintln!("error: cannot read trace ({})", err.kind());
            return ExitCode::from(2);
        }
    };
    let pkg_bytes = match std::fs::read(&args.package_path) {
        Ok(b) => b,
        Err(err) => {
            eprintln!("error: cannot read package ({})", err.kind());
            return ExitCode::from(2);
        }
    };
    let options = OpenOptions { verify: Verify::Full, ..OpenOptions::default() };
    let pkg = match LoadedPackage::from_vec(pkg_bytes, &options) {
        Ok(p) => Arc::new(p),
        Err(err) => {
            eprintln!("error: cannot open package ({})", err.code());
            return ExitCode::from(2);
        }
    };

    let external_gt = match args.gt_csv {
        Some(path) => match std::fs::read_to_string(&path) {
            Ok(csv) => match parse_gt_csv(&csv) {
                Ok(gt) => gt,
                Err(err) => {
                    eprintln!("error: {err}");
                    return ExitCode::from(2);
                }
            },
            Err(err) => {
                eprintln!("error: cannot read gt-csv ({})", err.kind());
                return ExitCode::from(2);
            }
        },
        None => Vec::new(),
    };

    let report = replay_trace(&pkg, &trace_text, &external_gt);
    if args.json {
        match serde_json::to_string_pretty(&report) {
            Ok(s) => println!("{s}"),
            Err(err) => {
                eprintln!("error: failed to serialize report: {err}");
                return ExitCode::from(2);
            }
        }
    } else {
        print!("{}", format_human_report(&report));
    }

    if report.all_applicable_gates_passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
