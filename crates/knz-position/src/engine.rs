//! The positioning engine: one traveller, one pinned package, all tiers.
//!
//! The engine does not own the overlay. Every call takes the session's
//! [`GraphOverlayMask`] so the HMM sees outages and escalator flips the
//! moment the router does, and so every estimate's [`Fence`] names the
//! exact `(package_generation, overlay_revision)` it was computed under.
//!
//! # Floor lock
//!
//! The reported storey is a lock, not an argmax. It moves only when
//! - a Tier 0 fix (pin, quick-pick, anchor, scrub) says so, or
//! - the HMM puts at least `floor_switch_mass` of its posterior on another
//!   storey for `floor_switch_ticks` consecutive updates (which it can only
//!   do by riding or climbing a real connector), **and** the filtered
//!   barometer is out of quarantine and agrees with that storey's height.
//!
//! A train-piston wave therefore has to beat both the barometer filter and
//! the topology to move the lock, and the barometer filter alone is built
//! to stop it.
//!
//! # Barometer divergence
//!
//! PDR drift can leave every state further from the connector the
//! traveller actually took than the HMM's branch radius. The barometer then
//! reports a height that no state can follow. When the best state stays
//! more than `branch_gate_m` off the settled barometric height for
//! `divergence_ms` of consecutive updates (after a confirmed transition, or
//! during a slow stair or escalator climb the transition detector never
//! flags), the engine reseeds once on the far ends of the nearest vertical
//! connectors leaving the locked storey that reach that height (or, if none
//! does, leaving the beam's own storey), and reports a reduced floor
//! confidence until the beam agrees with the barometer again, the lock
//! moves, or a radio fix relocalises the beam. The floor lock still moves
//! only through the usual mass and barometer checks.

use std::sync::Arc;

use knz_core::guidance::GuidedRoute;
use knz_core::nav::VerticalMode;
use knz_core::package::levels::{GroupIdx, LevelIdx};
use knz_core::package::LoadedPackage;
use knz_core::routing::graph::{ConnectorKind, EdgeIdx, NodeIdx, NodeKind, ZoneIdx, UNPAID_ZONE};
use knz_core::routing::overlay::GraphOverlayMask;
use knz_core::routing::spatial::LevelScope;
use knz_core::routing::Fence;
use knz_core::search::category::PoiCategory;
use serde::{Deserialize, Serialize};

use crate::anchors::{self, AnchorMatch, AnchorRegistry, ResolvedAnchor};
use crate::baro::{height_above_m, plausible_hpa, BaroConfig, BaroOutput, BarometerFilter};
use crate::heading::{angle_diff_deg, HeadingFilter};
use crate::hmm::{Ctx, Hmm, HmmConfig, ModeCluster, Summary};
use crate::radio::{
    resolve_floor_level, to_lon_lat, to_xy, BeaconSpec, BleBeaconProvider, BleScan, PositioningProvider, RadioObservation, RadioSource, RttAccessPoint,
    RttScan, WifiRttProvider,
};
use crate::topology::{EdgeGate, Motion, Topology};
use crate::types::{BaroSample, BaroTelemetry, PdrStep, PositionError, PositionEstimate, RadioTelemetry, RadioVerdict, Tier};
use crate::vertical::{BeamVerticalInfo, NearConnector, StopMatch, VerticalClassifier, VerticalView};

/// The accuracy an estimate reports when it knows nothing: large, but
/// finite, so it survives JSON.
pub const UNKNOWN_ACCURACY_M: f32 = 10_000.0;
/// A radio claiming to be worse than this is not positioning anything.
const MAX_RADIO_ACCURACY_M: f32 = 100_000.0;
/// A pressure this old says nothing about the storey of a fix made now.
const CALIBRATION_MAX_AGE_MS: i64 = 2_000;
/// Barometer readings older than this stop vetoing floor switches and radio floors (`F-6`).
const BARO_STALE_MS: i64 = 6_000;
/// Minimum dwell after a floor commit before a second switch can commit at normal threshold (`F-1`).
const FLOOR_DWELL_MS: i64 = 8_000;
/// Barometer silence longer than this triggers a 30 s wider-sigma re-acquire window.
const LONG_GAP_MS: i64 = 60_000;
const LONG_GAP_REACQUIRE_MS: i64 = 30_000;
/// Fast-channel on-connector update interval while vertical motion is active.
const FAST_BARO_HMM_MS: i64 = 250;
/// Topology radius (`m`) for corroborating fast elevator confirmation and vertical classification.
const CONNECTOR_CORROBORATE_RADIUS_M: f32 = 8.0;
/// Log-penalty applied to contradicting-zone states on `confirm_zone`.
const CONFIRM_ZONE_PENALTY: f32 = 8.0;
/// Caps how long `baro_drift_suppressed` may stay stuck when radio goes silent after cold start.
const PROVISIONAL_BARO_TIMEOUT_MS: i64 = 120_000;
const PROVISIONAL_BARO_MAX_WALK_M: f32 = 80.0;
/// Sustained barometer plateau (`|vz| < 0.10 m/s`) while `in_cab` at an intermediate
/// elevator stop after which a zero-step / wheelchair rider is treated as alighted.
const CAB_INTERMEDIATE_ALIGHT_MS: i64 = 12_500;
/// Outdoor GNSS fixes claiming worse than this are not positioning anyone (`G-GNSS`).
const GNSS_MAX_ACCURACY_M: f32 = 30.0;
/// A GNSS fix this good may cold-start the engine on an outdoor plaza.
const GNSS_COLD_START_ACCURACY_M: f32 = 15.0;
/// A GNSS fix fuses only while an outdoor node lies within this walk of the beam.
const GNSS_OUTDOOR_REACH_M: f32 = 15.0;
/// A radio seed may lie this much further by walking than by straight line
/// from the estimate (plus 30 %); further, it is across a wall or a gate line.
const SEED_DETOUR_SLACK_M: f32 = 6.0;
const SEED_DETOUR_FACTOR: f32 = 1.3;
/// Longest walk the seed guard floods.
const SEED_REACH_MAX_M: f32 = 200.0;
/// Relocalising across a wall or a gate line needs this many mutually
/// consistent fixes spanning this long, or a second source agreeing (`G-GATEWALL`).
const BARRIER_RELOCALIZE_FIXES: u32 = 8;
const BARRIER_RELOCALIZE_MS: i64 = 6_000;
/// `zone_ambiguous` turns on when the minority fare zone holds this share of
/// the posterior, and off again below the lower one.
const ZONE_AMBIGUOUS_ON: f32 = 0.25;
const ZONE_AMBIGUOUS_OFF: f32 = 0.15;
/// PDR walked since the last absolute fix after which an estimate is never
/// better than Fair (`accuracy_m > 5 m`), and the floor it is held at.
const PDR_FAIR_CAP_M: f32 = 40.0;
const PDR_FAIR_ACCURACY_M: f32 = 5.5;
/// A unimodal straight corridor bounds drift across the corridor: PDR alone
/// never pushes such an estimate past this (Poor starts above 12 m).
const STRAIGHT_CORRIDOR_MAX_ACCURACY_M: f32 = 11.5;
/// Drift growth once at least two radio fixes calibrated the stride.
const CALIBRATED_DRIFT_FACTOR: f32 = 0.75;
/// Reorder tolerance specifically for batched pedometer steps (`CMPedometer` delivers
/// 1.5–3.5 s historical batches after a newer barometer sample has advanced `newest_ms`).
const STEP_REORDER_TOLERANCE_MS: i64 = 3_500;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineConfig {
    pub baro: BaroConfig,
    pub hmm: HmmConfig,
    /// Barometric height 1-sigma (the HMM ignores the barometer while its
    /// filter holds an excursion in quarantine).
    pub baro_sigma_m: f32,
    /// Barometer updates reach the HMM at most this often (plus on every
    /// confirmed transition or rejected wave).
    pub baro_update_ms: i64,
    pub floor_switch_mass: f32,
    pub floor_switch_ticks: u32,
    /// Without a calibrated barometer the HMM alone must be surer.
    pub floor_switch_ticks_no_baro: u32,
    /// Re-referencing time constants for ambient pressure drift.
    pub drift_tau_still_s: f32,
    pub drift_tau_walking_s: f32,
    /// Larger residuals are a transition, not drift.
    pub drift_max_residual_m: f32,
    /// χ²(2) gate on radio fixes (13.8 ≈ 99.9 %).
    pub radio_gate_d2: f32,
    /// Consecutive mutually consistent outliers that relocalise the engine.
    pub radio_relocalize_after: u32,
    /// Dead-reckoning uncertainty growth per metre walked since the last absolute fix.
    pub dr_growth_per_m: f32,
    /// Prior penalty on states seeded around an accepted radio fix.
    pub reseed_penalty: f32,
    /// Factor on GNSS accuracy inside a station.
    pub gnss_indoor_inflation: f32,
    /// Snap radius for pins given as coordinates.
    pub snap_radius_m: f32,
    /// Inputs this much older than the newest one are dropped.
    pub reorder_tolerance_ms: i64,
    /// How well a manual pin, quick-pick or scrub places the traveller…
    pub manual_sigma_m: f32,
    /// …and a scanned sign.
    pub anchor_sigma_m: f32,
    /// Gain of the stride-length calibration from accepted radio fixes
    /// (0 disables it); the learned scale stays within `stride_scale_range`.
    pub stride_calibration_gain: f32,
    pub stride_scale_range: (f32, f32),
    /// An input this far ahead of the newest one is held back until a
    /// second input confirms the new timeline: one bad timestamp never
    /// moves the input clock, a genuine resume after a pause costs one input.
    pub max_forward_jump_ms: i64,
    /// A Tier 0 fix is the traveller's own word and moves the input clock on
    /// its own across a pause up to this long. One stamped further ahead (a
    /// bad RTC read) is applied at the newest admitted time instead.
    pub max_fix_jump_ms: i64,
    /// How long the best state may stay off a confirmed barometric
    /// transition before the engine reseeds at the connectors that reach it.
    pub divergence_ms: i64,
    /// Horizontal-distance scale of the divergence reseed's weights: wide,
    /// because the beam is lost exactly when its position has drifted.
    pub divergence_sigma_m: f32,
    /// Log-penalty on the reseeded states.
    pub divergence_penalty: f32,
    /// Connector feet the reseed may seed from, nearest first.
    pub divergence_max_connectors: usize,
    /// Ceiling on the reported floor confidence while the beam disagrees
    /// with a confirmed barometric transition.
    pub diverged_floor_confidence: f32,
    /// Optional magnetic declination (degrees east of true north) applied to
    /// magnetic headings when `PdrStep::heading_true` is false.
    pub declination_deg: f32,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            baro: BaroConfig::default(),
            hmm: HmmConfig::default(),
            baro_sigma_m: 1.2,
            baro_update_ms: 1_000,
            floor_switch_mass: 0.8,
            floor_switch_ticks: 2,
            floor_switch_ticks_no_baro: 4,
            drift_tau_still_s: 30.0,
            drift_tau_walking_s: 180.0,
            drift_max_residual_m: 1.2,
            radio_gate_d2: 13.8,
            radio_relocalize_after: 4,
            dr_growth_per_m: 0.08,
            reseed_penalty: 6.0,
            gnss_indoor_inflation: 3.0,
            snap_radius_m: 30.0,
            reorder_tolerance_ms: 1_000,
            manual_sigma_m: 3.0,
            anchor_sigma_m: 1.0,
            stride_calibration_gain: 0.2,
            stride_scale_range: (0.6, 1.5),
            max_forward_jump_ms: 30_000,
            max_fix_jump_ms: 24 * 3_600_000,
            divergence_ms: 3_000,
            divergence_sigma_m: 60.0,
            divergence_penalty: 3.0,
            divergence_max_connectors: 2,
            diverged_floor_confidence: 0.4,
            declination_deg: 0.0,
        }
    }
}

/// Where along a guided route the traveller says they are (Tier 0 scrubbing).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScrubTarget {
    /// At the start of this step.
    Step(usize),
    /// This many metres along the route.
    ProgressM(f64),
}

/// A platform or gate the traveller can pick from a list.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QuickPick {
    pub kind: QuickPickKind,
    pub node_id: u32,
    pub level_id: String,
    pub poi_id: Option<String>,
    pub label_ja: String,
    pub label_en: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QuickPickKind {
    Platform,
    Gate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct EngineStats {
    pub floor_switches: u32,
    pub radio_accepted: u32,
    pub radio_rejected: u32,
    pub radio_relocalized: u32,
    pub spikes_rejected: u32,
    pub dropped_out_of_order: u32,
    /// Inputs held back because their timestamp jumped far ahead of the
    /// newest one and nothing confirmed the new timeline.
    pub dropped_clock_jumps: u32,
    /// Divergence reseeds: the barometer confirmed a storey change no state could follow.
    pub divergence_reseeds: u32,
    /// BLE scans whose storey vote bled through an atrium from another
    /// storey and were re-decoded on the locked storey's beacons alone.
    pub atrium_rescues: u32,
    /// Radio seeds dropped because walking to them crosses a wall or a gate line.
    pub seeds_guarded: u32,
}

/// A confirmed barometric transition the beam has not followed yet.
#[derive(Debug, Clone, Copy, Default)]
struct Divergence {
    /// When the best state was first seen off the barometric height, in an
    /// unbroken run of barometer updates.
    mismatch_since_ms: Option<i64>,
    /// The last barometer update checked. A longer pause (a quarantine)
    /// restarts the run: the beam gets the update after it to branch.
    last_check_ms: Option<i64>,
    /// The mismatch has lasted `divergence_ms`.
    diverged: bool,
    reseeded: bool,
}

#[derive(Debug, Clone, Copy)]
struct Streak {
    count: u32,
    xy: [f32; 2],
    since_ms: i64,
}

/// Last reported spatial mode on a storey, for display-mode hysteresis (`F-3`).
#[derive(Debug, Clone, Copy)]
struct ReportedMode {
    xy: [f32; 2],
    group: GroupIdx,
    last_ms: i64,
}

/// Tracks straight flat-corridor walking runs (`>= 8 m`, `< 10°` bend) for
/// heading-offset corridor alignment (`F-4`, `F-5`).
#[derive(Debug, Clone, Copy, Default)]
struct CorridorRun {
    last_xy: Option<[f32; 2]>,
    bearing_deg: Option<f32>,
    run_m: f32,
}

/// Where a Tier 0 fix puts the traveller.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Spot {
    Node(NodeIdx),
    /// `t` of the way along an edge from its `from` node.
    Edge(EdgeIdx, f32),
}

fn ctx<'a>(pkg: &'a LoadedPackage, topo: &'a Topology, gate: &'a EdgeGate) -> Ctx<'a> {
    Ctx { graph: pkg.graph(), topo, gate }
}

/// Orients an undirected edge axis (`axis_deg` or `axis_deg + 180°`) to align
/// with `reference_deg`.
fn orient_axis(axis_deg: f32, reference_deg: f32) -> f32 {
    let opp = (axis_deg + 180.0).rem_euclid(360.0);
    if angle_diff_deg(reference_deg, axis_deg).abs() <= angle_diff_deg(reference_deg, opp).abs() {
        axis_deg
    } else {
        opp
    }
}

pub struct PositionEngine {
    pkg: Arc<LoadedPackage>,
    config: EngineConfig,
    topo: Topology,
    gate: EdgeGate,
    hmm: Hmm,
    baro: BarometerFilter,
    registry: AnchorRegistry,
    ble: Option<BleBeaconProvider>,
    rtt: Option<WifiRttProvider>,
    /// `(reference pressure, package-frame height where it was read)`.
    baro_ref: Option<(f32, f32)>,
    /// True while `baro_ref` was seeded solely from an uncorroborated Tier 2 radio cold start.
    baro_ref_provisional: bool,
    /// True while `adapt_drift` is suppressed for an uncorroborated radio cold start
    /// (expires after `120 s` or `80 m` without expiring `baro_ref_provisional`).
    baro_drift_suppressed: bool,
    /// Count of agreeing radio fixes on `locked` while `baro_ref_provisional` is true.
    baro_ref_confirm_count: u8,
    /// Timestamp when `baro_drift_suppressed` became active (for silent-radio timeout cap).
    baro_ref_provisional_since_ms: Option<i64>,
    /// PDR distance walked while `baro_drift_suppressed` is active (for silent-radio distance cap).
    baro_ref_provisional_walked_m: f32,
    /// Start of sustained barometer plateau (`|vz| < 0.10 m/s`) while `in_cab` at an intermediate landing.
    in_cab_plateau_since_ms: Option<i64>,
    /// A Tier 0 fix arrived before any barometer sample: calibrate on the first.
    pending_calibration_z: Option<f32>,
    last_baro: Option<BaroOutput>,
    last_baro_sample_ms: Option<i64>,
    last_baro_hmm_ms: Option<i64>,
    last_fast_baro_hmm_ms: Option<i64>,
    baro_reacquire_until_ms: Option<i64>,
    last_elevator_impulse_ms: Option<i64>,
    last_drift_ms: Option<i64>,
    locked: Option<GroupIdx>,
    last_commit_ms: Option<i64>,
    switch_candidate: Option<(GroupIdx, u32)>,
    suggested_group: Option<GroupIdx>,
    climb_bearing_deg: Option<f32>,
    post_climb_turned: bool,
    vertical: VerticalClassifier,
    seq: u64,
    newest_ms: Option<i64>,
    /// A far-ahead timestamp waiting for a second input to confirm it.
    pending_jump_ms: Option<i64>,
    divergence: Option<Divergence>,
    last_step_ms: Option<i64>,
    steps_since_altitude: u32,
    heading: Option<f32>,
    heading_filter: HeadingFilter,
    corridor_run: CorridorRun,
    exit_axis_steps_left: u8,
    /// True once the authored connector exit bearing has been applied for the
    /// current floor transition (prevents commit-time fallback double-application).
    exit_bearing_applied: bool,
    /// Last vertical connector edge traversed by the leading hypothesis.
    last_connector_edge: Option<EdgeIdx>,
    /// Authored connector exit bearing armed on floor arrival for the first exit step.
    pending_exit_bearing_deg: Option<f32>,
    walked_since_fix_m: f32,
    walked_since_emit_m: f32,
    /// Learned multiplier on the platform's step length.
    stride_scale: f32,
    /// Radio fixes that have calibrated `stride_scale` (saturating).
    stride_fixes: u8,
    /// Per-source radio relocalization streaks (indexed by `RadioSource::index`).
    streaks: [Option<Streak>; 4],
    reported_mode: Option<ReportedMode>,
    challenger_ticks: u8,
    challenger_last_version: u64,
    hmm_version: u64,
    force_relocated: bool,
    mode_ambiguous: bool,
    zone_ambiguous: bool,
    stats: EngineStats,
    last: Option<PositionEstimate>,
}

impl PositionEngine {
    /// `O(nodes + edges)`; run it on the platform's background queue with the package load.
    /// An explicit non-zero `config.declination_deg` wins; otherwise the
    /// package's `.knznav` 1.4 `magnetic_declination_deg` seeds the compass
    /// true-north conversion offline (`0` when the package predates it).
    pub fn new(pkg: Arc<LoadedPackage>, mut config: EngineConfig) -> Self {
        if config.declination_deg == 0.0 || !config.declination_deg.is_finite() {
            config.declination_deg = pkg.manifest().magnetic_declination_deg.unwrap_or(0.0);
        }
        let topo = Topology::build(pkg.graph(), pkg.levels());
        let hmm = Hmm::new(config.hmm, pkg.graph().node_count());
        Self {
            pkg,
            config,
            topo,
            gate: EdgeGate::default(),
            hmm,
            baro: BarometerFilter::new(config.baro),
            registry: AnchorRegistry::default(),
            ble: None,
            rtt: None,
            baro_ref: None,
            baro_ref_provisional: false,
            baro_drift_suppressed: false,
            baro_ref_confirm_count: 0,
            baro_ref_provisional_since_ms: None,
            baro_ref_provisional_walked_m: 0.0,
            in_cab_plateau_since_ms: None,
            pending_calibration_z: None,
            last_baro: None,
            last_baro_sample_ms: None,
            last_baro_hmm_ms: None,
            last_fast_baro_hmm_ms: None,
            baro_reacquire_until_ms: None,
            last_elevator_impulse_ms: None,
            last_drift_ms: None,
            locked: None,
            last_commit_ms: None,
            switch_candidate: None,
            suggested_group: None,
            climb_bearing_deg: None,
            post_climb_turned: false,
            vertical: VerticalClassifier::default(),
            seq: 0,
            newest_ms: None,
            pending_jump_ms: None,
            divergence: None,
            last_step_ms: None,
            steps_since_altitude: 0,
            heading: None,
            heading_filter: HeadingFilter::new(config.declination_deg),
            corridor_run: CorridorRun::default(),
            exit_axis_steps_left: 0,
            exit_bearing_applied: false,
            last_connector_edge: None,
            pending_exit_bearing_deg: None,
            walked_since_fix_m: 0.0,
            walked_since_emit_m: 0.0,
            stride_scale: 1.0,
            stride_fixes: 0,
            streaks: [None; 4],
            reported_mode: None,
            challenger_ticks: 0,
            challenger_last_version: 0,
            hmm_version: 0,
            force_relocated: false,
            mode_ambiguous: false,
            zone_ambiguous: false,
            stats: EngineStats::default(),
            last: None,
        }
    }

    /// Continues the sequence of an engine this one replaces (a session
    /// swapping packages), so its estimates still strictly increase.
    pub fn with_seq(mut self, seq: u64) -> Self {
        self.seq = self.seq.max(seq);
        self
    }

    /// The sequence number of the latest estimate (0 before the first).
    pub fn seq(&self) -> u64 {
        self.seq
    }

    pub fn package(&self) -> &Arc<LoadedPackage> {
        &self.pkg
    }

    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    pub fn set_anchor_registry(&mut self, registry: AnchorRegistry) {
        self.registry = registry;
    }

    /// Installs the station's surveyed BLE beacons; returns how many resolved.
    pub fn set_ble_beacons(&mut self, beacons: &[BeaconSpec]) -> usize {
        let provider = BleBeaconProvider::new(&self.pkg, beacons);
        let n = provider.len();
        self.ble = Some(provider);
        n
    }

    /// Installs the station's Wi-Fi RTT responders.
    pub fn set_rtt_access_points(&mut self, aps: &[RttAccessPoint]) {
        self.rtt = Some(WifiRttProvider::new(&self.pkg, aps));
    }

    /// Fuses a BLE scan through the installed beacon table.
    ///
    /// Atrium rescue (`G-ATRIUM`): when the scan's storey vote names a storey
    /// the barometer-settled lock contradicts (beacons bleeding through a void
    /// from the storey above or below), the scan is re-decoded on the locked
    /// storey's beacons alone, so it still fixes the horizontal position
    /// instead of being thrown away or flipping the floor.
    pub fn on_ble_scan(&mut self, mask: &GraphOverlayMask, scan: &BleScan) -> Option<PositionEstimate> {
        let ble = self.ble.as_ref()?;
        let mut observation = ble.decode(&self.pkg, scan)?;
        let obs_level = observation.level_id.as_deref().and_then(|id| self.pkg.levels().index_of(id));
        let mut rescued = false;
        if let Some(level) = obs_level.and_then(|l| self.atrium_rescue_level(l, observation.timestamp_ms)) {
            if let Some(r) = ble.decode_for_floor(&self.pkg, scan, level) {
                observation = r;
                rescued = true;
            }
        }
        let prev_seq = self.seq;
        let result = self.on_radio(mask, &observation);
        if rescued && result.is_some() && self.seq != prev_seq {
            self.stats.atrium_rescues += 1;
        }
        result
    }

    /// Fare-gate edge the active route crosses next: stepping through it
    /// costs nothing, any other gate costs a crossing penalty (`F-11`).
    pub fn set_expected_gate(&mut self, edge_id: Option<u32>) {
        let graph = self.pkg.graph();
        let edge = edge_id.and_then(|id| graph.edge_index(id)).filter(|&e| graph.edge(e).fare_gate);
        self.hmm.set_expected_gate(edge);
    }

    /// The locked storey's canonical level when a radio claim of `level` is
    /// one the settled barometer contradicts: same rule as the `WrongFloor` veto.
    fn atrium_rescue_level(&self, level: LevelIdx, now_ms: i64) -> Option<LevelIdx> {
        let locked = self.locked?;
        let levels = self.pkg.levels();
        if self.baro_ref_provisional || levels.get(level).group == locked || self.vertical.is_active_motion() {
            return None;
        }
        let z = self.baro_height(now_ms)?;
        let here = self.summary(Some(locked))?;
        let settled = here.group == locked && (z - here.settled_z.unwrap_or(here.xyz[2])).abs() < 1.5;
        settled.then(|| levels.groups()[locked as usize].canonical_level)
    }

    /// Fuses a Wi-Fi RTT ranging result through the installed responder table.
    pub fn on_rtt_scan(&mut self, mask: &GraphOverlayMask, scan: &RttScan) -> Option<PositionEstimate> {
        let observation = self.rtt.as_ref()?.decode(&self.pkg, scan)?;
        self.on_radio(mask, &observation)
    }

    pub fn stats(&self) -> EngineStats {
        EngineStats { spikes_rejected: self.baro.spikes_rejected(), ..self.stats }
    }

    /// The latest estimate, if any.
    pub fn estimate(&self) -> Option<&PositionEstimate> {
        self.last.as_ref()
    }

    pub fn locked_floor(&self) -> Option<GroupIdx> {
        self.locked
    }

    pub fn hmm(&self) -> &Hmm {
        &self.hmm
    }

    /// Learned heading-offset filter state (diagnostic / calibration).
    pub fn heading_filter(&self) -> &HeadingFilter {
        &self.heading_filter
    }

    /// True while `baro_ref` is provisional (seeded from an uncorroborated Tier 2 radio cold start).
    pub fn is_baro_ref_provisional(&self) -> bool {
        self.baro_ref_provisional
    }

    /// True while `adapt_drift` is suppressed for an uncorroborated Tier 2 radio cold start.
    pub fn is_baro_drift_suppressed(&self) -> bool {
        self.baro_drift_suppressed
    }

    /// Count of rejected pressure events observed by the vertical classifier.
    pub fn vertical_pressure_events(&self) -> u32 {
        self.vertical.pressure_events()
    }

    /// Records an IMU-detected smooth sustained vertical acceleration impulse
    /// (elevator start/stop) to corroborate sparse barometer transitions.
    pub fn note_elevator_impulse(&mut self, timestamp_ms: i64) {
        self.last_elevator_impulse_ms = Some(self.last_elevator_impulse_ms.map_or(timestamp_ms, |prev| prev.max(timestamp_ms)));
    }

    fn has_recent_elevator_impulse(&self, now_ms: i64, max_age_ms: i64) -> bool {
        self.last_elevator_impulse_ms.is_some_and(|t| t <= now_ms.saturating_add(5_000) && now_ms.saturating_sub(t) <= max_age_ms)
    }

    #[inline(never)]
    fn group_elevation_estimated(&self, group: GroupIdx) -> bool {
        let levels = self.pkg.levels();
        for &l in &levels.groups()[group as usize].members {
            if levels.get(l).elevation_is_estimated() {
                return true;
            }
        }
        false
    }

    fn storey_pair_estimated(&self, g_a: GroupIdx, g_b: GroupIdx) -> bool {
        self.group_elevation_estimated(g_a) || self.group_elevation_estimated(g_b)
    }

    #[inline(never)]
    fn landing_tol(&self, g_a: GroupIdx, g_b: GroupIdx, base: f32) -> f32 {
        if self.storey_pair_estimated(g_a, g_b) {
            2.2_f32.min(0.48 * self.topo.min_storey_gap_m).max(base)
        } else {
            base
        }
    }

    #[inline]
    fn group_z_m(&self, group: GroupIdx) -> f32 {
        self.pkg.level_package_z_m(self.pkg.levels().groups()[group as usize].canonical_level)
    }

    /// Layer 4 hard platform lock: true when the leading HMM hypothesis sits on
    /// a flat `NodeKind::Platform` edge on `self.locked` with no open vertical
    /// connector within portal reach (`CONNECTOR_CORROBORATE_RADIUS_M`).
    #[inline(never)]
    fn on_isolated_platform(&self) -> bool {
        let (Some(locked), Some(top)) = (self.locked, self.hmm.hypotheses().first()) else { return false };
        if top.in_cab || self.topo.motion(top.edge) != Motion::Flat {
            return false;
        }
        let graph = self.pkg.graph();
        let e = graph.edge(top.edge);
        let near = if top.t < 0.5 { e.from } else { e.to };
        if self.topo.node_group[near as usize] != locked || graph.node_kind(near) != NodeKind::Platform {
            return false;
        }
        let info = self.beam_vertical_info(None, 0.0);
        info.near_elevator.is_none() && info.near_escalator.is_none() && info.near_stairs.is_none()
    }

    /// Forgets the position, the floor lock, the barometer reference, the
    /// learned stride and the input clock (a new timeline may start from any
    /// timestamp). Sequence numbers keep counting up.
    pub fn reset(&mut self) {
        self.hmm.clear();
        self.newest_ms = None;
        self.pending_jump_ms = None;
        self.divergence = None;
        self.last_step_ms = None;
        self.steps_since_altitude = 0;
        self.last_drift_ms = None;
        self.heading = None;
        self.heading_filter.reset();
        self.corridor_run = CorridorRun::default();
        self.exit_axis_steps_left = 0;
        self.clear_connector_state();
        self.baro.reset();
        self.baro_ref = None;
        self.baro_ref_provisional = false;
        self.baro_drift_suppressed = false;
        self.baro_ref_confirm_count = 0;
        self.baro_ref_provisional_since_ms = None;
        self.baro_ref_provisional_walked_m = 0.0;
        self.in_cab_plateau_since_ms = None;
        self.pending_calibration_z = None;
        self.last_baro = None;
        self.last_baro_sample_ms = None;
        self.last_baro_hmm_ms = None;
        self.last_fast_baro_hmm_ms = None;
        self.baro_reacquire_until_ms = None;
        self.last_elevator_impulse_ms = None;
        self.locked = None;
        self.last_commit_ms = None;
        self.switch_candidate = None;
        self.suggested_group = None;
        self.climb_bearing_deg = None;
        self.post_climb_turned = false;
        self.vertical.reset();
        self.walked_since_fix_m = 0.0;
        self.walked_since_emit_m = 0.0;
        self.stride_scale = 1.0;
        self.stride_fixes = 0;
        self.streaks = [None; 4];
        self.reported_mode = None;
        self.challenger_ticks = 0;
        self.challenger_last_version = 0;
        self.hmm_version = 0;
        self.force_relocated = false;
        self.mode_ambiguous = false;
        self.zone_ambiguous = false;
        self.last = None;
    }

    pub fn fence(&self, mask: &GraphOverlayMask) -> Fence {
        Fence { package_generation: self.pkg.generation(), overlay_revision: mask.revision() }
    }

    fn sync(&mut self, mask: &GraphOverlayMask) {
        self.gate.sync(self.pkg.graph(), mask);
    }

    /// Admits an input by timestamp; drops one far older than the newest
    /// seen. One far ahead of it is held back until the next input confirms
    /// the jump, so a single absurd timestamp cannot latch the input clock
    /// and leave every later sensor input "out of order".
    fn admit(&mut self, timestamp_ms: i64) -> bool {
        self.admit_with_tolerance(timestamp_ms, self.config.reorder_tolerance_ms)
    }

    /// Step admission keeps step-vs-step ordering within `config.reorder_tolerance_ms`
    /// while tolerating up to `STEP_REORDER_TOLERANCE_MS` lag behind `newest_ms`
    /// (e.g. when a barometer sample arrived ahead of a batched pedometer callback).
    fn admit_step(&mut self, timestamp_ms: i64) -> bool {
        if self.last_step_ms.is_some_and(|prev| timestamp_ms < prev.saturating_sub(self.config.reorder_tolerance_ms)) {
            self.stats.dropped_out_of_order += 1;
            return false;
        }
        self.admit_with_tolerance(timestamp_ms, self.config.reorder_tolerance_ms.max(STEP_REORDER_TOLERANCE_MS))
    }

    fn admit_with_tolerance(&mut self, timestamp_ms: i64, tolerance: i64) -> bool {
        let Some(newest) = self.newest_ms else {
            self.newest_ms = Some(timestamp_ms);
            return true;
        };
        if timestamp_ms < newest.saturating_sub(tolerance) {
            self.stats.dropped_out_of_order += 1;
            return false;
        }
        let jump = self.config.max_forward_jump_ms;
        if timestamp_ms > newest.saturating_add(jump) {
            let confirmed = self.pending_jump_ms.is_some_and(|p| timestamp_ms >= p.saturating_sub(tolerance) && timestamp_ms <= p.saturating_add(jump));
            if !confirmed {
                self.pending_jump_ms = Some(timestamp_ms);
                self.stats.dropped_clock_jumps += 1;
                return false;
            }
        }
        self.pending_jump_ms = None;
        self.newest_ms = Some(newest.max(timestamp_ms));
        true
    }

    /// The time a Tier 0 fix is applied at, which then becomes the input
    /// clock. A fix is never dropped: the traveller said where they are.
    /// - After a pause of any plausible length it moves the clock on at once,
    ///   with no confirming input, so sensor readings buffered before the
    ///   pause are dropped as out of order and those after the fix flow.
    /// - Stamped behind the clock, or absurdly far ahead of it, it is
    ///   applied at the newest admitted time: the barometer filter, the
    ///   clock and the estimate never take a timestamp the sensors disagree with.
    ///
    /// Either way a held clock jump is forgotten: the fix supersedes it.
    fn admit_fix(&mut self, timestamp_ms: i64) -> i64 {
        let at = match self.newest_ms {
            None => timestamp_ms,
            Some(newest) if timestamp_ms.saturating_sub(newest) > self.config.max_fix_jump_ms => newest,
            Some(newest) => timestamp_ms.max(newest),
        };
        self.newest_ms = Some(at);
        self.pending_jump_ms = None;
        at
    }

    /// Height of the single best state.
    fn best_z(&self) -> Option<f32> {
        let c = ctx(&self.pkg, &self.topo, &self.gate);
        self.hmm.hypotheses().first().map(|h| c.pos(h.edge, h.t)[2])
    }

    fn baro_height(&self, now_ms: i64) -> Option<f32> {
        let (p_ref, z_ref) = self.baro_ref?;
        let last = self.last_baro?;
        if now_ms.saturating_sub(last.timestamp_ms) > BARO_STALE_MS {
            return None;
        }
        Some(z_ref + height_above_m(last.filtered_hpa, p_ref)).filter(|z| z.is_finite())
    }

    /// Returns the last emitted estimate on a rejected/dropped input with
    /// `relocated` cleared so callers never trigger a second fade-in.
    fn cached_estimate(&self) -> Option<PositionEstimate> {
        self.last.clone().map(|mut e| {
            e.relocated = false;
            e
        })
    }

    fn summary(&self, prefer: Option<GroupIdx>) -> Option<Summary> {
        self.hmm.summary(ctx(&self.pkg, &self.topo, &self.gate), prefer)
    }

    // --- Tier 0 -------------------------------------------------------------

    /// Hard reset to `node`: position, floor lock and barometer reference.
    fn fix_at(&mut self, mask: &GraphOverlayMask, node: NodeIdx, timestamp_ms: i64, tier: Tier, pressure_hpa: Option<f32>) -> PositionEstimate {
        self.fix_at_spot(mask, Spot::Node(node), timestamp_ms, tier, pressure_hpa, false)
    }

    fn fix_at_spot(&mut self, mask: &GraphOverlayMask, spot: Spot, timestamp_ms: i64, tier: Tier, pressure_hpa: Option<f32>, exact: bool) -> PositionEstimate {
        self.sync(mask);
        let timestamp_ms = self.admit_fix(timestamp_ms);
        let sigma = if exact {
            0.0
        } else if tier == Tier::Anchor {
            self.config.anchor_sigma_m
        } else {
            self.config.manual_sigma_m
        };
        let c = ctx(&self.pkg, &self.topo, &self.gate);
        let (group, z) = match spot {
            Spot::Node(node) => {
                if exact {
                    self.hmm.reset_exact_at_node(c, node);
                } else {
                    self.hmm.reset_spread(c, node, sigma);
                }
                (self.topo.node_group[node as usize], self.pkg.graph().node_xyz(node)[2])
            }
            Spot::Edge(edge, t) => {
                if exact {
                    self.hmm.reset_exact_on_edge(c, edge, t);
                } else {
                    self.hmm.reset_on_edge(c, edge, t, sigma);
                }
                (c.group(edge, t), c.pos(edge, t)[2])
            }
        };
        self.locked = Some(group);
        self.last_commit_ms = None;
        self.switch_candidate = None;
        self.suggested_group = None;
        self.climb_bearing_deg = None;
        self.post_climb_turned = false;
        self.vertical.reset();
        self.divergence = None;
        self.walked_since_fix_m = 0.0;
        self.walked_since_emit_m = 0.0;
        self.steps_since_altitude = 0;
        self.streaks = [None; 4];
        self.reported_mode = None;
        self.challenger_ticks = 0;
        self.challenger_last_version = 0;
        self.hmm_version = self.hmm_version.wrapping_add(1);
        self.force_relocated = false;
        self.zone_ambiguous = false;
        self.corridor_run = CorridorRun::default();
        self.exit_axis_steps_left = 0;
        self.clear_connector_state();
        self.baro_ref_provisional = false;
        self.baro_drift_suppressed = false;
        self.baro_ref_confirm_count = 0;
        self.baro_ref_provisional_since_ms = None;
        self.baro_ref_provisional_walked_m = 0.0;
        self.in_cab_plateau_since_ms = None;
        self.last_elevator_impulse_ms = None;
        self.calibrate_baro(timestamp_ms, z, pressure_hpa, true);
        self.emit(mask, timestamp_ms, tier, None)
    }

    /// Calibrates `baro_ref` at package elevation `z` using explicit or recent
    /// pressure; queues `pending_calibration_z` when no fresh pressure exists.
    fn calibrate_baro(&mut self, timestamp_ms: i64, z: f32, pressure_hpa: Option<f32>, reset_if_missing: bool) {
        let pressure = pressure_hpa.filter(|&p| plausible_hpa(p)).or_else(|| self.baro.recent_hpa(timestamp_ms, CALIBRATION_MAX_AGE_MS));
        match pressure {
            Some(p) => {
                self.baro_ref = Some((p, z));
                self.pending_calibration_z = None;
                self.baro.restart_at(timestamp_ms, p);
                if let Some(last) = &mut self.last_baro {
                    last.timestamp_ms = timestamp_ms;
                    last.filtered_hpa = p;
                    last.quarantined = false;
                }
            }
            None => {
                if reset_if_missing {
                    self.baro.reset();
                    self.baro_ref = None;
                    self.last_baro = None;
                    self.last_baro_sample_ms = None;
                }
                self.pending_calibration_z = Some(z);
            }
        }
    }

    /// Manual origin pin on a graph node.
    pub fn pin_node(&mut self, mask: &GraphOverlayMask, node: NodeIdx, timestamp_ms: i64) -> PositionEstimate {
        self.fix_at(mask, node, timestamp_ms, Tier::Manual, None)
    }

    /// Manual origin pin at a package-frame point on `level`, snapped to the graph.
    pub fn pin_point(&mut self, mask: &GraphOverlayMask, xy: [f32; 2], level: LevelIdx, timestamp_ms: i64) -> Result<PositionEstimate, PositionError> {
        let r = self.config.snap_radius_m;
        let snap = self.pkg.snap_xy(xy[0], xy[1], level, LevelScope::Floor, r).ok_or(PositionError::NoNodeNearby)?;
        Ok(self.fix_at(mask, snap.node, timestamp_ms, Tier::Manual, None))
    }

    /// Every platform and gate the traveller could pick from a list.
    pub fn quick_picks(&self) -> Vec<QuickPick> {
        let (graph, levels) = (self.pkg.graph(), self.pkg.levels());
        let mut has_platform_poi = false;
        let mut has_gate_poi = false;
        let mut picks: Vec<QuickPick> = self
            .pkg
            .pois()
            .all()
            .iter()
            .filter(|p| !p.hidden)
            .filter_map(|p| {
                let kind = match p.category {
                    PoiCategory::Platform => {
                        has_platform_poi = true;
                        QuickPickKind::Platform
                    }
                    PoiCategory::Gate => {
                        has_gate_poi = true;
                        QuickPickKind::Gate
                    }
                    _ => return None,
                };
                Some(QuickPick {
                    kind,
                    node_id: graph.node_id(p.node),
                    level_id: levels.get(p.level).level_id.clone(),
                    poi_id: Some(p.id.clone()),
                    label_ja: p.name.ja().to_owned(),
                    label_en: p.name.en().to_owned(),
                })
            })
            .collect();
        if !has_platform_poi || !has_gate_poi {
            // Fall back per kind to one representative graph node per storey so
            // packages exporting only Gate POIs still offer platform picks
            // without flooding the picker with every unnamed platform node.
            let n_groups = levels.groups().len();
            let mut seen = vec![0u8; n_groups * 2];
            for node in 0..graph.node_count() as NodeIdx {
                let (kind, offset) = match graph.node_kind(node) {
                    NodeKind::Platform if !has_platform_poi => (QuickPickKind::Platform, 0),
                    NodeKind::Gate if !has_gate_poi => (QuickPickKind::Gate, n_groups),
                    _ => continue,
                };
                let level = levels.get(graph.node_level(node));
                let slot = offset + level.group as usize;
                if seen[slot] != 0 {
                    continue;
                }
                seen[slot] = 1;
                picks.push(QuickPick {
                    kind,
                    node_id: graph.node_id(node),
                    level_id: level.level_id.clone(),
                    poi_id: None,
                    label_ja: level.name.ja().to_owned(),
                    label_en: level.name.en().to_owned(),
                });
            }
        }
        picks
    }

    /// Quick-pick by `poi_id` or `node_id` from [`quick_picks`](Self::quick_picks).
    pub fn quick_pick(
        &mut self,
        mask: &GraphOverlayMask,
        poi_id: Option<&str>,
        node_id: Option<u32>,
        timestamp_ms: i64,
    ) -> Result<PositionEstimate, PositionError> {
        let node = match (poi_id, node_id) {
            (Some(poi), _) => {
                let p = self.pkg.pois().index_of(poi).ok_or_else(|| PositionError::UnknownPoi(poi.to_owned()))?;
                self.pkg.pois().get(p).node
            }
            (None, Some(id)) => self.pkg.graph().node_index(id).ok_or(PositionError::UnknownNode(id))?,
            (None, None) => return Err(PositionError::InvalidInput("quick-pick needs poi_id or node_id".into())),
        };
        Ok(self.fix_at(mask, node, timestamp_ms, Tier::Manual, None))
    }

    /// QR / NFC sign scan. `pressure_hpa`, when the platform has a fresh
    /// reading, calibrates the barometer at the sign's surveyed height.
    pub fn scan_anchor(
        &mut self,
        mask: &GraphOverlayMask,
        payload: &str,
        timestamp_ms: i64,
        pressure_hpa: Option<f32>,
    ) -> Result<(ResolvedAnchor, PositionEstimate), PositionError> {
        self.scan_anchor_with_level(mask, payload, timestamp_ms, pressure_hpa, None)
    }

    pub fn scan_anchor_with_level(
        &mut self,
        mask: &GraphOverlayMask,
        payload: &str,
        timestamp_ms: i64,
        pressure_hpa: Option<f32>,
        current_level_id: Option<&str>,
    ) -> Result<(ResolvedAnchor, PositionEstimate), PositionError> {
        let hint_level = current_level_id.and_then(|id| self.pkg.levels().index_of(id)).or_else(|| self.estimate().and_then(|e| e.level));
        let resolved = anchors::resolve_with_context(&self.pkg, &self.registry, payload, hint_level)?;
        let estimate = match resolved.node {
            Some(node) => {
                let mut estimate = self.fix_at(mask, node, timestamp_ms, Tier::Anchor, pressure_hpa);
                if let Some(facing) = resolved.facing_deg {
                    self.heading_filter.observe_anchor(facing, estimate.timestamp_ms);
                    self.heading = Some(facing);
                    self.hmm.set_heading(Some(facing));
                    estimate.heading_deg = Some(facing);
                    self.last = Some(estimate.clone());
                }
                estimate
            }
            None => self.lock_floor_only(mask, &resolved, timestamp_ms, pressure_hpa)?,
        };
        Ok((resolved, estimate))
    }

    #[inline(never)]
    fn snap_floor_fix(
        &mut self,
        mask: &GraphOverlayMask,
        level: LevelIdx,
        timestamp_ms: i64,
        tier: Tier,
        pressure_hpa: Option<f32>,
    ) -> Result<PositionEstimate, PositionError> {
        let here = self.summary(self.locked).ok_or(PositionError::PositionUnknown)?;
        let snap = self.pkg.snap_xy(here.xyz[0], here.xyz[1], level, LevelScope::Floor, 60.0).ok_or(PositionError::NoNodeNearby)?;
        Ok(self.fix_at(mask, snap.node, timestamp_ms, tier, pressure_hpa))
    }

    /// A sign that names only a storey: keep the horizontal position, move it onto that storey.
    fn lock_floor_only(
        &mut self,
        mask: &GraphOverlayMask,
        resolved: &ResolvedAnchor,
        timestamp_ms: i64,
        pressure_hpa: Option<f32>,
    ) -> Result<PositionEstimate, PositionError> {
        debug_assert_eq!(resolved.matched, AnchorMatch::FloorCode);
        self.snap_floor_fix(mask, resolved.level, timestamp_ms, Tier::Anchor, pressure_hpa)
    }

    /// Locks the traveller onto `level_id` at the nearest walkable node to the
    /// current horizontal position (used by `nav.confirm_floor` / `position.set_floor`).
    pub fn set_floor(
        &mut self,
        mask: &GraphOverlayMask,
        level_id: &str,
        timestamp_ms: i64,
        pressure_hpa: Option<f32>,
    ) -> Result<PositionEstimate, PositionError> {
        let level = self.pkg.levels().index_of(level_id).ok_or_else(|| PositionError::UnknownLevel(level_id.to_owned()))?;
        self.snap_floor_fix(mask, level, timestamp_ms, Tier::Manual, pressure_hpa)
    }

    /// 1-tap floor confirmation (`"Arrived on 2F"`): prefers the arrival
    /// landing of `via_edge_id` when supplied, else a vertical-connector landing
    /// on `level_id` within `8 m` of the current beam, else snaps at the current
    /// horizontal position within `60 m`. Calibrates the barometer and clears
    /// `suggested_group`.
    #[inline(never)]
    pub fn confirm_floor(
        &mut self,
        mask: &GraphOverlayMask,
        level_id: &str,
        via_edge_id: Option<u32>,
        timestamp_ms: i64,
        pressure_hpa: Option<f32>,
    ) -> Result<PositionEstimate, PositionError> {
        self.sync(mask);
        let level = self.pkg.levels().index_of(level_id).ok_or_else(|| PositionError::UnknownLevel(level_id.to_owned()))?;
        let target_group = self.pkg.levels().get(level).group;
        let graph = self.pkg.graph();
        if let Some(edge) = via_edge_id.and_then(|eid| graph.edge_index(eid)) {
            let e = graph.edge(edge);
            for n in [e.from, e.to] {
                if self.topo.node_group[n as usize] == target_group {
                    return Ok(self.fix_at(mask, n, timestamp_ms, Tier::Manual, pressure_hpa));
                }
            }
        }
        let here = self.summary(self.locked).ok_or(PositionError::PositionUnknown)?;
        let mut best_d2 = CONNECTOR_CORROBORATE_RADIUS_M * CONNECTOR_CORROBORATE_RADIUS_M;
        let mut best_node = None;
        for n in 0..graph.node_count() as NodeIdx {
            if self.topo.node_group[n as usize] != target_group {
                continue;
            }
            let p = graph.node_xyz(n);
            let (dx, dy) = (p[0] - here.xyz[0], p[1] - here.xyz[1]);
            let d2 = dx * dx + dy * dy;
            if d2 <= best_d2 && self.topo.incident(n).iter().any(|&(edge, _)| self.topo.motion(edge).vertical()) {
                best_d2 = d2;
                best_node = Some(n);
            }
        }
        match best_node {
            Some(n) => Ok(self.fix_at(mask, n, timestamp_ms, Tier::Manual, pressure_hpa)),
            None => self.snap_floor_fix(mask, level, timestamp_ms, Tier::Manual, pressure_hpa),
        }
    }

    /// 1-tap fare-zone confirmation (`"Inside / Outside gates?"`): penalises
    /// contradicting-zone hypotheses by `-8` nats without resetting horizontal
    /// progress, or snaps onto the nearest matching-zone node on the locked
    /// storey within `20 m` if zero beam states lie in the confirmed zone.
    #[inline(never)]
    pub fn confirm_zone(&mut self, mask: &GraphOverlayMask, paid: bool, zone_id: Option<&str>, timestamp_ms: i64) -> Result<PositionEstimate, PositionError> {
        self.sync(mask);
        let here = self.summary(self.locked).ok_or(PositionError::PositionUnknown)?;
        let graph = self.pkg.graph();
        let exact_zone: Option<ZoneIdx> = match zone_id.filter(|s| !s.is_empty()) {
            Some(name) => {
                if !paid {
                    return Err(PositionError::InvalidInput("zone_id conflicts with unpaid".into()));
                }
                Some(graph.zone_index(name).ok_or_else(|| PositionError::InvalidInput("unknown zone".into()))?)
            }
            None => None,
        };
        let c = ctx(&self.pkg, &self.topo, &self.gate);
        if self.hmm.penalize_zone(c, paid, exact_zone, CONFIRM_ZONE_PENALTY) == 0 {
            let group = self.locked.unwrap_or(here.group);
            let mut best_d2 = 400.0f32;
            let mut best_node = None;
            for n in 0..graph.node_count() as NodeIdx {
                if self.topo.node_group[n as usize] != group {
                    continue;
                }
                let z = graph.node_zone(n);
                if !exact_zone.map_or(paid == (z != UNPAID_ZONE), |t| z == t) {
                    continue;
                }
                let p = graph.node_xyz(n);
                let (dx, dy) = (p[0] - here.xyz[0], p[1] - here.xyz[1]);
                let d2 = dx * dx + dy * dy;
                if d2 <= best_d2 {
                    best_d2 = d2;
                    best_node = Some(n);
                }
            }
            let node = best_node.ok_or(PositionError::NoNodeNearby)?;
            self.hmm.reset_spread(c, node, self.config.manual_sigma_m);
            self.clear_connector_state();
            self.force_relocated = true;
            self.reported_mode = None;
            self.challenger_ticks = 0;
        }
        let timestamp_ms = self.admit_fix(timestamp_ms);
        self.hmm_version = self.hmm_version.wrapping_add(1);
        self.zone_ambiguous = false;
        Ok(self.emit(mask, timestamp_ms, Tier::Manual, None))
    }

    /// Manual progress scrubbing along the active guidance.
    pub fn scrub_route(
        &mut self,
        mask: &GraphOverlayMask,
        guided: &GuidedRoute,
        target: ScrubTarget,
        timestamp_ms: i64,
    ) -> Result<PositionEstimate, PositionError> {
        let spot = match target {
            ScrubTarget::Step(i) => Spot::Node(guided.steps.get(i).ok_or(PositionError::StepOutOfRange(i))?.from_node),
            ScrubTarget::ProgressM(m) => self.route_spot(guided, m)?,
        };
        Ok(self.fix_at_spot(mask, spot, timestamp_ms, Tier::Manual, None, true))
    }

    /// The point `m` metres along `guided`, on the graph edge the route
    /// takes there. A route's polyline runs node to node, hop by hop, each
    /// hop one edge (bent through its `via` points); walking the hops from
    /// the origin names the edge, and the distance along the hop gives the
    /// fraction of it.
    fn route_spot(&self, guided: &GuidedRoute, m: f64) -> Result<Spot, PositionError> {
        if !m.is_finite() {
            return Err(PositionError::InvalidInput(format!("progress_m {m} is not a distance")));
        }
        let no_geometry = || PositionError::InvalidInput("the route has no geometry".into());
        let (points, cumulative) = (&guided.points, &guided.cumulative_m);
        let origin = guided.steps.first().ok_or_else(no_geometry)?.from_node;
        if points.len() < 2 || cumulative.len() != points.len() {
            return Ok(Spot::Node(origin));
        }
        let m = m.clamp(0.0, cumulative[cumulative.len() - 1]);
        let graph = self.pkg.graph();
        // Hop by hop: `start` is the polyline index of the hop's first
        // vertex (its `from` node), `end` that of its last (its `to` node).
        let (mut node, mut start) = (origin, 0usize);
        while start + 1 < points.len() {
            let hop = points[start + 1].hop;
            let mut end = start + 1;
            while end + 1 < points.len() && points[end + 1].hop == hop {
                end += 1;
            }
            let to = points[end];
            let same = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-3);
            let &(edge, next) = self
                .topo
                .incident(node)
                .iter()
                .find(|&&(_, other)| graph.node_level(other) == to.level && same(graph.node_xyz(other), to.xyz))
                .ok_or_else(|| PositionError::InvalidInput("the route does not follow this package's graph".into()))?;
            if m <= cumulative[end] || end + 1 == points.len() {
                let span = cumulative[end] - cumulative[start];
                let f = if span > 0.0 { ((m - cumulative[start]) / span).clamp(0.0, 1.0) as f32 } else { 1.0 };
                return Ok(match f {
                    f if f <= 1e-4 => Spot::Node(node),
                    f if f >= 1.0 - 1e-4 => Spot::Node(next),
                    f => Spot::Edge(edge, if graph.edge(edge).from == node { f } else { 1.0 - f }),
                });
            }
            node = next;
            start = end;
        }
        Ok(Spot::Node(node))
    }

    /// Checks whether an open `Elevator` or `Escalator` within `8 m` of the beam
    /// (following chained elevator shaft edges) lands within `±0.9 m` of
    /// `z_target` on a different storey from the beam's current elevation.
    #[inline(never)]
    fn corroborate_vertical_landing(&self, z_target: f32) -> bool {
        let Some(top) = self.hmm.hypotheses().first() else { return false };
        let Some(s) = self.summary(None) else { return false };
        // If a credible settled or leading beam mode has already traversed a
        // real vertical connector onto a different storey matching `z_target`
        // (e.g. walking up an escalator or riding an elevator while quarantined),
        // topology has already corroborated the landing.
        if let Some(locked) = self.locked {
            if (z_target - self.group_z_m(locked)).abs() >= 1.5 {
                let cands = [s.group, s.best_settled.map_or(locked, |b| b.0), s.alt_settled.filter(|a| a.1 >= 0.05).map_or(locked, |a| a.0)];
                for g in cands {
                    if g != locked && (self.group_z_m(g) - z_target).abs() <= self.landing_tol(locked, g, 0.9) {
                        return true;
                    }
                }
            }
        }
        if (z_target - s.xyz[2]).abs() < 1.5 {
            return false;
        }
        let graph = self.pkg.graph();
        let mut nodes = [(0 as NodeIdx, 0.0f32); 16];
        let n_nodes = self.nearby_nodes_8m(top.edge, top.t, &mut nodes);
        for &(node, _) in &nodes[..n_nodes] {
            let zn = graph.node_xyz(node)[2];
            let g_node = self.topo.node_group[node as usize];
            for &(edge, other) in self.topo.incident(node) {
                let conn = graph.edge(edge).connector;
                if !matches!(conn, Some(ConnectorKind::Elevator | ConnectorKind::Escalator)) || !self.gate.can_enter(graph, edge, node) {
                    continue;
                }
                let g_other = self.topo.node_group[other as usize];
                let tol = self.landing_tol(g_node, g_other, 0.9);
                let zo = graph.node_xyz(other)[2];
                if (zo - zn) * (z_target - zn) > 0.0 && (zo - z_target).abs() <= tol {
                    return true;
                }
                if conn == Some(ConnectorKind::Elevator) && self.match_elevator_stop(other, 0, z_target, 0.9).is_some() {
                    return true;
                }
            }
        }
        false
    }

    /// Collects up to 16 graph nodes within `CONNECTOR_CORROBORATE_RADIUS_M` (`8 m`)
    /// walking distance of `(edge, t)` over flat open edges (zero allocations).
    #[inline(never)]
    fn nearby_nodes_8m(&self, edge: EdgeIdx, t: f32, out: &mut [(NodeIdx, f32); 16]) -> usize {
        fn push(node: NodeIdx, dist: f32, buf: &mut [(NodeIdx, f32); 16], count: &mut usize) {
            if dist > CONNECTOR_CORROBORATE_RADIUS_M {
                return;
            }
            for slot in &mut buf[..*count] {
                if slot.0 == node {
                    slot.1 = slot.1.min(dist);
                    return;
                }
            }
            if *count < buf.len() {
                buf[*count] = (node, dist);
                *count += 1;
            }
        }
        let graph = self.pkg.graph();
        let e = graph.edge(edge);
        let mut len = 0usize;
        if self.topo.motion(edge).vertical() {
            if t <= 1e-4 {
                push(e.from, 0.0, out, &mut len);
            } else if t >= 1.0 - 1e-4 {
                push(e.to, 0.0, out, &mut len);
            } else {
                push(e.from, 0.0, out, &mut len);
                push(e.to, 0.0, out, &mut len);
            }
        } else {
            let hlen = self.topo.hlen[edge as usize];
            push(e.from, t * hlen, out, &mut len);
            push(e.to, (1.0 - t) * hlen, out, &mut len);
        }
        let mut i = 0;
        while i < len {
            let (u, du) = out[i];
            for &(adj_e, v) in self.topo.incident(u) {
                if self.topo.motion(adj_e) == Motion::Flat && self.gate.can_enter(graph, adj_e, u) {
                    push(v, du + self.topo.hlen[adj_e as usize], out, &mut len);
                }
            }
            i += 1;
        }
        len
    }

    /// Lightweight `O(1)` snapshot of the beam's vertical state and connectors
    /// within `8 m` for [`VerticalClassifier`].
    #[inline(never)]
    fn beam_vertical_info(&self, z_ref_now: Option<f32>, vz_hint: f32) -> BeamVerticalInfo {
        let Some(top) = self.hmm.hypotheses().first().copied() else {
            return BeamVerticalInfo::default();
        };
        let graph = self.pkg.graph();
        let c = ctx(&self.pkg, &self.topo, &self.gate);
        let e = graph.edge(top.edge);
        let top_pos = c.pos(top.edge, top.t);
        let top_edge_up = graph.node_xyz(e.to)[2] >= graph.node_xyz(e.from)[2];
        let mut info = BeamVerticalInfo {
            top_connector: e.connector,
            top_edge_id: Some(e.id),
            top_z_m: top_pos[2],
            top_t: top.t,
            top_edge_up,
            in_cab: top.in_cab,
            on_ramp: e.connector == Some(ConnectorKind::Ramp),
            ..BeamVerticalInfo::default()
        };

        let mut nodes = [(0 as NodeIdx, 0.0f32); 16];
        let n_nodes = self.nearby_nodes_8m(top.edge, top.t, &mut nodes);
        let check_dir = vz_hint.abs() > 0.12;
        let mut any_elevator: Option<(f32, NodeIdx, u32)> = None;
        for &(node, dist) in &nodes[..n_nodes] {
            let zn = graph.node_xyz(node)[2];
            for &(adj_e, other) in self.topo.incident(node) {
                let edge_ref = graph.edge(adj_e);
                let Some(conn) = edge_ref.connector else { continue };
                if !self.gate.can_enter(graph, adj_e, node) {
                    continue;
                }
                let zo = graph.node_xyz(other)[2];
                let cand = NearConnector { dist_m: dist, edge_id: edge_ref.id, target_z_m: zo };
                if conn == ConnectorKind::Elevator && any_elevator.is_none_or(|p| dist < p.0) {
                    any_elevator = Some((dist, edge_ref.from, edge_ref.id));
                }
                if check_dir && (zo - zn) * vz_hint <= 0.0 {
                    continue;
                }
                let slot = match conn {
                    ConnectorKind::Elevator => &mut info.near_elevator,
                    ConnectorKind::Escalator => &mut info.near_escalator,
                    ConnectorKind::Stairs => &mut info.near_stairs,
                    _ => continue,
                };
                if slot.is_none_or(|prev| cand.dist_m < prev.dist_m) {
                    *slot = Some(cand);
                }
            }
        }

        // Match an elevator shaft stop landing near `z_ref_now` (for `Stopped` / `Arrived`).
        if let Some(z_now) = z_ref_now {
            let seed_node = if top.in_cab || e.connector == Some(ConnectorKind::Elevator) {
                Some((c.near_node(top.edge, top.t), e.id))
            } else {
                any_elevator.map(|(_, from, eid)| (from, eid))
            };
            if let Some((start_node, default_edge_id)) = seed_node {
                info.cab_stop = self.match_elevator_stop(start_node, default_edge_id, z_now, 1.1);
            }
        }
        info
    }

    #[inline(never)]
    fn match_elevator_stop(&self, start_node: NodeIdx, default_edge_id: u32, z_now: f32, tol_m: f32) -> Option<StopMatch> {
        let graph = self.pkg.graph();
        let g_ref = self.locked.unwrap_or_else(|| self.topo.node_group[start_node as usize]);
        let mut stack = [(0 as NodeIdx, 0u32); 12];
        let mut len = 1usize;
        stack[0] = (start_node, default_edge_id);
        let mut idx = 0;
        let mut best: Option<(f32, StopMatch)> = None;
        while idx < len {
            let (u, eid) = stack[idx];
            idx += 1;
            let zu = graph.node_xyz(u)[2];
            let err = (zu - z_now).abs();
            let g_u = self.topo.node_group[u as usize];
            let eff_tol = self.landing_tol(g_ref, g_u, tol_m);
            let elev_deg = self
                .topo
                .incident(u)
                .iter()
                .filter(|&&(edge, _)| graph.edge(edge).connector == Some(ConnectorKind::Elevator) && !self.gate.is_blocked(edge))
                .count();
            if err <= eff_tol && best.is_none_or(|(be, _)| err < be) {
                best = Some((err, StopMatch { group: g_u, level: graph.node_level(u), z_m: zu, is_terminal: elev_deg <= 1, edge_id: eid }));
            }
            for &(edge, v) in self.topo.incident(u) {
                if graph.edge(edge).connector != Some(ConnectorKind::Elevator) || self.gate.is_blocked(edge) {
                    continue;
                }
                if !stack[..len].iter().any(|&(n, _)| n == v) && len < stack.len() {
                    stack[len] = (v, graph.edge(edge).id);
                    len += 1;
                }
            }
        }
        best.map(|(_, m)| m)
    }

    /// Residual #2: caps how long `adapt_drift` stays suppressed when radio goes
    /// silent after a cold start, without clearing `baro_ref_provisional` (so a
    /// wrong-floor cold start still never hard-vetoes a true-floor radio fix).
    fn maybe_expire_provisional_baro(&mut self, now_ms: i64) {
        if !self.baro_drift_suppressed {
            return;
        }
        let timed_out = self.baro_ref_provisional_since_ms.is_some_and(|t| now_ms.saturating_sub(t) >= PROVISIONAL_BARO_TIMEOUT_MS);
        let walked_out = self.baro_ref_provisional_walked_m >= PROVISIONAL_BARO_MAX_WALK_M;
        if timed_out || walked_out {
            self.baro_drift_suppressed = false;
            self.baro_ref_provisional_since_ms = None;
            self.baro_ref_provisional_walked_m = 0.0;
        }
    }

    fn update_suggested_group(&mut self, now_ms: i64) {
        let Some(locked) = self.locked else {
            self.suggested_group = None;
            return;
        };
        let Some(s) = self.summary(Some(locked)) else {
            self.suggested_group = None;
            return;
        };
        if let Some((cand_group, cand_mass, _)) = s.best_settled {
            if cand_group != locked && cand_mass >= 0.70 {
                self.suggested_group = Some(cand_group);
                return;
            }
        }
        if self.baro_height(now_ms).is_none() {
            if let Some((alt_group, alt_mass)) = s.alt_settled {
                if alt_group != locked && alt_mass >= 0.30 {
                    self.suggested_group = Some(alt_group);
                    return;
                }
            }
        }
        self.suggested_group = None;
    }

    // --- Tier 1 -------------------------------------------------------------

    #[inline(never)]
    pub fn on_barometer(&mut self, mask: &GraphOverlayMask, sample: BaroSample) -> Option<PositionEstimate> {
        self.sync(mask);
        // A faulty reading must not move the input clock either.
        if !plausible_hpa(sample.pressure_hpa) || !self.admit(sample.timestamp_ms) {
            return self.cached_estimate();
        }
        // Detect long barometer silence (> 60 s) so we widen sigma for 30 s on resume.
        if self.last_baro_sample_ms.is_some_and(|prev| sample.timestamp_ms.saturating_sub(prev) > LONG_GAP_MS) {
            self.baro_reacquire_until_ms = Some(sample.timestamp_ms.saturating_add(LONG_GAP_REACQUIRE_MS));
        }
        let mut out = self.baro.push(sample.timestamp_ms, sample.pressure_hpa);
        if out.out_of_order {
            self.stats.dropped_out_of_order += 1;
            return self.cached_estimate();
        }
        self.last_baro_sample_ms = Some(sample.timestamp_ms);
        if let Some(z) = self.pending_calibration_z.take() {
            self.baro_ref = Some((out.filtered_hpa, z));
        }
        self.maybe_expire_provisional_baro(sample.timestamp_ms);

        // Topology-corroborated `quarantine_peek()`: fast elevator confirmation ONLY
        // when the pressure wave is non-violent, monotonic, >= 0.25 hPa, and an
        // open vertical connector within 8 m of the beam lands near the plateau.
        let mut baro_violent = false;
        if out.piston_spike_rejected {
            self.vertical.on_piston_rejected(sample.timestamp_ms);
        }
        if out.quarantined && !self.hmm.is_empty() {
            if let Some(peek) = self.baro.quarantine_peek(sample.timestamp_ms) {
                baro_violent = peek.violent;
                let sparse_baro = self.baro.median_dt_ms() >= 800;
                let sparse_ok = !sparse_baro || self.has_recent_elevator_impulse(sample.timestamp_ms, 15_000) || peek.age_ms >= 6_000;
                if !self.baro_ref_provisional
                    && !peek.violent
                    && peek.monotonic
                    && peek.delta_hpa.abs() >= self.config.baro.min_transition_hpa
                    && peek.age_ms >= 2_000
                    && peek.plateau_ms >= 1_000
                    && sparse_ok
                {
                    if let Some((p_ref, z_ref)) = self.baro_ref {
                        let z_plat = z_ref + height_above_m(peek.plateau_hpa, p_ref);
                        if z_plat.is_finite() && self.corroborate_vertical_landing(z_plat) {
                            if let Some(new_med) = self.baro.accept_quarantine_plateau(sample.timestamp_ms) {
                                out.filtered_hpa = new_med;
                                out.quarantined = false;
                                out.transition_confirmed = true;
                            }
                        }
                    }
                }
            }
        }

        // Fast barometer channel (1.5 s weighted median including non-violent quarantined samples).
        let fast_hpa = self.baro.fast_hpa(sample.timestamp_ms);
        let z_fast = self.baro_ref.and_then(|(p_ref, z_ref)| fast_hpa.map(|fp| z_ref + height_above_m(fp, p_ref))).filter(|z| z.is_finite());
        if !baro_violent && !out.piston_spike_rejected {
            if let Some(zf) = z_fast {
                self.vertical.push_fast_z(sample.timestamp_ms, zf);
            }
        }

        self.last_baro = Some(out);
        if self.hmm.is_empty() {
            return None;
        }
        if out.transition_confirmed {
            self.divergence = Some(Divergence::default());
        }

        // Update vertical classifier on the fast barometer channel.
        let vz_hint = self.vertical.estimate_vz(sample.timestamp_ms);
        let vinfo = self.beam_vertical_info(z_fast, vz_hint);
        self.vertical.update(sample.timestamp_ms, z_fast, baro_violent, out.transition_confirmed, &vinfo);

        let due = out.transition_confirmed
            || out.piston_spike_rejected
            || self.last_baro_hmm_ms.is_none_or(|t| sample.timestamp_ms.saturating_sub(t) >= self.config.baro_update_ms);
        // A quarantined filter holds its pre-excursion value: re-applying
        // that stale height every second would wear down the hypotheses of
        // a traveller who really is climbing. Steps alone carry the beam
        // until the filter decides.
        let mut hmm_updated = false;
        if let (true, false, Some(z)) = (due, out.quarantined, self.baro_height(sample.timestamp_ms)) {
            let baro_moved = self.baro_ref.is_some_and(|(_, z_ref)| (z - z_ref).abs() > self.config.hmm.branch_gate_m);
            if !self.baro_ref_provisional || out.transition_confirmed || baro_moved {
                let reacquire = self.baro_reacquire_until_ms.is_some_and(|until| sample.timestamp_ms <= until);
                let baro_sigma = if reacquire { self.config.baro_sigma_m * 1.5 } else { self.config.baro_sigma_m };
                // Climb edges need actual steps (`F-1`, `F-9`): a standing traveller
                // (`steps_since_altitude == 0`) cannot climb stairs on an HVAC offset.
                let climb_budget_m = if self.steps_since_altitude == 0 { 0.0 } else { 0.6 * self.steps_since_altitude as f32 + 0.3 };
                let allow_branch = !self.on_isolated_platform();
                self.hmm.altitude_with_climb_budget(ctx(&self.pkg, &self.topo, &self.gate), z, baro_sigma, allow_branch, climb_budget_m);
                self.track_connector_edge();
                self.hmm_version = self.hmm_version.wrapping_add(1);
                self.steps_since_altitude = 0;
                hmm_updated = true;
                // A slow climb (stairs, an escalator) may never trip the filter's
                // transition detector: a settled reading the beam cannot follow
                // arms the same watch. `check_divergence` disarms it as soon as
                // the best state agrees again, and only a mismatch lasting
                // `divergence_ms` of consecutive updates reseeds.
                if self.divergence.is_none() && self.best_z().is_some_and(|best| (best - z).abs() > self.config.hmm.branch_gate_m) {
                    self.divergence = Some(Divergence::default());
                }
                if self.check_divergence(sample.timestamp_ms, z) {
                    // Score the reseeded states against the same reading.
                    self.hmm.altitude_with_climb_budget(ctx(&self.pkg, &self.topo, &self.gate), z, baro_sigma, false, 0.0);
                    self.track_connector_edge();
                }
                self.last_baro_hmm_ms = Some(sample.timestamp_ms);
                self.last_fast_baro_hmm_ms = Some(sample.timestamp_ms);
                self.update_floor_lock(sample.timestamp_ms, out.transition_confirmed, false);
                self.adapt_drift(sample.timestamp_ms, z, out.raw_hpa, out.filtered_hpa);
            } else if !self.baro_drift_suppressed {
                self.last_baro_hmm_ms = Some(sample.timestamp_ms);
                self.adapt_drift(sample.timestamp_ms, z, out.raw_hpa, out.filtered_hpa);
            }
        } else if !baro_violent
            && self.vertical.is_active_motion()
            && self.last_fast_baro_hmm_ms.is_none_or(|t| sample.timestamp_ms.saturating_sub(t) >= FAST_BARO_HMM_MS)
        {
            if let Some(zf) = z_fast {
                let climb_budget_m = if self.steps_since_altitude == 0 { 0.0 } else { 0.6 * self.steps_since_altitude as f32 + 0.3 };
                self.hmm.altitude_fast_on_connectors(ctx(&self.pkg, &self.topo, &self.gate), zf, climb_budget_m);
                self.track_connector_edge();
                self.last_fast_baro_hmm_ms = Some(sample.timestamp_ms);
                hmm_updated = true;
            }
        }
        // Zero-step / wheelchair rider alighting at an intermediate elevator stop:
        // once the barometer stays flat longer than any door dwell, release `in_cab`
        // onto the landing so `update_floor_lock` commits the storey cleanly.
        let at_inter_cab = z_fast.is_some()
            && !baro_violent
            && !out.quarantined
            && self.hmm.hypotheses().first().is_some_and(|h| h.in_cab && ctx(&self.pkg, &self.topo, &self.gate).is_intermediate_elevator_stop(h.edge, h.t));
        if !at_inter_cab || vz_hint.abs() >= 0.20 {
            self.in_cab_plateau_since_ms = None;
        } else if vz_hint.abs() < 0.10 {
            let since = *self.in_cab_plateau_since_ms.get_or_insert(sample.timestamp_ms);
            if sample.timestamp_ms.saturating_sub(since) >= CAB_INTERMEDIATE_ALIGHT_MS {
                self.in_cab_plateau_since_ms = None;
                let c = ctx(&self.pkg, &self.topo, &self.gate);
                if self.hmm.release_cab_at_intermediate(c) {
                    self.hmm_version = self.hmm_version.wrapping_add(1);
                    self.update_floor_lock(sample.timestamp_ms, true, false);
                    hmm_updated = true;
                }
            }
        }
        if hmm_updated {
            let vinfo2 = self.beam_vertical_info(self.baro_height(sample.timestamp_ms).or(z_fast), vz_hint);
            self.vertical.update(sample.timestamp_ms, z_fast, baro_violent, out.transition_confirmed, &vinfo2);
            self.update_suggested_group(sample.timestamp_ms);
        }
        Some(self.emit(mask, sample.timestamp_ms, Tier::Sensor, None))
    }

    #[inline(never)]
    pub fn on_step(&mut self, mask: &GraphOverlayMask, step: PdrStep) -> Option<PositionEstimate> {
        self.sync(mask);
        // Validate before admitting: a malformed step must not move the input clock.
        let valid = step.step_length_m.is_finite() && step.step_length_m > 0.0 && step.heading_deg.is_finite();
        if !valid || !self.admit_step(step.timestamp_ms) || self.hmm.is_empty() {
            return self.cached_estimate();
        }
        let top = self.hmm.hypotheses().first();
        let was_vertical = top.is_some_and(|h| h.in_cab || self.topo.motion(h.edge).vertical());
        let prev_locked = self.locked;
        let length = step.step_length_m * self.stride_scale;
        let in_elevator =
            top.is_some_and(|h| h.in_cab || (self.pkg.graph().edge(h.edge).connector == Some(ConnectorKind::Elevator) && h.t > 1e-4 && h.t < 1.0 - 1e-4));
        let is_outdoor = top.is_some_and(|h| self.pkg.graph().edge(h.edge).outdoor);
        let (heading_deg, sigma_deg) = self.heading_filter.on_step(&step, length, in_elevator, is_outdoor);
        self.hmm.step(ctx(&self.pkg, &self.topo, &self.gate), length, heading_deg, sigma_deg);
        self.track_connector_edge();
        self.hmm_version = self.hmm_version.wrapping_add(1);
        let step_walked = length.clamp(0.0, 2.5);
        self.walked_since_fix_m += step_walked;
        self.walked_since_emit_m += step_walked;
        if self.baro_drift_suppressed {
            self.baro_ref_provisional_walked_m += step_walked;
        }
        if !self.hmm.hypotheses().first().is_some_and(|h| h.in_cab) {
            self.in_cab_plateau_since_ms = None;
        }
        self.steps_since_altitude = self.steps_since_altitude.saturating_add(1);
        self.last_step_ms = Some(self.last_step_ms.map_or(step.timestamp_ms, |prev| prev.max(step.timestamp_ms)));
        self.heading = Some(heading_deg);
        self.vertical.on_step(step.timestamp_ms);

        // Connector-exit reset, authored exit-axis yaw lock & barometer-less climb-bearing tracking.
        let mut applied_authored_exit = false;
        if let Some(top) = self.hmm.hypotheses().first().copied() {
            let motion = self.topo.motion(top.edge);
            let now_group = ctx(&self.pkg, &self.topo, &self.gate).group(top.edge, top.t);
            if !top.in_cab && motion == Motion::Flat {
                let exited_connector = was_vertical && prev_locked.is_some_and(|g| g != now_group);
                if exited_connector {
                    self.walked_since_fix_m = 0.0;
                }
                let authored = self.pending_exit_bearing_deg.take().or_else(|| {
                    (exited_connector && !self.exit_bearing_applied)
                        .then(|| prev_locked.and_then(|prev| self.connector_exit_bearing(prev, now_group)))
                        .flatten()
                });
                if let Some(bearing) = authored {
                    self.heading_filter.observe_exit_axis(bearing);
                    self.exit_axis_steps_left = self.exit_axis_steps_left.saturating_sub(1);
                    self.last_connector_edge = None;
                    if exited_connector {
                        self.exit_bearing_applied = true;
                    }
                    applied_authored_exit = true;
                }
            }
            if motion == Motion::Climb {
                self.climb_bearing_deg = Some(heading_deg);
                self.post_climb_turned = false;
            } else if motion == Motion::Flat && self.baro_height(step.timestamp_ms).is_none() {
                if let Some(cb) = self.climb_bearing_deg {
                    if angle_diff_deg(heading_deg, cb).abs() >= 30.0 {
                        self.post_climb_turned = true;
                    }
                }
            }
        }

        self.maybe_expire_provisional_baro(step.timestamp_ms);
        self.update_corridor_alignment(applied_authored_exit);
        self.update_floor_lock(step.timestamp_ms, false, false);
        let vz_hint = self.vertical.estimate_vz(step.timestamp_ms);
        let vinfo = self.beam_vertical_info(self.baro_height(step.timestamp_ms), vz_hint);
        self.vertical.update(step.timestamp_ms, None, false, false, &vinfo);
        self.update_suggested_group(step.timestamp_ms);
        Some(self.emit(mask, step.timestamp_ms, Tier::Sensor, None))
    }

    #[inline]
    fn clear_connector_state(&mut self) {
        self.last_connector_edge = None;
        self.pending_exit_bearing_deg = None;
        self.exit_bearing_applied = false;
    }

    #[inline]
    fn track_connector_edge(&mut self) {
        let c = ctx(&self.pkg, &self.topo, &self.gate);
        if let Some(top) = self.hmm.hypotheses().first() {
            if self.pkg.graph().edge(top.edge).connector.is_some() && (top.in_cab || self.topo.motion(top.edge).vertical()) {
                // Keep `pending_exit_bearing_deg` intact while parked in-cab at the
                // committed floor's arrival landing waiting for doors to open.
                let parked_on_locked = self.locked.is_some() && c.settled_group_hyp(top) == self.locked;
                if !parked_on_locked {
                    if self.last_connector_edge != Some(top.edge) {
                        self.exit_bearing_applied = false;
                        self.pending_exit_bearing_deg = None;
                    }
                    self.last_connector_edge = Some(top.edge);
                }
            } else if !top.in_cab && self.topo.motion(top.edge) == Motion::Flat && self.locked.is_some_and(|g| g == c.group(top.edge, top.t)) {
                // Abandoned climb: leading hypothesis returned to flat floor on the locked storey.
                self.last_connector_edge = None;
                self.exit_bearing_applied = false;
            }
        }
    }

    #[inline(never)]
    fn edge_exit_bearing(&self, edge: EdgeIdx, new_group: GroupIdx) -> Option<f32> {
        let e = self.pkg.graph().edge(edge);
        e.connector?;
        let fg = self.topo.node_group[e.from as usize];
        let tg = self.topo.node_group[e.to as usize];
        if tg == new_group && fg != new_group {
            e.exit_bearing_deg(false)
        } else if fg == new_group && tg != new_group {
            e.exit_bearing_deg(true)
        } else {
            None
        }
    }

    /// Resolves the authored exit bearing (`end_bearing_deg` for `from → to`,
    /// `start_bearing_deg` for `to → from`) of the vertical connector connecting
    /// `prev_group` to `new_group`.
    #[inline(never)]
    fn connector_exit_bearing(&self, prev_group: GroupIdx, new_group: GroupIdx) -> Option<f32> {
        if let Some(edge) = self.last_connector_edge {
            if let Some(b) = self.edge_exit_bearing(edge, new_group) {
                return Some(b);
            }
        }
        let top = self.hmm.hypotheses().first()?;
        if let Some(b) = self.edge_exit_bearing(top.edge, new_group) {
            return Some(b);
        }
        let node = ctx(&self.pkg, &self.topo, &self.gate).near_node(top.edge, top.t);
        let mut found = None;
        for &(edge, other) in self.topo.incident(node) {
            if self.topo.node_group[other as usize] == prev_group {
                if let Some(b) = self.edge_exit_bearing(edge, new_group) {
                    if found.is_some() {
                        return None;
                    }
                    found = Some(b);
                }
            }
        }
        found
    }

    /// Updates straight-corridor tracking and feeds corridor-alignment /
    /// connector-exit observations into [`HeadingFilter`].
    fn update_corridor_alignment(&mut self, skip_exit_axis: bool) {
        let c = ctx(&self.pkg, &self.topo, &self.gate);
        let Some(s) = self.hmm.summary(c, self.locked) else {
            self.corridor_run = CorridorRun::default();
            return;
        };
        let cur = [s.xyz[0], s.xyz[1]];
        if self.topo.motion(s.edge) != Motion::Flat || s.cluster_mass < 0.85 {
            self.corridor_run = CorridorRun { last_xy: Some(cur), bearing_deg: None, run_m: 0.0 };
            return;
        }
        let Some(prev) = self.corridor_run.last_xy else {
            self.corridor_run.last_xy = Some(cur);
            return;
        };
        let (dx, dy) = (cur[0] - prev[0], cur[1] - prev[1]);
        let dist = dx.hypot(dy);
        if dist < 0.15 {
            return;
        }
        let move_bearing = dx.atan2(dy).to_degrees().rem_euclid(360.0);
        let Some(dir_deg) = c.edge_bearing_deg(s.edge, s.t).map(|eb| orient_axis(eb, move_bearing)) else {
            self.corridor_run = CorridorRun { last_xy: Some(cur), bearing_deg: None, run_m: 0.0 };
            return;
        };
        if !skip_exit_axis && self.exit_axis_steps_left > 0 {
            self.exit_axis_steps_left -= 1;
            self.heading_filter.observe_exit_axis(dir_deg);
        }
        match self.corridor_run.bearing_deg {
            Some(prev_b) if angle_diff_deg(dir_deg, prev_b).abs() < 10.0 => {
                self.corridor_run.run_m += dist;
                self.corridor_run.last_xy = Some(cur);
                if self.corridor_run.run_m >= 8.0 {
                    let width = self.pkg.graph().edge(s.edge).width_m;
                    self.heading_filter.observe_corridor(dir_deg, width, s.cluster_mass);
                }
            }
            _ => {
                self.corridor_run = CorridorRun { last_xy: Some(cur), bearing_deg: Some(dir_deg), run_m: dist };
            }
        }
    }

    fn update_floor_lock(&mut self, now_ms: i64, baro_confirmed: bool, from_radio: bool) {
        // Settled-mass floor lock (`F-1`): mid-connector and intermediate-stop
        // cab hypotheses never commit a storey.
        let Some((cand_group, cand_mass, cand_z)) = self.summary(None).and_then(|s| s.best_settled) else {
            self.switch_candidate = None;
            return;
        };
        let Some(locked) = self.locked else {
            if cand_mass > 0.6 {
                self.commit_floor(cand_group, now_ms);
            }
            return;
        };
        if cand_group == locked {
            self.switch_candidate = None;
            self.suggested_group = None;
            return;
        }
        let baro_z = self.baro_height(now_ms);
        let quarantined = self.last_baro.is_some_and(|b| b.quarantined);
        let baro_agrees = match baro_z {
            Some(z) => {
                let locked_z = self.group_z_m(locked);
                let gap = (locked_z - cand_z).abs().max(1.0);
                let base = (0.35 * gap).clamp(1.2, 2.5);
                let tolerance =
                    if self.storey_pair_estimated(locked, cand_group) { 2.5_f32.min(0.48 * gap.min(self.topo.min_storey_gap_m)).max(base) } else { base };
                !quarantined && (z - cand_z).abs() <= tolerance
            }
            None => true,
        };
        // Layer 4 hard platform lock: suppress uncorroborated floor switches while
        // on an isolated platform, but never let a single lingering platform peak
        // block a commit once settled barometer agrees with `cand_group`.
        if !self.baro_ref_provisional && self.on_isolated_platform() && !(baro_z.is_some() && baro_agrees) {
            self.switch_candidate = None;
            self.suggested_group = None;
            return;
        }
        // Without a barometer, PDR-only stair climbs surface `suggested_group`
        // and only auto-commit after post-landing turn disambiguation (or radio).
        if baro_z.is_none() && !from_radio && !self.post_climb_turned {
            if cand_mass >= 0.70 {
                self.suggested_group = Some(cand_group);
            }
            self.switch_candidate = None;
            return;
        }
        let consistent = baro_agrees || (self.baro_ref_provisional && !quarantined);
        let in_dwell = self.last_commit_ms.is_some_and(|t| now_ms.saturating_sub(t) < FLOOR_DWELL_MS);
        let mass_threshold = if in_dwell { 0.95_f32.max(self.config.floor_switch_mass) } else { self.config.floor_switch_mass };
        // A confirmed barometer plateau (`max_spike_ms` + `plateau_ms`) with >= 95 %
        // settled landing mass commits immediately without waiting another 1 s baro tick.
        let needed = if baro_confirmed && cand_mass >= 0.95 {
            1
        } else if baro_z.is_some() {
            self.config.floor_switch_ticks
        } else {
            self.config.floor_switch_ticks_no_baro
        };
        if cand_mass >= mass_threshold && consistent {
            let count = match self.switch_candidate {
                Some((g, n)) if g == cand_group => n + 1,
                _ => 1,
            };
            if count >= needed {
                let exit_bearing = if !from_radio && !self.exit_bearing_applied { self.connector_exit_bearing(locked, cand_group) } else { None };
                self.commit_floor(cand_group, now_ms);
                self.stats.floor_switches += 1;
                self.exit_axis_steps_left = 3;
                self.last_connector_edge = None;
                self.pending_exit_bearing_deg = exit_bearing;
                self.exit_bearing_applied = false;
                self.suggested_group = None;
                self.climb_bearing_deg = None;
                self.post_climb_turned = false;
                if !from_radio {
                    // Connector exit pins horizontal position to the landing: reset PDR drift.
                    self.walked_since_fix_m = 0.0;
                }
                if self.baro_ref_provisional {
                    if baro_confirmed && baro_agrees {
                        // PR-P1 Residual #1: only promote provisional `baro_ref` on a
                        // barometric transition if >= 1 post-cold-start radio fix also
                        // agreed with the locked floor (`confirm_count >= 2`).
                        if self.baro_ref_confirm_count >= 2 {
                            self.baro_ref_provisional = false;
                            self.baro_drift_suppressed = false;
                            self.baro_ref_confirm_count = 0;
                            self.baro_ref_provisional_since_ms = None;
                            self.baro_ref_provisional_walked_m = 0.0;
                        }
                    } else if !baro_agrees {
                        self.calibrate_baro(now_ms, cand_z, None, false);
                        self.baro_drift_suppressed = true;
                        self.baro_ref_confirm_count = 1;
                        self.baro_ref_provisional_since_ms = Some(now_ms);
                        self.baro_ref_provisional_walked_m = 0.0;
                    }
                }
            } else {
                self.switch_candidate = Some((cand_group, count));
            }
        } else {
            self.switch_candidate = None;
        }
    }

    /// Moves the lock. Whatever divergence was being watched was a doubt
    /// about the storey just left: the next barometer update re-arms it if
    /// the beam still disagrees, so the new storey's confidence is not
    /// capped by the old storey's mismatch.
    fn commit_floor(&mut self, group: GroupIdx, now_ms: i64) {
        self.locked = Some(group);
        self.last_commit_ms = Some(now_ms);
        self.switch_candidate = None;
        self.divergence = None;
        let z = self.group_z_m(group);
        self.vertical.on_floor_committed(now_ms, group, z);
    }

    /// After a confirmed transition, and after the altitude update has
    /// let the beam branch: has the best state followed the barometer to
    /// `z_baro`? If it has stayed more than `branch_gate_m` away through
    /// `divergence_ms` of consecutive updates, reseed once at the vertical
    /// connectors leaving the locked storey that reach that height. Returns
    /// true when states were added; the caller scores them.
    fn check_divergence(&mut self, timestamp_ms: i64, z_baro: f32) -> bool {
        let Some(mut divergence) = self.divergence else { return false };
        let c = ctx(&self.pkg, &self.topo, &self.gate);
        let Some(best) = self.hmm.hypotheses().first().map(|h| c.pos(h.edge, h.t)) else { return false };
        if (best[2] - z_baro).abs() <= self.config.hmm.branch_gate_m {
            self.divergence = None;
            return false;
        }
        let paused = divergence.last_check_ms.is_some_and(|last| timestamp_ms.saturating_sub(last) > 2 * self.config.baro_update_ms);
        divergence.last_check_ms = Some(timestamp_ms);
        if paused {
            divergence.mismatch_since_ms = None;
        }
        let since = *divergence.mismatch_since_ms.get_or_insert(timestamp_ms);
        let mut reseeded = false;
        if timestamp_ms.saturating_sub(since) >= self.config.divergence_ms {
            divergence.diverged = true;
            if !divergence.reseeded {
                // The traveller boarded on the locked storey: seed from its
                // connectors nearest its states, or nearest the beam when
                // the beam has fled it entirely (back up the flight it came
                // down, say). Failing that, from the beam's own storey.
                let best = self.summary(None);
                let on_locked = self.locked.and_then(|locked| self.summary(Some(locked)).filter(|s| s.group == locked));
                let origins = [self.locked.zip(on_locked.as_ref().or(best.as_ref())).map(|(g, s)| (g, s.xyz)), best.map(|s| (s.group, s.xyz))];
                let cfg = &self.config;
                let (sigma, penalty, connectors) = (cfg.divergence_sigma_m, cfg.divergence_penalty, cfg.divergence_max_connectors);
                let walked_recently = self.last_step_ms.is_some_and(|t| timestamp_ms.saturating_sub(t) <= 15_000);
                let est_radius = 2.2_f32.min(0.48 * self.topo.min_storey_gap_m);
                let mut target_estimated = false;
                for (idx, l) in self.pkg.levels().all().iter().enumerate() {
                    if l.elevation_is_estimated() && (self.pkg.level_package_z_m(idx as LevelIdx) - z_baro).abs() <= est_radius {
                        target_estimated = true;
                        break;
                    }
                }
                let base_gate = (0.25 * self.topo.min_storey_gap_m).clamp(0.8, 1.5);
                for (group, xyz) in origins.into_iter().flatten() {
                    let landing_gate = if self.group_elevation_estimated(group) || target_estimated {
                        2.2_f32.min(0.45 * self.topo.min_storey_gap_m).max(base_gate)
                    } else {
                        base_gate
                    };
                    if self.hmm.reseed_vertical_filtered(c, group, [xyz[0], xyz[1]], z_baro, sigma, penalty, connectors, walked_recently, landing_gate) > 0 {
                        reseeded = true;
                        break;
                    }
                }
                // A reseed that found no connector reaching the barometer's
                // height is retried on the next update.
                divergence.reseeded = reseeded;
                self.stats.divergence_reseeds += u32::from(reseeded);
            }
        }
        self.divergence = Some(divergence);
        reseeded
    }

    /// Re-references the barometer toward the locked storey's height while
    /// the traveller is confidently on flat floor: weather and ventilation
    /// drift never accumulate into a floor error. Suspended during slow
    /// vertical starts, transit, or mode ambiguity (`F-10` / `F-16`).
    fn adapt_drift(&mut self, timestamp_ms: i64, z_baro: f32, raw_hpa: f32, filtered_hpa: f32) {
        let previous = self.last_drift_ms.replace(timestamp_ms);
        let (Some(locked), Some((p_ref, z_ref)), Some(previous)) = (self.locked, self.baro_ref, previous) else { return };
        if self.baro_drift_suppressed || self.last_baro.is_some_and(|b| b.quarantined) || self.mode_ambiguous {
            return;
        }
        // Suspend during slow vertical starts (raw pressure already diverging from median).
        if (raw_hpa - filtered_hpa).abs() > 0.06 {
            return;
        }
        let Some(s) = self.summary(Some(locked)) else { return };
        if s.group != locked || s.settled_mass < 0.95 || s.transit_mass > 0.05 || self.topo.motion(s.edge) != Motion::Flat {
            return;
        }
        let reacquire = self.baro_reacquire_until_ms.is_some_and(|until| timestamp_ms <= until);
        let max_residual = if reacquire { 2.0 } else { self.config.drift_max_residual_m.min(0.3 * self.topo.min_storey_gap_m) };
        let base_z = s.settled_z.unwrap_or(s.xyz[2]);
        let residual = base_z - z_baro;
        if residual.abs() > max_residual {
            return;
        }
        let dt = (timestamp_ms.saturating_sub(previous) as f32 / 1_000.0).clamp(0.0, 5.0);
        let still = self.last_step_ms.is_none_or(|t| timestamp_ms.saturating_sub(t) > 3_000);
        let tau = if still { self.config.drift_tau_still_s } else { self.config.drift_tau_walking_s };
        self.baro_ref = Some((p_ref, z_ref + residual * (dt / tau).min(1.0)));
    }

    // --- Tier 2 -------------------------------------------------------------

    /// Decodes a provider's raw input and fuses it.
    pub fn on_provider<P: PositioningProvider>(&mut self, mask: &GraphOverlayMask, provider: &P, raw: &P::Raw) -> Option<PositionEstimate> {
        let observation = provider.decode(&self.pkg, raw)?;
        self.on_radio(mask, &observation)
    }

    pub fn on_radio(&mut self, mask: &GraphOverlayMask, obs: &RadioObservation) -> Option<PositionEstimate> {
        self.sync(mask);
        let accuracy_ok = (0.0..=MAX_RADIO_ACCURACY_M).contains(&obs.accuracy_m);
        if !accuracy_ok || !obs.lon.is_finite() || !obs.lat.is_finite() || !self.admit(obs.timestamp_ms) {
            return self.cached_estimate();
        }
        let xy = to_xy(&self.pkg, obs.lon, obs.lat);
        if !xy.iter().all(|v| v.is_finite()) {
            return self.cached_estimate();
        }
        let gnss = obs.source == RadioSource::GnssOutdoor;
        // Gate on the accuracy the source claims; an inflated sigma would
        // widen the gate exactly for the source least worth trusting.
        let sigma_gate = obs.accuracy_m.max(obs.source.min_sigma_m());
        let level = if gnss {
            None
        } else {
            obs.level_id
                .as_deref()
                .and_then(|id| self.pkg.levels().index_of(id))
                .or_else(|| obs.floor_level.and_then(|fl| resolve_floor_level(self.pkg.levels(), fl)))
        };
        let mut obs_group = level.map(|l| self.pkg.levels().get(l).group);
        let here = self.summary(self.locked);

        // GNSS fuses at 1.0× its sigma outdoors (and on a plaza cold start),
        // inflated while the beam is inside a station.
        let indoor_gnss = gnss && here.as_ref().is_some_and(|h| !self.pkg.graph().edge(h.edge).outdoor);
        let sigma = if indoor_gnss { sigma_gate * self.config.gnss_indoor_inflation } else { sigma_gate };

        let Some(here) = here else {
            // No position yet: a radio fix with a storey can start the engine,
            // and so can a good GNSS fix on an outdoor plaza.
            let (seeds, cold_level) = if gnss {
                if obs.accuracy_m > GNSS_COLD_START_ACCURACY_M {
                    return None;
                }
                let (seeds, level) = self.outdoor_seeds(xy, sigma)?;
                obs_group = Some(self.pkg.levels().get(level).group);
                (seeds, level)
            } else {
                let level = level?;
                (self.seeds_around(xy, level, sigma), level)
            };
            if !self.hmm.add_projected(ctx(&self.pkg, &self.topo, &self.gate), &seeds, xy, sigma, 0.0, true) {
                return None;
            }
            let level = cold_level;
            self.locked = obs_group;
            self.last_commit_ms = None;
            self.divergence = None;
            self.walked_since_fix_m = 0.0;
            self.walked_since_emit_m = 0.0;
            self.streaks = [None; 4];
            self.reported_mode = None;
            self.challenger_ticks = 0;
            // Calibrate barometer reference provisionally on Tier 2 radio cold start:
            // promoted once corroborated by an anchor, confirmed barometric transition,
            // or >= 3 agreeing radio fixes on the locked floor.
            let z = self.summary(obs_group).map_or_else(|| self.pkg.level_package_z_m(level), |s| s.settled_z.unwrap_or(s.xyz[2]));
            self.calibrate_baro(obs.timestamp_ms, z, None, false);
            self.baro_ref_provisional = true;
            self.baro_drift_suppressed = true;
            self.baro_ref_confirm_count = 1;
            self.baro_ref_provisional_since_ms = Some(obs.timestamp_ms);
            self.baro_ref_provisional_walked_m = 0.0;
            self.stats.radio_accepted += 1;
            let telemetry = RadioTelemetry { source: obs.source, verdict: RadioVerdict::Accepted, mahalanobis_d2: 0.0 };
            return Some(self.emit(mask, obs.timestamp_ms, Tier::Radio, Some(telemetry)));
        };

        let sigma_est2 = here.spread_m.powi(2) + (self.drift_growth_per_m() * self.walked_since_fix_m).powi(2) + 1.0;
        let d2 = ((xy[0] - here.xyz[0]).powi(2) + (xy[1] - here.xyz[1]).powi(2)) / (sigma_gate * sigma_gate + sigma_est2);

        // Veto wrong-floor radio claims even during barometer quarantine (`F-7`):
        // while quarantined, `filtered_hpa` holds the last settled pre-wave height.
        // Stale barometers (`> BARO_STALE_MS`) return `None` and never veto (`F-6`).
        // Provisional radio cold-start references never hard-veto so true-floor fixes
        // can correct a wrong-floor cold start instead of locking it in.
        let floor_contradicted = if self.baro_ref_provisional {
            false
        } else {
            match (obs_group, self.locked) {
                (Some(g), Some(locked)) if g != locked => {
                    let here_z = here.settled_z.unwrap_or(here.xyz[2]);
                    match self.baro_height(obs.timestamp_ms) {
                        Some(z) => {
                            let baro_on_locked = here.group == locked && (z - here_z).abs() < 1.5;
                            let quarantined = self.last_baro.is_some_and(|b| b.quarantined);
                            let baro_contradicts_locked = !quarantined && (z - here_z).abs() >= 1.5;
                            baro_on_locked || (!baro_contradicts_locked && self.on_isolated_platform())
                        }
                        None => {
                            let d_xy = (xy[0] - here.xyz[0]).hypot(xy[1] - here.xyz[1]);
                            d_xy <= 15.0 && self.on_isolated_platform()
                        }
                    }
                }
                _ => false,
            }
        };
        // Outdoor GNSS gate (`G-GNSS`): a fix claiming worse than 30 m says
        // nothing, and indoors one fuses only within a short walk of an
        // outdoor node, so it never drags a traveller onto an exterior road.
        if gnss && (obs.accuracy_m > GNSS_MAX_ACCURACY_M || (indoor_gnss && !self.outdoor_within_reach(GNSS_OUTDOOR_REACH_M))) {
            return self.reject_radio(mask, obs, d2, RadioVerdict::Outlier);
        }
        let src_idx = obs.source.index();
        let mut verdict = if floor_contradicted {
            RadioVerdict::WrongFloor
        } else if d2.is_nan() || d2 > self.config.radio_gate_d2 {
            let agree = 2.0 * sigma_gate + 3.0;
            let (count, since_ms) = match self.streaks[src_idx] {
                Some(s) if (s.xy[0] - xy[0]).hypot(s.xy[1] - xy[1]) < agree => (s.count + 1, s.since_ms),
                _ => (1, obs.timestamp_ms),
            };
            self.streaks[src_idx] = Some(Streak { count, xy, since_ms });
            if count < self.config.radio_relocalize_after || gnss {
                RadioVerdict::Outlier
            } else if self.fix_reachable(xy, level, sigma, &here) {
                RadioVerdict::Relocalized
            } else {
                // Across a wall or a gate line: 8 fixes over 6 s, or a second
                // non-GNSS source with its own streak at the same spot.
                let sustained = count >= BARRIER_RELOCALIZE_FIXES && obs.timestamp_ms.saturating_sub(since_ms) >= BARRIER_RELOCALIZE_MS;
                let mut corroborated = false;
                for (i, s) in self.streaks.iter().enumerate() {
                    if i != src_idx && i != RadioSource::GnssOutdoor.index() {
                        if let Some(s) = s {
                            if s.count >= 2 && (s.xy[0] - xy[0]).hypot(s.xy[1] - xy[1]) < agree {
                                corroborated = true;
                                break;
                            }
                        }
                    }
                }
                if sustained || corroborated {
                    RadioVerdict::Relocalized
                } else {
                    RadioVerdict::Outlier
                }
            }
        } else {
            RadioVerdict::Accepted
        };

        match verdict {
            RadioVerdict::WrongFloor | RadioVerdict::Outlier => self.stats.radio_rejected += 1,
            RadioVerdict::Accepted => {
                self.stats.radio_accepted += 1;
                self.streaks[src_idx] = None;
                self.calibrate_stride(xy, here, sigma);
                if gnss {
                    if let Some(course) = obs.heading_deg.filter(|c| c.is_finite() && *c >= 0.0) {
                        self.heading_filter.observe_gnss_course(course.rem_euclid(360.0));
                    }
                } else if self.baro_ref_provisional {
                    if let Some(g) = obs_group {
                        if self.locked == Some(g) {
                            self.baro_ref_confirm_count = self.baro_ref_confirm_count.saturating_add(1);
                            if self.baro_ref_confirm_count >= 3 {
                                self.baro_ref_provisional = false;
                                self.baro_drift_suppressed = false;
                                self.baro_ref_confirm_count = 0;
                                self.baro_ref_provisional_since_ms = None;
                                self.baro_ref_provisional_walked_m = 0.0;
                            }
                        } else {
                            self.baro_drift_suppressed = true;
                            self.baro_ref_confirm_count = 0;
                            self.baro_ref_provisional_since_ms = Some(obs.timestamp_ms);
                            self.baro_ref_provisional_walked_m = 0.0;
                        }
                    }
                }
                let floor = obs_group.filter(|_| !gnss).map(|g| (g, obs.source.wrong_floor_rate().max(1e-3).ln()));
                let shift = self.hmm.radio(ctx(&self.pkg, &self.topo, &self.gate), xy, sigma, floor);
                self.hmm_version = self.hmm_version.wrapping_add(1);
                // Seeds compete with the old beam at the old beam's scale.
                let seed_level = level.or_else(|| self.locked.map(|g| self.pkg.levels().groups()[g as usize].canonical_level));
                if let Some(seed_level) = seed_level {
                    let base = -shift - self.config.reseed_penalty;
                    let mut seeds = self.seeds_around(xy, seed_level, sigma);
                    if gnss {
                        seeds.retain(|&n| self.node_outdoor(n));
                    }
                    // Topological seed door: a seed the beam cannot walk to
                    // without a long detour or a gate is radio noise across a wall.
                    self.guard_seeds(&mut seeds, &here);
                    if !seeds.is_empty() {
                        self.hmm.add_projected(ctx(&self.pkg, &self.topo, &self.gate), &seeds, xy, sigma, base, false);
                    }
                }
                if sigma <= 5.0 {
                    self.walked_since_fix_m = 0.0;
                }
            }
            RadioVerdict::Relocalized => {
                let seed_level = level.or_else(|| self.locked.map(|g| self.pkg.levels().groups()[g as usize].canonical_level));
                let seeds = seed_level.map(|sl| self.seeds_around(xy, sl, sigma)).unwrap_or_default();
                let projected =
                    seed_level.is_some() && !seeds.is_empty() && self.hmm.add_projected(ctx(&self.pkg, &self.topo, &self.gate), &seeds, xy, sigma, 0.0, true);
                if !projected {
                    verdict = RadioVerdict::Outlier;
                    self.stats.radio_rejected += 1;
                } else {
                    self.stats.radio_relocalized += 1;
                    self.streaks = [None; 4];
                    self.divergence = None;
                    self.force_relocated = true;
                    self.reported_mode = None;
                    self.challenger_ticks = 0;
                    self.corridor_run = CorridorRun::default();
                    self.clear_connector_state();
                    self.hmm_version = self.hmm_version.wrapping_add(1);
                    if self.baro_ref.is_none() || self.baro_ref_provisional {
                        if let Some(new_group) = obs_group {
                            if self.locked != Some(new_group) {
                                self.commit_floor(new_group, obs.timestamp_ms);
                                let z = self
                                    .summary(Some(new_group))
                                    .map_or_else(|| self.pkg.level_package_z_m(seed_level.unwrap()), |s| s.settled_z.unwrap_or(s.xyz[2]));
                                self.calibrate_baro(obs.timestamp_ms, z, None, false);
                            }
                            if self.baro_ref_provisional {
                                self.baro_ref_provisional = false;
                                self.baro_drift_suppressed = false;
                                self.baro_ref_confirm_count = 0;
                                self.baro_ref_provisional_since_ms = None;
                                self.baro_ref_provisional_walked_m = 0.0;
                            }
                        } else {
                            self.locked = obs_group.or(self.locked);
                        }
                    }
                    self.walked_since_fix_m = 0.0;
                }
            }
        }
        if verdict != RadioVerdict::Accepted && verdict != RadioVerdict::Relocalized {
            let telemetry = RadioTelemetry { source: obs.source, verdict, mahalanobis_d2: d2 };
            return Some(self.emit(mask, obs.timestamp_ms, Tier::Sensor, Some(telemetry)));
        }
        self.update_floor_lock(obs.timestamp_ms, false, true);
        self.update_suggested_group(obs.timestamp_ms);
        let telemetry = RadioTelemetry { source: obs.source, verdict, mahalanobis_d2: d2 };
        Some(self.emit(mask, obs.timestamp_ms, Tier::Radio, Some(telemetry)))
    }

    /// The along-track part of a fix's residual, over the distance walked
    /// since the previous fix, says how far off the platform's step length
    /// is. Projects onto the best state's edge bearing (oriented with heading)
    /// so compass bias never corrupts stride calibration (`F-4`).
    fn calibrate_stride(&mut self, fix: [f32; 2], here: Summary, sigma: f32) {
        let walked = self.walked_since_fix_m;
        let (Some(heading), true) = (self.heading, self.config.stride_calibration_gain > 0.0) else { return };
        if walked < 1.5 || sigma > 5.0 || self.last_step_ms.is_none() {
            return;
        }
        let c = ctx(&self.pkg, &self.topo, &self.gate);
        let axis_deg = c.edge_bearing_deg(here.edge, here.t).map_or(heading, |eb| orient_axis(eb, heading));
        let (sin, cos) = axis_deg.to_radians().sin_cos();
        let along = (fix[0] - here.xyz[0]) * sin + (fix[1] - here.xyz[1]) * cos;
        let ratio = (1.0 + along / walked).clamp(0.5, 1.5);
        let gain = self.config.stride_calibration_gain * (walked / 5.0).min(1.0) / (1.0 + (sigma / 3.0).powi(2));
        let (lo, hi) = self.config.stride_scale_range;
        self.stride_scale = (self.stride_scale * (1.0 + gain * (ratio - 1.0))).clamp(lo, hi);
        self.stride_fixes = self.stride_fixes.saturating_add(1);
    }

    /// Learned multiplier on the platform's step length (1 until radio fixes calibrate it).
    pub fn stride_scale(&self) -> f32 {
        self.stride_scale
    }

    /// Radio fixes that calibrated [`stride_scale`](Self::stride_scale) here. A seed counts as none.
    pub fn stride_samples(&self) -> u8 {
        self.stride_fixes
    }

    /// Starts from a stride learned elsewhere, such as the station the
    /// traveller boarded at. It is clamped to `stride_scale_range`, and the
    /// sample count starts at 0, so this station's fixes go on learning.
    /// Nothing else changes: position, heading, floor lock and barometer
    /// reference belong to one station. A value that is not finite is ignored.
    pub fn seed_stride_scale(&mut self, stride_scale: f32) {
        if stride_scale.is_finite() {
            let (lo, hi) = self.config.stride_scale_range;
            self.stride_scale = stride_scale.clamp(lo, hi);
            self.stride_fixes = 0;
        }
    }

    /// Graph nodes around a radio fix on `level`'s storey; the HMM seeds
    /// states on the edges they touch.
    fn seeds_around(&self, xy: [f32; 2], level: LevelIdx, sigma: f32) -> Vec<NodeIdx> {
        let radius = (2.5 * sigma).max(10.0);
        let mut seeds: Vec<NodeIdx> = Vec::new();
        for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
            let (x, y) = (xy[0] + dx * sigma, xy[1] + dy * sigma);
            if let Some(snap) = self.pkg.snap_xy(x, y, level, LevelScope::Floor, radius) {
                if !seeds.contains(&snap.node) {
                    seeds.push(snap.node);
                }
            }
        }
        seeds
    }

    /// True when `node` touches an outdoor edge.
    fn node_outdoor(&self, node: NodeIdx) -> bool {
        let graph = self.pkg.graph();
        self.topo.incident(node).iter().any(|&(e, _)| graph.edge(e).outdoor)
    }

    /// Is an outdoor node within `radius_m` of walking from the beam?
    fn outdoor_within_reach(&mut self, radius_m: f32) -> bool {
        self.hmm.reach(ctx(&self.pkg, &self.topo, &self.gate), radius_m);
        let graph = self.pkg.graph();
        (0..graph.node_count() as NodeIdx).any(|n| self.hmm.reach_dist(n).is_some() && self.node_outdoor(n))
    }

    /// Outdoor-plaza nodes around a GNSS fix for a cold start: those within
    /// `max(2.5σ, 10 m)` of `xy` on the storey of the nearest one.
    fn outdoor_seeds(&self, xy: [f32; 2], sigma: f32) -> Option<(Vec<NodeIdx>, LevelIdx)> {
        let graph = self.pkg.graph();
        let r2 = (2.5 * sigma).max(10.0).powi(2);
        let d2 = |n: NodeIdx| {
            let p = graph.node_xyz(n);
            (p[0] - xy[0]).powi(2) + (p[1] - xy[1]).powi(2)
        };
        let near = |n: &NodeIdx| d2(*n) <= r2 && self.node_outdoor(*n);
        let nearest = (0..graph.node_count() as NodeIdx).filter(near).min_by(|&a, &b| d2(a).total_cmp(&d2(b)).then_with(|| a.cmp(&b)))?;
        let group = self.topo.node_group[nearest as usize];
        let seeds: Vec<NodeIdx> = (0..graph.node_count() as NodeIdx).filter(|n| near(n) && self.topo.node_group[*n as usize] == group).collect();
        Some((seeds, graph.node_level(nearest)))
    }

    /// Drops the radio seeds on the beam's own storey that the beam cannot
    /// walk to within `1.3 × straight line + 6 m` of `here` without crossing a
    /// fare gate. Seeds on another storey pass: a storey claim answers to the
    /// barometer veto and the wrong-floor likelihood, not to walking distance.
    fn guard_seeds(&mut self, seeds: &mut Vec<NodeIdx>, here: &Summary) {
        let graph = self.pkg.graph();
        let straight = |n: NodeIdx| {
            let p = graph.node_xyz(n);
            (p[0] - here.xyz[0]).hypot(p[1] - here.xyz[1])
        };
        let same_storey = |n: NodeIdx| self.topo.node_group[n as usize] == here.group;
        let far = seeds.iter().filter(|&&n| same_storey(n)).map(|&n| straight(n)).fold(f32::NEG_INFINITY, f32::max);
        if far == f32::NEG_INFINITY {
            return;
        }
        let radius = (SEED_DETOUR_FACTOR * far + SEED_DETOUR_SLACK_M + here.spread_m).min(SEED_REACH_MAX_M);
        self.hmm.reach(ctx(&self.pkg, &self.topo, &self.gate), radius);
        let before = seeds.len();
        let topo = &self.topo;
        let hmm = &self.hmm;
        seeds.retain(|&n| {
            topo.node_group[n as usize] != here.group
                || hmm.reach_dist(n).is_some_and(|walk| walk <= SEED_DETOUR_FACTOR * straight(n) + SEED_DETOUR_SLACK_M + here.spread_m)
        });
        self.stats.seeds_guarded += (before - seeds.len()) as u32;
    }

    /// Can the beam walk to a fix at `xy` (on `level`, or the locked storey)
    /// without a wall-sized detour or a fare gate?
    fn fix_reachable(&mut self, xy: [f32; 2], level: Option<LevelIdx>, sigma: f32, here: &Summary) -> bool {
        let Some(level) = level.or_else(|| self.locked.map(|g| self.pkg.levels().groups()[g as usize].canonical_level)) else { return true };
        let radius = (2.5 * sigma).max(10.0);
        let Some(snap) = self.pkg.snap_xy(xy[0], xy[1], level, LevelScope::Floor, radius) else { return false };
        let n = snap.node;
        if self.topo.node_group[n as usize] != here.group {
            return true;
        }
        let graph = self.pkg.graph();
        let p = graph.node_xyz(n);
        let straight = (p[0] - here.xyz[0]).hypot(p[1] - here.xyz[1]);
        let reach_radius = (SEED_DETOUR_FACTOR * straight + SEED_DETOUR_SLACK_M + here.spread_m).min(SEED_REACH_MAX_M);
        self.hmm.reach(ctx(&self.pkg, &self.topo, &self.gate), reach_radius);
        self.hmm.reach_dist(n).is_some_and(|walk| walk <= SEED_DETOUR_FACTOR * straight + SEED_DETOUR_SLACK_M + here.spread_m)
    }

    /// An outlier the engine refuses before the HMM sees it.
    fn reject_radio(&mut self, mask: &GraphOverlayMask, obs: &RadioObservation, d2: f32, verdict: RadioVerdict) -> Option<PositionEstimate> {
        self.stats.radio_rejected += 1;
        if self.hmm.is_empty() {
            return None;
        }
        let telemetry = RadioTelemetry { source: obs.source, verdict, mahalanobis_d2: d2 };
        Some(self.emit(mask, obs.timestamp_ms, Tier::Sensor, Some(telemetry)))
    }

    /// Dead-reckoning uncertainty growth per metre: calibrated strides drift less.
    fn drift_growth_per_m(&self) -> f32 {
        self.config.dr_growth_per_m * if self.stride_fixes >= 2 { CALIBRATED_DRIFT_FACTOR } else { 1.0 }
    }

    /// Honest accuracy (`G-CALIB`): spread plus calibrated drift growth; after
    /// `40 m` of PDR never better than Fair; in a unimodal straight corridor
    /// PDR alone never worse than Fair; two modes are as far apart as they are.
    fn honest_accuracy(&self, s: &Summary, mode_ambiguous: bool) -> f32 {
        let walked = self.walked_since_fix_m;
        let mut acc = (s.spread_m.powi(2) + (self.drift_growth_per_m() * walked).powi(2) + 0.25).sqrt();
        if walked >= PDR_FAIR_CAP_M {
            acc = acc.max(PDR_FAIR_ACCURACY_M);
            let straight = self.corridor_run.run_m >= 8.0 && s.cluster_mass >= 0.85 && !mode_ambiguous;
            if straight {
                acc = acc.min(STRAIGHT_CORRIDOR_MAX_ACCURACY_M.max(s.spread_m));
            }
        }
        if let Some(b) = s.mode_b.filter(|_| mode_ambiguous) {
            acc = acc.max(0.5 * (b.xyz[0] - s.mode_a.xyz[0]).hypot(b.xyz[1] - s.mode_a.xyz[1]));
        }
        if acc.is_finite() {
            acc.min(UNKNOWN_ACCURACY_M)
        } else {
            UNKNOWN_ACCURACY_M
        }
    }

    /// `zone_ambiguous` with hysteresis: the posterior straddles a gate line.
    fn update_zone_ambiguous(&mut self) {
        let paid = self.hmm.paid_mass(ctx(&self.pkg, &self.topo, &self.gate));
        let minority = paid.min(1.0 - paid);
        self.zone_ambiguous = if self.zone_ambiguous { minority >= ZONE_AMBIGUOUS_OFF } else { minority >= ZONE_AMBIGUOUS_ON };
    }

    // --- Output ---------------------------------------------------------------

    /// The floor lock is authoritative: only [`Self::update_floor_lock`]
    /// changes storey. Should every state on the locked storey die out (the
    /// beam wandered down a flight while the barometer was in quarantine),
    /// re-seed that storey under the best position rather than report a
    /// storey the lock never switched to.
    #[inline(never)]
    fn support_lock(&mut self) {
        let Some(locked) = self.locked else { return };
        if self.vertical.is_elevator_phase() || self.hmm.hypotheses().first().is_some_and(|h| h.in_cab) {
            return;
        }
        let c = ctx(&self.pkg, &self.topo, &self.gate);
        let Some(best) = self.hmm.summary(c, Some(locked)) else { return };
        if best.group == locked {
            return;
        }
        let level = self.pkg.levels().groups()[locked as usize].canonical_level;
        let sigma = best.spread_m.max(3.0);
        let seeds = self.seeds_around([best.xyz[0], best.xyz[1]], level, sigma);
        let base = self.hmm.max_logw() - self.config.reseed_penalty;
        self.hmm.add_projected(ctx(&self.pkg, &self.topo, &self.gate), &seeds, [best.xyz[0], best.xyz[1]], sigma, base, false);
    }

    /// Display-mode hysteresis (`F-3`): keeps the reported point on the mode
    /// nearest the previously reported position unless a challenger reaches
    /// `>= 0.70` of the storey's mass (or the kept mode drops `< 0.30`) for 2
    /// consecutive updates. Returns `(chosen_mode, mode_ambiguous, relocated)`.
    #[inline(never)]
    fn select_display_mode(&mut self, s: &Summary, now_ms: i64) -> (ModeCluster, bool, bool) {
        let mode_ambiguous = s.mode_b.is_some_and(|b| b.mass_frac >= 0.25 && (b.xyz[0] - s.mode_a.xyz[0]).hypot(b.xyz[1] - s.mode_a.xyz[1]) > 5.0);
        let (chosen, relocated) = match self.reported_mode {
            Some(prev) if prev.group == s.group => {
                let dt_s = (now_ms.saturating_sub(prev.last_ms) as f32 / 1_000.0).clamp(0.0, 30.0);
                let reach = 1.6 * dt_s + 1.5;
                let da = (s.mode_a.xyz[0] - prev.xy[0]).hypot(s.mode_a.xyz[1] - prev.xy[1]);
                let reloc_thresh = 4.0_f32.max(3.0 + 2.0 * self.walked_since_emit_m);
                let keep_b = s.mode_b.filter(|b| {
                    let db = (b.xyz[0] - prev.xy[0]).hypot(b.xyz[1] - prev.xy[1]);
                    db < da && da > 3.5 && db <= 4.0 + reach
                });
                if let Some(mb) = keep_b {
                    if s.mode_a.mass_frac >= 0.70 || mb.mass_frac < 0.30 {
                        if self.hmm_version != self.challenger_last_version {
                            self.challenger_last_version = self.hmm_version;
                            self.challenger_ticks = self.challenger_ticks.saturating_add(1);
                        }
                        if self.challenger_ticks >= 2 {
                            self.challenger_ticks = 0;
                            (s.mode_a, da > reloc_thresh)
                        } else {
                            (mb, false)
                        }
                    } else {
                        self.challenger_ticks = 0;
                        (mb, false)
                    }
                } else {
                    self.challenger_ticks = 0;
                    (s.mode_a, da > reloc_thresh)
                }
            }
            _ => {
                self.challenger_ticks = 0;
                (s.mode_a, false)
            }
        };
        self.reported_mode = Some(ReportedMode { xy: [chosen.xyz[0], chosen.xyz[1]], group: s.group, last_ms: now_ms });
        (chosen, mode_ambiguous, relocated)
    }

    #[inline(never)]
    fn emit(&mut self, mask: &GraphOverlayMask, timestamp_ms: i64, tier: Tier, radio: Option<RadioTelemetry>) -> PositionEstimate {
        self.support_lock();
        self.update_zone_ambiguous();
        self.seq += 1;
        let fence = self.fence(mask);
        let baro_alt = self.baro_height(timestamp_ms);
        let baro = self.last_baro.map(|b| BaroTelemetry {
            raw_hpa: b.raw_hpa,
            filtered_hpa: b.filtered_hpa,
            altitude_m: baro_alt,
            quarantined: b.quarantined,
            piston_spike_rejected: b.piston_spike_rejected,
            transition_confirmed: b.transition_confirmed,
            spikes_rejected_total: b.spikes_rejected_total,
        });
        let vertical: VerticalView = self.vertical.view(timestamp_ms);
        // At an intermediate elevator stop, report the observed stop's storey
        // with `floor_locked = false` so Arena 0's `Trip` fires `WrongStop`
        // without prematurely locking the map floor.
        let prefer =
            if vertical.mode == VerticalMode::Stopped && vertical.in_cab && vertical.stop_group != self.locked { vertical.stop_group } else { self.locked };
        let summary = self.summary(prefer);
        let (suggested_level, suggested_level_id) = match self.suggested_group.filter(|&g| self.locked != Some(g)) {
            Some(g) => {
                let lvl = self.pkg.levels().groups()[g as usize].canonical_level;
                (Some(lvl), Some(self.pkg.levels().get(lvl).level_id.clone()))
            }
            None => (None, None),
        };
        let suggested_group = suggested_level.and(self.suggested_group);
        let estimate = match summary {
            Some(s) => {
                let prev_reported_group = self.reported_mode.map(|rm| rm.group);
                let (chosen, mode_ambiguous, mode_relocated) = self.select_display_mode(&s, timestamp_ms);
                let relocated = self.force_relocated || mode_relocated;
                self.force_relocated = false;
                self.walked_since_emit_m = 0.0;
                self.mode_ambiguous = mode_ambiguous;

                let pkg = &self.pkg;
                let (graph, levels) = (pkg.graph(), pkg.levels());
                let c = ctx(pkg, &self.topo, &self.gate);
                let node = c.near_node(chosen.edge, chosen.t);
                let intermediate_stop = vertical.mode == VerticalMode::Stopped && vertical.in_cab;
                // While riding mid-shaft in an elevator cab (not paused at an
                // intermediate stop), hold the previously reported storey until
                // `Stopped` or `update_floor_lock` commits the arrival so
                // `level_id` never flashes ahead or reverts backwards across stops.
                let (report_group, level) = match self.locked {
                    Some(locked_g) if s.group != locked_g && (s.in_cab || self.vertical.is_elevator_phase()) && !intermediate_stop => {
                        let hold = prev_reported_group.unwrap_or(locked_g);
                        (hold, levels.groups()[hold as usize].canonical_level)
                    }
                    _ => (s.group, graph.node_level(node)),
                };
                if let Some(rm) = &mut self.reported_mode {
                    rm.group = report_group;
                }
                let interior = chosen.t > 1e-4 && chosen.t < 1.0 - 1e-4;
                let accuracy = self.honest_accuracy(&s, mode_ambiguous);
                let floor_locked = self.locked == Some(report_group) && !intermediate_stop;
                PositionEstimate {
                    fence,
                    seq: self.seq,
                    timestamp_ms,
                    tier,
                    xyz: chosen.xyz,
                    lon_lat: to_lon_lat(pkg, chosen.xyz[0], chosen.xyz[1]),
                    level_id: levels.get(level).level_id.clone(),
                    level: Some(level),
                    floor_short_name: levels.groups()[report_group as usize].short_name.clone(),
                    floor_locked,
                    // The barometer says the traveller left a storey the beam is still on.
                    floor_confidence: if self.divergence.is_some_and(|d| d.diverged) {
                        s.group_mass.min(self.config.diverged_floor_confidence)
                    } else {
                        s.group_mass
                    },
                    node_id: graph.node_id(node),
                    edge_id: interior.then(|| graph.edge(chosen.edge).id),
                    accuracy_m: accuracy,
                    heading_deg: self.heading,
                    hypotheses: self.hmm.hypotheses().len() as u32,
                    relocated,
                    vertical,
                    suggested_level_id,
                    suggested_level,
                    suggested_group,
                    walked_since_fix_m: self.walked_since_fix_m,
                    mode_ambiguous,
                    zone_ambiguous: self.zone_ambiguous,
                    baro,
                    radio,
                }
            }
            // Only reachable with an empty package graph; report the anchor.
            None => {
                let relocated = self.force_relocated;
                self.force_relocated = false;
                self.walked_since_emit_m = 0.0;
                self.mode_ambiguous = false;
                let pkg = &self.pkg;
                PositionEstimate {
                    fence,
                    seq: self.seq,
                    timestamp_ms,
                    tier,
                    xyz: [0.0; 3],
                    lon_lat: [pkg.manifest().anchor.lon, pkg.manifest().anchor.lat],
                    level_id: String::new(),
                    level: None,
                    floor_short_name: String::new(),
                    floor_locked: false,
                    floor_confidence: 0.0,
                    node_id: 0,
                    edge_id: None,
                    accuracy_m: UNKNOWN_ACCURACY_M,
                    heading_deg: self.heading,
                    hypotheses: 0,
                    relocated,
                    vertical,
                    suggested_level_id: None,
                    suggested_level: None,
                    suggested_group: None,
                    walked_since_fix_m: self.walked_since_fix_m,
                    mode_ambiguous: false,
                    zone_ambiguous: self.zone_ambiguous,
                    baro,
                    radio,
                }
            }
        };
        self.last = Some(estimate.clone());
        estimate
    }
}
