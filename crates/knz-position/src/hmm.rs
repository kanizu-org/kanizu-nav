//! Topology-locked hidden Markov model over the walking graph.
//!
//! A state is a point on the graph: an edge and an offset `t ∈ [0, 1]`
//! from its `from` node. The filter keeps a bounded beam of weighted
//! states (log domain) and three kinds of update:
//!
//! - **Step** (PDR). Every state walks exactly one step length along the
//!   graph in every direction the overlay lets it, branching at junctions.
//!   Each landing point is scored by how well the straight-line displacement
//!   matches the PDR vector `L·(sin θ, cos θ)`; the variance combines step
//!   length error, heading accuracy and a floor for corridor width. Steps
//!   may enter an open escalator in its running direction, never an elevator
//!   or other non-escalator riding connector, and never leave the graph, so
//!   there is no transition through a wall.
//! - **Altitude** (barometer). States are scored by
//!   `-(z_baro - z)² / 2σ²`. A state inside a ride follows the barometer
//!   along its connector. When the barometer says the traveller is a
//!   storey away, states branch onto vertical connectors within a short
//!   walking distance (multi-source Dijkstra over flat, open edges) —
//!   connector entry respects outages and escalator direction. This is the
//!   only way a state changes storey in normal operation.
//! - **Divergence reseed.** When the barometer has confirmed a storey change
//!   that no state could follow (PDR drift left every state further than
//!   `branch_radius_m` from the connector taken), the engine calls
//!   [`Hmm::reseed_vertical`] once: states appear at the far ends of the
//!   vertical connectors leaving the locked storey that reach the observed
//!   height, weighted by horizontal distance.
//! - **Radio** (Tier 2). A Gaussian position likelihood plus an optional
//!   wrong-floor penalty.
//!
//! After each update, states closer than `merge_m` merge (log-sum-exp),
//! the beam is cut to the `beam` best and renormalised. Everything is
//! deterministic: ties break on `(edge, t)`.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use knz_core::package::levels::GroupIdx;
use knz_core::routing::graph::{ConnectorKind, EdgeIdx, Graph, NodeIdx, ZoneIdx, UNPAID_ZONE};
use serde::{Deserialize, Serialize};

use crate::topology::{EdgeGate, Motion, Topology, STAIR_RUN_PER_RISE};

/// A ride this close (in height) to an end has arrived there.
const RIDE_END_SNAP_M: f32 = 0.6;
/// Step lengths tried per PDR step, as multiples of the reported one.
const STEP_SCALES: [f32; 3] = [0.7, 1.0, 1.3];
/// States this close to the best one form the reported cluster.
const CLUSTER_M: f32 = 4.0;
/// Stack capacity for per-storey accumulators in `summary()` (zero heap alloc).
const MAX_GROUPS: usize = 32;
/// Log-penalty for a step that walks through a fare gate other than the
/// route's expected one: gates are crossed on purpose, not by PDR noise.
const FARE_GATE_CROSS_PENALTY: f32 = 0.7;
/// Extra log-penalty for walking through a gate chute more than 45° off its
/// axis: a chute is a 0.6 m slot passed head-on, never sideways.
const FARE_GATE_CHUTE_PENALTY: f32 = 3.0;
/// States this far below the best one (log) do not source a [`Hmm::reach`] flood.
const REACH_SOURCE_LOG: f32 = 6.0;
/// Von-Mises concentration (`1 / σ²`, `σ ≈ 40°`) weighting escalator travel
/// bearing against the traveller's current heading during vertical branching.
const ESCALATOR_BEARING_KAPPA: f32 = 2.0;
/// Edge clear width (metres) above which a corridor transitions into an open plaza
/// with progressively relaxed diagonal heading discipline.
const OPEN_PLAZA_MIN_WIDTH_M: f32 = 6.0;
/// Edge clear width (metres) where open-plaza lateral relaxation reaches its plateau.
const OPEN_PLAZA_MAX_WIDTH_M: f32 = 20.0;
/// Maximum angular penalty reduction at full open-plaza width (retains `0.30`
/// directional preference so forward diagonal travel still outranks backward reversals).
const OPEN_PLAZA_ANG_RELAX: f32 = 0.70;
/// Lateral sigma cap (metres) in open plazas (`x = sigma_lat * 0.25 <= 1.0`,
/// keeping the `atan(x) ≈ x / (1 + 0.28 x²)` approximation monotonic with error < 0.005 rad).
const OPEN_PLAZA_SIGMA_CAP_M: f32 = 4.0;

/// Returns `(sigma_lat, plaza_scale)` for an edge's `width_m`.
///
/// Corridors with `width_m < 6.0` (or `None` / non-finite) preserve exact legacy
/// tight heading discipline (`sigma_lat <= 2.0`, `plaza_scale = 1.0`). Open plazas
/// (`width_m >= 6.0`) smoothly widen `sigma_lat` up to [`OPEN_PLAZA_SIGMA_CAP_M`]
/// and apply a C1 smoothstep angular relaxation down to `0.30` across `[6.0, 20.0]` m.
#[inline(always)]
fn plaza_lateral_slack(width_m: Option<f32>, floor_m: f32) -> (f32, f32) {
    match width_m.filter(|w| w.is_finite()) {
        Some(w) if w >= OPEN_PLAZA_MIN_WIDTH_M => {
            let sigma_lat = (w * 0.25).clamp(floor_m, OPEN_PLAZA_SIGMA_CAP_M);
            let t = ((w - OPEN_PLAZA_MIN_WIDTH_M) / (OPEN_PLAZA_MAX_WIDTH_M - OPEN_PLAZA_MIN_WIDTH_M)).clamp(0.0, 1.0);
            let smooth = t * t * (3.0 - 2.0 * t);
            (sigma_lat, 1.0 - OPEN_PLAZA_ANG_RELAX * smooth)
        }
        Some(w) => ((w * 0.25).clamp(floor_m, 2.0), 1.0),
        None => (floor_m, 1.0),
    }
}

fn hyp_order(a: &Hyp, b: &Hyp) -> Ordering {
    b.logw.total_cmp(&a.logw).then_with(|| a.edge.cmp(&b.edge)).then_with(|| a.t.total_cmp(&b.t)).then_with(|| a.in_cab.cmp(&b.in_cab))
}

#[inline(never)]
fn sort_hyps_by_weight(s: &mut [Hyp]) {
    knz_core::sort::shell_sort_lt(s, &mut |a, b| hyp_order(a, b) == Ordering::Less);
}

#[inline]
fn dist3(p: [f32; 3], q: [f32; 3]) -> f32 {
    ((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2) + (q[2] - p[2]).powi(2)).sqrt()
}

/// Evaluates point and segment tangent `(pos, seg_delta)` at arc-length fraction `t`
/// along a curved polyline `a -> via... -> b` without iterator monomorphization.
#[inline(never)]
fn eval_polyline(a: [f32; 3], via: &[[f32; 3]], b: [f32; 3], t: f32) -> ([f32; 3], [f32; 2]) {
    let mut total = 0.0f32;
    let mut prev = a;
    for &pt in via {
        total += dist3(prev, pt);
        prev = pt;
    }
    total += dist3(prev, b);
    if total <= 1e-6 {
        return (a, [b[0] - a[0], b[1] - a[1]]);
    }
    let target = t.clamp(0.0, 1.0) * total;
    let mut acc = 0.0f32;
    prev = a;
    let mut seg = |p: [f32; 3], q: [f32; 3]| -> Option<([f32; 3], [f32; 2])> {
        let l = dist3(p, q);
        if acc + l >= target {
            let u = if l > 1e-6 { ((target - acc) / l).clamp(0.0, 1.0) } else { 0.0 };
            let (dx, dy, dz) = (q[0] - p[0], q[1] - p[1], q[2] - p[2]);
            return Some(([p[0] + dx * u, p[1] + dy * u, p[2] + dz * u], [dx, dy]));
        }
        acc += l;
        None
    };
    for &pt in via {
        if let Some(hit) = seg(prev, pt) {
            return hit;
        }
        prev = pt;
    }
    seg(prev, b).unwrap_or((b, [b[0] - prev[0], b[1] - prev[1]]))
}

#[inline(never)]
fn project_polyline(a: [f32; 3], via: &[[f32; 3]], b: [f32; 3], xy: [f32; 2]) -> (f32, f32) {
    let curved = !via.is_empty();
    let mut total = 0.0f32;
    let mut best_d2 = f32::INFINITY;
    let mut best_s = 0.0f32;
    let mut visit = |p: [f32; 3], q: [f32; 3]| {
        let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
        let len2 = dx * dx + dy * dy;
        let u = if len2 > 1e-6 { (((xy[0] - p[0]) * dx + (xy[1] - p[1]) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
        let (px, py) = (p[0] + dx * u, p[1] + dy * u);
        let d2 = (px - xy[0]).powi(2) + (py - xy[1]).powi(2);
        let l3 = if curved { dist3(p, q) } else { 1.0 };
        if d2 < best_d2 {
            best_d2 = d2;
            best_s = total + l3 * u;
        }
        total += l3;
    };
    let mut prev = a;
    for &pt in via {
        visit(prev, pt);
        prev = pt;
    }
    visit(prev, b);
    (if total > 1e-6 { (best_s / total).clamp(0.0, 1.0) } else { 0.0 }, best_d2)
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HmmConfig {
    /// States kept after each update.
    pub beam: usize,
    /// Maximum hypotheses retained on any single edge (preserves parallel-corridor modes).
    pub max_per_edge: usize,
    /// States closer than this along one edge merge.
    pub merge_m: f32,
    /// Lateral slack per step: corridors are wider than their centre line.
    pub step_sigma_floor_m: f32,
    /// Step length 1-sigma, as a fraction of the step.
    pub step_length_sigma: f32,
    /// Junctions one step may cross.
    pub max_expand_depth: u8,
    pub max_candidates_per_state: usize,
    /// Log-penalty for "the detected step did not move me" (false steps, dead ends).
    pub stand_still_penalty: f32,
    /// Barometric mismatch beyond which a state looks for a connector.
    pub branch_gate_m: f32,
    /// Walking distance searched for a connector.
    pub branch_radius_m: f32,
    /// Walking-distance scale of the branch penalty.
    pub branch_sigma_m: f32,
    pub branch_penalty: f32,
    /// States more than this below the best (log) are dropped.
    pub prune_log: f32,
}

impl Default for HmmConfig {
    fn default() -> Self {
        Self {
            beam: 64,
            max_per_edge: 12,
            merge_m: 0.75,
            step_sigma_floor_m: 0.45,
            step_length_sigma: 0.15,
            max_expand_depth: 8,
            max_candidates_per_state: 48,
            stand_still_penalty: 6.0,
            branch_gate_m: 2.0,
            branch_radius_m: 25.0,
            branch_sigma_m: 10.0,
            branch_penalty: 2.0,
            prune_log: 30.0,
        }
    }
}

/// One weighted state (`<= 16 B`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Hyp {
    pub edge: EdgeIdx,
    pub t: f32,
    pub logw: f32,
    /// True while riding or pausing inside an elevator cab so intermediate
    /// stops stay on the elevator edge instead of ejecting onto `Motion::Flat`.
    pub in_cab: bool,
}

const _: () = assert!(std::mem::size_of::<Hyp>() <= 16);

/// Read-only view of the graph the updates run against.
#[derive(Clone, Copy)]
pub struct Ctx<'a> {
    pub graph: &'a Graph,
    pub topo: &'a Topology,
    pub gate: &'a EdgeGate,
}

impl Ctx<'_> {
    /// Horizontal progress walking `walked` metres along `edge` makes beyond
    /// what its drawn geometry shows (non-zero on compressed flights only),
    /// along the edge's horizontal direction of travel.
    #[inline]
    pub fn unseen(&self, edge: EdgeIdx, forward: bool, walked: f32) -> [f32; 2] {
        let (len, run) = (self.topo.wlen[edge as usize], self.topo.hlen[edge as usize]);
        if len <= run + 1e-3 || run <= 1e-3 {
            return [0.0; 2];
        }
        let e = self.graph.edge(edge);
        let (a, b) = (self.graph.node_xyz(e.from), self.graph.node_xyz(e.to));
        let sign = if forward { 1.0 } else { -1.0 };
        let k = sign * walked * (1.0 - run / len) / run;
        [(b[0] - a[0]) * k, (b[1] - a[1]) * k]
    }

    #[inline]
    pub fn pos(&self, edge: EdgeIdx, t: f32) -> [f32; 3] {
        let e = self.graph.edge(edge);
        let (a, b) = (self.graph.node_xyz(e.from), self.graph.node_xyz(e.to));
        let via = self.graph.edge_via_xyz(edge);
        if via.is_empty() {
            [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
        } else {
            eval_polyline(a, via, b, t).0
        }
    }

    /// Horizontal tangent bearing of `edge` (from `from` toward `to`) at `t`,
    /// in degrees clockwise from north. `None` for vertical/degenerate edges.
    #[inline(never)]
    pub fn edge_bearing_deg(&self, edge: EdgeIdx, t: f32) -> Option<f32> {
        let e = self.graph.edge(edge);
        let (a, b) = (self.graph.node_xyz(e.from), self.graph.node_xyz(e.to));
        let via = self.graph.edge_via_xyz(edge);
        let [dx, dy] = if via.is_empty() { [b[0] - a[0], b[1] - a[1]] } else { eval_polyline(a, via, b, t).1 };
        (dx.hypot(dy) > 1e-3).then(|| dx.atan2(dy).to_degrees().rem_euclid(360.0))
    }

    /// Compass travel bearing (degrees CW from north) when traversing `edge`
    /// forward (`from → to`) or reversed (`to → from`). Prefers authored
    /// `end_bearing_deg` / `start_bearing_deg` (per [`Edge::exit_bearing_deg`]),
    /// falling back to the opposite authored end flipped 180° and then the
    /// edge's horizontal tangent.
    #[inline(never)]
    pub fn travel_bearing_deg(&self, edge: EdgeIdx, forward: bool) -> Option<f32> {
        let e = self.graph.edge(edge);
        if let Some(b) = e.exit_bearing_deg(!forward) {
            return Some(b);
        }
        if let Some(b) = e.exit_bearing_deg(forward) {
            return Some((b + 180.0).rem_euclid(360.0));
        }
        let b = self.edge_bearing_deg(edge, if forward { 0.0 } else { 1.0 })?;
        Some(if forward { b } else { (b + 180.0).rem_euclid(360.0) })
    }

    /// The node at the nearer end of `edge`.
    #[inline]
    pub fn near_node(&self, edge: EdgeIdx, t: f32) -> NodeIdx {
        let e = self.graph.edge(edge);
        if t < 0.5 {
            e.from
        } else {
            e.to
        }
    }

    #[inline]
    pub fn group(&self, edge: EdgeIdx, t: f32) -> GroupIdx {
        self.topo.node_group[self.near_node(edge, t) as usize]
    }

    /// True when `(edge, t)` stands at/near an intermediate stop of an elevator
    /// shaft (i.e. another open `Elevator` edge continues from that landing).
    #[inline]
    pub fn is_intermediate_elevator_stop(&self, edge: EdgeIdx, t: f32) -> bool {
        if self.graph.edge(edge).connector != Some(ConnectorKind::Elevator) {
            return false;
        }
        let e = self.graph.edge(edge);
        let rise = (self.graph.node_xyz(e.to)[2] - self.graph.node_xyz(e.from)[2]).abs();
        if !at_end(t) && t.min(1.0 - t) * rise >= RIDE_END_SNAP_M {
            return false;
        }
        let node = self.near_node(edge, t);
        self.topo.incident(node).iter().any(|&(other, _)| {
            other != edge && self.graph.edge(other).connector == Some(ConnectorKind::Elevator) && self.gate.can_enter(self.graph, other, node)
        })
    }

    /// The storey a state is genuinely standing on; `None` while it sits
    /// part-way along a storey-changing edge (`F-1` settled-mass floor lock).
    /// A riding connector within `RIDE_END_SNAP_M` of a landing has arrived.
    #[inline]
    pub fn settled_group(&self, edge: EdgeIdx, t: f32) -> Option<GroupIdx> {
        let motion = self.topo.motion(edge);
        if !motion.vertical() || at_end(t) {
            return Some(self.group(edge, t));
        }
        if motion == Motion::Ride {
            let e = self.graph.edge(edge);
            let rise = (self.graph.node_xyz(e.to)[2] - self.graph.node_xyz(e.from)[2]).abs();
            if t.min(1.0 - t) * rise < RIDE_END_SNAP_M {
                return Some(self.group(edge, t));
            }
        }
        None
    }

    /// Settled storey for a full [`Hyp`]: an `in_cab` state paused at an
    /// intermediate elevator stop returns `None` so intermediate stops report
    /// their storey with `floor_locked = false` without prematurely committing.
    #[inline]
    pub fn settled_group_hyp(&self, h: &Hyp) -> Option<GroupIdx> {
        if h.in_cab && self.is_intermediate_elevator_stop(h.edge, h.t) {
            return None;
        }
        self.settled_group(h.edge, h.t)
    }

    /// The state "standing on `node`", in its one canonical form: on the
    /// first open walkable edge, else the first open edge, else (every edge
    /// closed) the first edge. The edge only names the node; which edges a
    /// state on a node may take is decided by the gate at each update.
    pub fn at_node(&self, node: NodeIdx) -> Option<(EdgeIdx, f32)> {
        let incident = self.topo.incident(node);
        let open = |&&(edge, _): &&(EdgeIdx, NodeIdx)| !self.gate.is_blocked(edge);
        let &(edge, _) = incident
            .iter()
            .filter(open)
            .find(|(edge, _)| self.topo.motion(*edge).walkable())
            .or_else(|| incident.iter().find(open))
            .or_else(|| incident.first())?;
        Some((edge, if self.graph.edge(edge).from == node { 0.0 } else { 1.0 }))
    }

    /// May a state at `t` on `edge` move along it toward `to` (`forward`)
    /// or `from`? A closed edge is never crossed: a state caught on one
    /// when it closed may only leave by its nearer end.
    #[inline]
    pub fn may_move(&self, edge: EdgeIdx, t: f32, forward: bool) -> bool {
        self.gate.direction_ok(edge, forward) && (!self.gate.is_blocked(edge) || forward == (t >= 0.5))
    }
}

/// One spatial mode cluster on the reported storey.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModeCluster {
    pub edge: EdgeIdx,
    pub t: f32,
    pub xyz: [f32; 3],
    /// Fraction of the storey's posterior mass belonging to this cluster.
    pub mass_frac: f32,
}

/// Where the beam is and how sure it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Summary {
    pub edge: EdgeIdx,
    pub t: f32,
    pub group: GroupIdx,
    /// Posterior mass of `group` (all hypotheses on `group`).
    pub group_mass: f32,
    /// Posterior mass of hypotheses *settled* on `group` (excluding mid-connector).
    pub settled_mass: f32,
    /// Weighted mean elevation of settled hypotheses on `group` (true storey z).
    pub settled_z: Option<f32>,
    /// Fraction of total beam mass currently mid-way on vertical edges.
    pub transit_mass: f32,
    /// Weighted mean of the states clustered around the best one.
    pub xyz: [f32; 3],
    pub spread_m: f32,
    /// Fraction of total beam mass in the primary cluster.
    pub cluster_mass: f32,
    /// Primary cluster on `group`.
    pub mode_a: ModeCluster,
    /// Optional secondary cluster on `group` (> `CLUSTER_M` away from `mode_a`).
    pub mode_b: Option<ModeCluster>,
    /// Most probable *settled* storey `(group, settled_mass_frac, settled_z)` across
    /// the entire beam (mid-connector states excluded; `F-1` settled-mass floor lock).
    pub best_settled: Option<(GroupIdx, f32, f32)>,
    /// Most probable *alternate* settled storey `(group, settled_mass_frac)` with
    /// `group != self.group` (e.g. parallel aligned stairs without a barometer).
    pub alt_settled: Option<(GroupIdx, f32)>,
    /// True when the primary mode's leading hypothesis is inside an elevator cab.
    pub in_cab: bool,
}

/// `(edge, t, hidden, gate_penalty)`: a step candidate, the horizontal
/// progress its walk made on flights beyond what their compressed geometry
/// shows, and the log-penalty of the fare gates it walked through.
type Cand = (EdgeIdx, f32, [f32; 2], f32);

#[derive(Debug, Clone, Copy, PartialEq)]
struct Frontier {
    dist: f32,
    node: NodeIdx,
}

impl Eq for Frontier {}

impl Ord for Frontier {
    fn cmp(&self, other: &Self) -> Ordering {
        other.dist.total_cmp(&self.dist).then_with(|| other.node.cmp(&self.node))
    }
}

impl PartialOrd for Frontier {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, Default)]
pub struct Hmm {
    pub config: HmmConfig,
    hyps: Vec<Hyp>,
    next: Vec<Hyp>,
    cand: Vec<Cand>,
    // Multi-source Dijkstra scratch, reused across updates.
    dist: Vec<f32>,
    source: Vec<u32>,
    stamp: Vec<u32>,
    epoch: u32,
    heap: BinaryHeap<Frontier>,
    touched: Vec<NodeIdx>,
    sources: Vec<(NodeIdx, f32, u32)>,
    /// `(sin, cos)` of the heading of the step being expanded.
    step_dir: [f32; 2],
    /// How trustworthy the heading is (0 = unknown, 1 = confident).
    step_heading_weight: f32,
    /// Latest known traveller compass heading (degrees CW from north).
    heading_deg: Option<f32>,
    /// The fare gate the active route crosses next; walking it costs nothing.
    expected_gate: Option<EdgeIdx>,
}

impl Hmm {
    pub fn new(config: HmmConfig, node_count: usize) -> Self {
        Self { config, dist: vec![0.0; node_count], source: vec![0; node_count], stamp: vec![0; node_count], ..Self::default() }
    }

    pub fn hypotheses(&self) -> &[Hyp] {
        &self.hyps
    }

    /// Names the fare-gate edge the active route crosses next (or none).
    pub fn set_expected_gate(&mut self, edge: Option<EdgeIdx>) {
        self.expected_gate = edge;
    }

    /// Sets the traveller's latest known compass heading (degrees CW from north)
    /// used to weight escalator banks during vertical branching.
    pub fn set_heading(&mut self, heading_deg: Option<f32>) {
        self.heading_deg = heading_deg.filter(|h| h.is_finite()).map(|h| h.rem_euclid(360.0));
        if self.heading_deg.is_some() && self.step_heading_weight <= 0.0 {
            self.step_heading_weight = 1.0;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.hyps.is_empty()
    }

    pub fn clear(&mut self) {
        self.hyps.clear();
        self.expected_gate = None;
        self.heading_deg = None;
        self.step_heading_weight = 0.0;
    }

    /// Replaces the beam with states on `nodes`, each `(node, log weight)`.
    pub fn reset_to(&mut self, ctx: Ctx, nodes: &[(NodeIdx, f32)]) -> bool {
        self.hyps.clear();
        self.add(ctx, nodes);
        !self.hyps.is_empty()
    }

    /// Adds states on `nodes` beside the current beam.
    pub fn add(&mut self, ctx: Ctx, nodes: &[(NodeIdx, f32)]) {
        for &(node, logw) in nodes {
            if let Some((edge, t)) = ctx.at_node(node) {
                self.hyps.push(Hyp { edge, t, logw, in_cab: false });
            }
        }
        self.normalize(ctx);
    }

    /// Replaces the beam with a fix at `node` known to `sigma_m`: the node
    /// plus states along its walkable edges, Gaussian in walking distance.
    /// When `sigma_m <= 0.0`, places a single exact point-mass hypothesis.
    pub fn reset_spread(&mut self, ctx: Ctx, node: NodeIdx, sigma_m: f32) -> bool {
        self.hyps.clear();
        let Some((edge, t)) = ctx.at_node(node) else { return false };
        self.hyps.push(Hyp { edge, t, logw: 0.0, in_cab: false });
        if sigma_m > 0.0 {
            let inv = 0.5 / (sigma_m * sigma_m).max(1e-3);
            let spacing = self.config.merge_m * 1.5;
            for &(edge, _) in ctx.topo.incident(node) {
                if ctx.topo.motion(edge) != Motion::Flat || ctx.gate.is_blocked(edge) {
                    continue;
                }
                let is_gate = ctx.graph.edge(edge).fare_gate;
                let len = ctx.topo.hlen[edge as usize];
                let forward = ctx.graph.edge(edge).from == node;
                let half_len = if is_gate { len * 0.5 } else { len };
                let mut d = spacing;
                while d < half_len && d <= 2.0 * sigma_m {
                    let f = d / len;
                    self.hyps.push(Hyp { edge, t: if forward { f } else { 1.0 - f }, logw: -d * d * inv, in_cab: false });
                    d += spacing;
                }
            }
        }
        self.normalize(ctx);
        true
    }

    /// Replaces the beam with a single exact point-mass hypothesis at `node`.
    pub fn reset_exact_at_node(&mut self, ctx: Ctx, node: NodeIdx) -> bool {
        self.reset_spread(ctx, node, 0.0)
    }

    /// Replaces the beam with a fix `t` of the way along `edge`, known to
    /// `sigma_m`: the point plus states either side of it along the edge.
    /// When `sigma_m <= 0.0`, places a single exact point-mass hypothesis.
    pub fn reset_on_edge(&mut self, ctx: Ctx, edge: EdgeIdx, t: f32, sigma_m: f32) {
        self.hyps.clear();
        self.hyps.push(Hyp { edge, t: t.clamp(0.0, 1.0), logw: 0.0, in_cab: false });
        if sigma_m > 0.0 {
            let len = ctx.topo.hlen[edge as usize].max(1e-3);
            let inv = 0.5 / (sigma_m * sigma_m).max(1e-3);
            let spacing = self.config.merge_m * 1.5;
            let mut d = spacing;
            while d <= 2.0 * sigma_m {
                for side in [t - d / len, t + d / len] {
                    if (0.0..=1.0).contains(&side) {
                        self.hyps.push(Hyp { edge, t: side, logw: -d * d * inv, in_cab: false });
                    }
                }
                d += spacing;
            }
        }
        self.normalize(ctx);
    }

    /// Replaces the beam with a single exact point-mass hypothesis at `(edge, t)`.
    pub fn reset_exact_on_edge(&mut self, ctx: Ctx, edge: EdgeIdx, t: f32) {
        self.reset_on_edge(ctx, edge, t, 0.0);
    }

    /// Adds states at the projection of `xy` onto the walkable edges around
    /// `nodes` (a fix rarely falls on a node), weighted
    /// `base - d² / 2σ²` by their distance from `xy`. `replace` drops the
    /// current beam first — but only if at least one state is projectable;
    /// otherwise the beam is left intact and `false` is returned.
    pub fn add_projected(&mut self, ctx: Ctx, nodes: &[NodeIdx], xy: [f32; 2], sigma_m: f32, base: f32, replace: bool) -> bool {
        let inv = 0.5 / (sigma_m * sigma_m);
        let mut new = Vec::new();
        for &node in nodes {
            for &(edge, _) in ctx.topo.incident(node) {
                if ctx.topo.motion(edge) != Motion::Flat || ctx.gate.is_blocked(edge) || ctx.graph.edge(edge).fare_gate {
                    continue;
                }
                let e = ctx.graph.edge(edge);
                let (t, best_d2) = project_polyline(ctx.graph.node_xyz(e.from), ctx.graph.edge_via_xyz(edge), ctx.graph.node_xyz(e.to), xy);
                new.push(Hyp { edge, t, logw: base - best_d2 * inv, in_cab: false });
            }
        }
        if new.is_empty() {
            return false;
        }
        if replace {
            self.hyps.clear();
        }
        self.hyps.extend(new);
        self.normalize(ctx);
        true
    }

    pub fn max_logw(&self) -> f32 {
        self.hyps.iter().map(|h| h.logw).fold(f32::NEG_INFINITY, f32::max)
    }

    /// PDR step: walk every state one step along the graph.
    ///
    /// Candidates land at 0.7, 1.0 and 1.3 step lengths so along-track
    /// uncertainty spreads symmetrically. The likelihood is polar (length +
    /// bearing chord) with `Edge.width_m` lateral slack (`F-4`, `F-12`), so
    /// heading bias never leaks into systematic stride inflation.
    pub fn step(&mut self, ctx: Ctx, step_length_m: f32, heading_deg: f32, heading_accuracy_deg: f32) {
        let cfg = self.config;
        let length = step_length_m.clamp(0.05, 2.5);
        let (sin_t, cos_t) = heading_deg.rem_euclid(360.0).to_radians().sin_cos();
        let acc_deg = if heading_accuracy_deg.is_finite() { heading_accuracy_deg.abs() } else { 180.0 };
        let sigma_theta = acc_deg.to_radians().min(std::f32::consts::FRAC_PI_2);
        // Smoothly fade the polar heading penalty to 0 as `heading_accuracy_deg`
        // approaches 180° ("no idea"), so unknown heading never penalizes walking.
        let heading_weight = if acc_deg >= 180.0 {
            0.0
        } else if acc_deg <= 90.0 {
            1.0
        } else {
            let u = (180.0 - acc_deg) / 90.0;
            u * u
        };
        let var_len = (length * cfg.step_length_sigma).powi(2) + 0.05 * 0.05;
        let inv_len = 0.5 / var_len;
        let heading_var = sigma_theta * sigma_theta + 0.08 * 0.08;
        self.step_dir = [sin_t, cos_t];
        self.step_heading_weight = heading_weight;
        self.heading_deg = (heading_weight > 0.0 && heading_deg.is_finite()).then(|| heading_deg.rem_euclid(360.0));

        let mut next = std::mem::take(&mut self.next);
        let mut cand = std::mem::take(&mut self.cand);
        next.clear();
        for h in &self.hyps {
            let p0 = ctx.pos(h.edge, h.t);
            cand.clear();
            for scale in STEP_SCALES {
                self.expand(ctx, *h, length * scale, &mut cand);
            }
            for &(edge, t, hidden, gate_pen) in &cand {
                let p = ctx.pos(edge, t);
                // A flight drawn shorter than it walks still advances the
                // traveller along its own direction.
                let (dx, dy) = (p[0] + hidden[0] - p0[0], p[1] + hidden[1] - p0[1]);
                let r = (dx * dx + dy * dy).sqrt();
                let e_len = r - length;
                let ang_pen = if r > 1e-4 && heading_weight > 0.0 {
                    // cos(bearing(dx, dy) - theta) = (dx * sin_t + dy * cos_t) / r.
                    let cos_dphi = ((dx * sin_t + dy * cos_t) / r).clamp(-1.0, 1.0);
                    let (sigma_lat, plaza_scale) = plaza_lateral_slack(ctx.graph.edge(edge).width_m, cfg.step_sigma_floor_m);
                    // atan(x) ≈ x / (1 + 0.28 x²) for x ∈ [0.1, 1.0] (error < 0.005 rad); avoids linking libm::atanf.
                    let x = sigma_lat * 0.25;
                    let sigma_width = x / (1.0 + 0.28 * x * x);
                    let var_phi = heading_var + sigma_width * sigma_width;
                    let w_r = (r / (0.3 * length)).min(1.0);
                    heading_weight * plaza_scale * w_r * (1.0 - cos_dphi) / var_phi
                } else {
                    0.0
                };
                next.push(Hyp { edge, t, logw: h.logw - e_len * e_len * inv_len - ang_pen - gate_pen, in_cab: false });
            }
            let still_pen = if h.in_cab {
                if at_end(h.t) || h.t <= 0.25 || h.t >= 0.75 {
                    1.5
                } else {
                    1.2
                }
            } else {
                cfg.stand_still_penalty
            };
            next.push(Hyp { logw: h.logw - still_pen, ..*h });
        }
        std::mem::swap(&mut self.hyps, &mut next);
        self.next = next;
        self.cand = cand;
        self.normalize(ctx);
    }

    fn expand(&self, ctx: Ctx, h: Hyp, length: f32, out: &mut Vec<Cand>) {
        let e = ctx.graph.edge(h.edge);
        if at_end(h.t) {
            // Standing on a node: every edge the gate lets it enter, whichever
            // one names the node.
            self.walk_from(ctx, ctx.near_node(h.edge, h.t), None, length, [0.0; 2], 0.0, 1, out);
            return;
        }
        if ctx.topo.motion(h.edge) == Motion::Ride {
            if e.connector == Some(ConnectorKind::Escalator) {
                // Walking along a running escalator (`F-8`): advance only in the
                // allowed running direction (honouring overlay flips). Belt motion
                // plus walking carries the traveller along the flight, so advance
                // by `length` along `len` and compensate compressed draw length in `hidden`.
                let (a, b) = (ctx.graph.node_xyz(e.from), ctx.graph.node_xyz(e.to));
                let rise = (b[2] - a[2]).abs();
                let run = ctx.topo.hlen[h.edge as usize];
                let len = run.max(rise * STAIR_RUN_PER_RISE);
                let (ux, uy) = if run > 1e-3 { ((b[0] - a[0]) / run, (b[1] - a[1]) / run) } else { (0.0, 0.0) };
                for forward in [true, false] {
                    if !ctx.may_move(h.edge, h.t, forward) {
                        continue;
                    }
                    let sign = if forward { 1.0 } else { -1.0 };
                    let room = if forward { (1.0 - h.t) * len } else { h.t * len };
                    if room >= length && len > 0.0 {
                        let dt = length / len;
                        let extra = length * (1.0 - run / len);
                        out.push((h.edge, if forward { h.t + dt } else { h.t - dt }, [sign * ux * extra, sign * uy * extra], 0.0));
                    } else {
                        let node = if forward { e.to } else { e.from };
                        let extra = room * (1.0 - run / len.max(1e-3));
                        self.walk_from(ctx, node, Some(h.edge), (length - room).max(0.0), [sign * ux * extra, sign * uy * extra], 0.0, 1, out);
                    }
                }
            } else if h.t <= 0.25 || h.t >= 0.75 {
                // Steps during an elevator ride mean the ride is over (the
                // barometer lags the last metre or so): leave from the nearer end.
                let node = ctx.near_node(h.edge, h.t);
                self.walk_from(ctx, node, Some(h.edge), length, [0.0; 2], 0.0, 1, out);
            }
            return;
        }
        let len = ctx.topo.wlen[h.edge as usize];
        for forward in [true, false] {
            if !ctx.may_move(h.edge, h.t, forward) {
                continue;
            }
            let room = if forward { (1.0 - h.t) * len } else { h.t * len };
            let unseen = |walked: f32| ctx.unseen(h.edge, forward, walked);
            if room >= length && len > 0.0 {
                let dt = length / len;
                out.push((h.edge, if forward { h.t + dt } else { h.t - dt }, unseen(length), 0.0));
            } else {
                let node = if forward { e.to } else { e.from };
                self.walk_from(ctx, node, Some(h.edge), length - room, unseen(room), 0.0, 1, out);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_from(&self, ctx: Ctx, node: NodeIdx, came: Option<EdgeIdx>, budget: f32, hidden: [f32; 2], pen: f32, depth: u8, out: &mut Vec<Cand>) {
        let cap = self.config.max_candidates_per_state;
        let mut moved = false;
        for &(edge, other) in ctx.topo.incident(node) {
            if out.len() >= cap {
                return;
            }
            let can_walk = ctx.topo.motion(edge).walkable() || ctx.graph.edge(edge).connector == Some(ConnectorKind::Escalator);
            if Some(edge) == came || !can_walk || !ctx.gate.can_enter(ctx.graph, edge, node) {
                continue;
            }
            moved = true;
            let forward = ctx.graph.edge(edge).from == node;
            let len = ctx.topo.wlen[edge as usize];
            let pen = pen + self.gate_penalty(ctx, edge, node, other);
            let add = |walked: f32| {
                let u = ctx.unseen(edge, forward, walked);
                [hidden[0] + u[0], hidden[1] + u[1]]
            };
            if len >= budget || depth >= self.config.max_expand_depth {
                let f = if len > 0.0 { (budget / len).min(1.0) } else { 1.0 };
                out.push((edge, if forward { f } else { 1.0 - f }, add(f * len), pen));
            } else {
                self.walk_from(ctx, other, Some(edge), budget - len, add(len), pen, depth + 1, out);
            }
        }
        if !moved {
            // Dead end: the walk stops at the node.
            if let Some((edge, t)) = came.map(|c| (c, if ctx.graph.edge(c).from == node { 0.0 } else { 1.0 })) {
                out.push((edge, t, hidden, pen));
            }
        }
    }

    /// Log-penalty for stepping onto `edge` from `node` toward `other`: zero
    /// unless it is a fare gate, nothing for the route's expected gate, and
    /// a chute penalty when the step heading is more than 45° off the chute.
    #[inline]
    fn gate_penalty(&self, ctx: Ctx, edge: EdgeIdx, node: NodeIdx, other: NodeIdx) -> f32 {
        if !ctx.graph.edge(edge).fare_gate || self.expected_gate == Some(edge) {
            return 0.0;
        }
        if self.step_heading_weight <= 0.0 {
            return FARE_GATE_CROSS_PENALTY;
        }
        let (a, b) = (ctx.graph.node_xyz(node), ctx.graph.node_xyz(other));
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let run = dx.hypot(dy);
        let cos = if run > 1e-3 { (dx * self.step_dir[0] + dy * self.step_dir[1]) / run } else { 1.0 };
        let chute = if cos < std::f32::consts::FRAC_1_SQRT_2 { self.step_heading_weight * FARE_GATE_CHUTE_PENALTY } else { 0.0 };
        FARE_GATE_CROSS_PENALTY + chute
    }

    /// Barometric height update. `branch` lets states change storey via a
    /// nearby connector; leave it off while the barometer is unsure.
    pub fn altitude(&mut self, ctx: Ctx, z_obs: f32, sigma_m: f32, branch: bool) {
        self.altitude_with_climb_budget(ctx, z_obs, sigma_m, branch, f32::INFINITY);
    }

    /// Advances only states already riding/climbing a vertical connector (plus
    /// `in_cab` shaft continuations) along the fast barometer channel `z_fast`,
    /// without branching flat states or re-weighting flat corridors.
    pub fn altitude_fast_on_connectors(&mut self, ctx: Ctx, z_fast: f32, climb_budget_m: f32) {
        self.advance_connectors(ctx, z_fast, climb_budget_m);
        self.normalize(ctx);
    }

    #[inline(never)]
    fn advance_connectors(&mut self, ctx: Ctx, z_obs: f32, climb_budget_m: f32) {
        let mut cont = std::mem::take(&mut self.next);
        cont.clear();
        for h in &mut self.hyps {
            if h.in_cab && at_end(h.t) {
                // Continuing in the same elevator cab past an intermediate stop:
                // slide onto the next shaft segment with zero branch penalty.
                let node = ctx.near_node(h.edge, h.t);
                let zn = ctx.graph.node_xyz(node)[2];
                let want = z_obs - zn;
                if want.abs() > RIDE_END_SNAP_M {
                    for &(edge, other) in ctx.topo.incident(node) {
                        if ctx.graph.edge(edge).connector != Some(ConnectorKind::Elevator) || !ctx.gate.can_enter(ctx.graph, edge, node) {
                            continue;
                        }
                        let zo = ctx.graph.node_xyz(other)[2];
                        let dz = zo - zn;
                        if dz * want <= 0.0 {
                            continue;
                        }
                        let rise = dz.abs();
                        let mut frac = (want / dz).clamp(0.0, 1.0);
                        if (1.0 - frac) * rise < RIDE_END_SNAP_M {
                            frac = 1.0;
                        }
                        let forward = ctx.graph.edge(edge).from == node;
                        cont.push(Hyp { edge, t: if forward { frac } else { 1.0 - frac }, logw: h.logw, in_cab: true });
                        if frac >= 1.0 {
                            chain(ctx, other, Some(edge), z_obs, h.logw - 0.5, self.config.branch_gate_m, false, None, 1, &mut cont);
                        }
                    }
                }
                continue;
            }
            let motion = ctx.topo.motion(h.edge);
            if motion == Motion::Flat || at_end(h.t) {
                continue;
            }
            let e = ctx.graph.edge(h.edge);
            let (za, zb) = (ctx.graph.node_xyz(e.from)[2], ctx.graph.node_xyz(e.to)[2]);
            let rise = (zb - za).abs();
            if rise < 0.1 {
                continue;
            }
            // Shallow wheelchair ramp steepness guard: barometer noise (±1 m)
            // must not jump `t` by ±8 m along a gentle ramp.
            let hlen = ctx.topo.hlen[h.edge as usize];
            if motion == Motion::Climb && hlen > 0.0 && rise / hlen < 0.25 {
                continue;
            }
            if motion == Motion::Climb && climb_budget_m <= 0.0 {
                continue;
            }
            let mut target = ((z_obs - za) / (zb - za)).clamp(0.0, 1.0);
            // Within the barometer's lag of an end, the ride is over.
            if (1.0 - target) * rise < RIDE_END_SNAP_M {
                target = 1.0;
            } else if target * rise < RIDE_END_SNAP_M {
                target = 0.0;
            }
            if motion == Motion::Climb && climb_budget_m.is_finite() {
                let wlen = ctx.topo.wlen[h.edge as usize].max(1e-3);
                let max_dt = climb_budget_m / wlen;
                target = target.clamp((h.t - max_dt).max(0.0), (h.t + max_dt).min(1.0));
            }
            if (target > h.t && ctx.may_move(h.edge, h.t, true)) || (target < h.t && ctx.may_move(h.edge, h.t, false)) {
                h.t = target;
            }
        }
        self.hyps.append(&mut cont);
        self.next = cont;
    }

    /// Barometric height update with a `climb_budget_m` cap on `Motion::Climb`
    /// edges (`F-1`, `F-9`): a standing traveller (`climb_budget_m == 0`) cannot
    /// advance or branch onto stairs from barometer offsets alone, and shallow
    /// wheelchair ramps (`rise / hlen < 0.25`) ignore barometer `t`-snapping.
    pub fn altitude_with_climb_budget(&mut self, ctx: Ctx, z_obs: f32, sigma_m: f32, branch: bool, climb_budget_m: f32) {
        self.advance_connectors(ctx, z_obs, climb_budget_m);

        if branch {
            self.branch(ctx, z_obs, climb_budget_m > 0.0);
        }
        let inv = 0.5 / (sigma_m * sigma_m);
        for h in &mut self.hyps {
            let dz = z_obs - ctx.pos(h.edge, h.t)[2];
            h.logw -= dz * dz * inv;
        }
        self.normalize(ctx);
    }

    fn branch(&mut self, ctx: Ctx, z_obs: f32, allow_climb: bool) {
        let cfg = self.config;

        // Sources: where every state a storey away from the barometer can
        // stand without crossing a closed or wrong-way edge.
        self.flood(ctx, cfg.branch_radius_m, |h| (z_obs - ctx.pos(h.edge, h.t)[2]).abs() > cfg.branch_gate_m);

        let inv = 0.5 / (cfg.branch_sigma_m * cfg.branch_sigma_m);
        let heading = self.heading_deg.filter(|_| self.step_heading_weight > 0.0).map(|h| (h, self.step_heading_weight));
        let mut born = std::mem::take(&mut self.next);
        born.clear();
        for &node in &self.touched {
            let (d, source) = (self.dist[node as usize], self.source[node as usize]);
            let base = self.hyps[source as usize].logw - d * d * inv - cfg.branch_penalty;
            chain(ctx, node, None, z_obs, base, cfg.branch_gate_m, allow_climb, heading, 0, &mut born);
        }
        self.hyps.append(&mut born);
        self.next = born;
    }

    /// Divergence recovery: adds states on the far ends of the vertical
    /// connectors that start on storey `from` and climb or descend to
    /// `z_obs` (within `branch_gate_m`), each weighted
    /// `max - d² / 2σ² - penalty` by its foot's horizontal distance `d`
    /// from `xy`. Only the `max_connectors` nearest feet that reach `z_obs`
    /// seed: on a storey of look-alike corridors, far seeds that survive
    /// the reseed later win on PDR alone. Shafts are followed through
    /// intermediate stops, and entry honours outages and escalator
    /// direction like any branch.
    ///
    /// The new states are not normalised: follow with
    /// [`altitude`](Self::altitude), whose height likelihood is what lets
    /// them outweigh the stranded beam. Returns how many states were added.
    #[allow(clippy::too_many_arguments)]
    pub fn reseed_vertical(&mut self, ctx: Ctx, from: GroupIdx, xy: [f32; 2], z_obs: f32, sigma_m: f32, penalty: f32, max_connectors: usize) -> usize {
        self.reseed_vertical_filtered(ctx, from, xy, z_obs, sigma_m, penalty, max_connectors, true, self.config.branch_gate_m)
    }

    /// Filtered divergence reseed: optionally excludes `Motion::Climb` edges
    /// when the traveller has taken zero recent steps (`F-1` climb-needs-steps)
    /// and enforces `landing_gate_m` on `|far_z - z_obs|`.
    #[allow(clippy::too_many_arguments)]
    pub fn reseed_vertical_filtered(
        &mut self,
        ctx: Ctx,
        from: GroupIdx,
        xy: [f32; 2],
        z_obs: f32,
        sigma_m: f32,
        penalty: f32,
        max_connectors: usize,
        allow_climb: bool,
        landing_gate_m: f32,
    ) -> usize {
        let gate_m = self.config.branch_gate_m;
        let top = if self.hyps.is_empty() { 0.0 } else { self.max_logw() };
        let inv = 0.5 / (sigma_m * sigma_m).max(1e-3);
        let mut born = std::mem::take(&mut self.next);
        born.clear();
        // Connector feet on the locked storey, nearest first.
        let mut feet: Vec<(f32, NodeIdx)> = (0..ctx.graph.node_count() as NodeIdx)
            .filter(|&node| {
                ctx.topo.node_group[node as usize] == from
                    && ctx.topo.incident(node).iter().any(|&(edge, _)| {
                        let m = ctx.topo.motion(edge);
                        m.vertical() && (allow_climb || m != Motion::Climb)
                    })
            })
            .map(|node| {
                let p = ctx.graph.node_xyz(node);
                ((p[0] - xy[0]).powi(2) + (p[1] - xy[1]).powi(2), node)
            })
            .collect();
        let heading = self.heading_deg.filter(|_| self.step_heading_weight > 0.0).map(|h| (h, self.step_heading_weight));
        let mut used = 0usize;
        // Nearest first. Selection, not a sort: few feet are ever taken.
        while used < max_connectors {
            let Some(i) = (0..feet.len()).min_by(|&a, &b| feet[a].0.total_cmp(&feet[b].0).then_with(|| feet[a].1.cmp(&feet[b].1))) else { break };
            let (d2, node) = feet.swap_remove(i);
            let start = born.len();
            chain(ctx, node, None, z_obs, top - d2 * inv - penalty, gate_m, allow_climb, heading, 0, &mut born);
            // Only connectors whose far end is at the observed height: not a
            // shaft's intermediate stops, not the middle of a longer flight.
            // The state stands on that far end, the landing: a barometer
            // lagging the car must not leave a rider mid-shaft, where no
            // step could carry them off onto the arrival floor.
            let up = z_obs > ctx.graph.node_xyz(node)[2];
            let mut keep = start;
            for i in start..born.len() {
                let e = ctx.graph.edge(born[i].edge);
                let (z_from, z_to) = (ctx.graph.node_xyz(e.from)[2], ctx.graph.node_xyz(e.to)[2]);
                let forward = if up { z_to > z_from } else { z_to < z_from };
                let far_z = if forward { z_to } else { z_from };
                if (far_z - z_obs).abs() <= landing_gate_m {
                    let t_end = if forward { 1.0 } else { 0.0 };
                    let in_cab = ctx.is_intermediate_elevator_stop(born[i].edge, t_end);
                    born[keep] = Hyp { t: t_end, in_cab, ..born[i] };
                    keep += 1;
                }
            }
            born.truncate(keep);
            used += usize::from(keep > start);
        }
        let added = born.len();
        self.hyps.append(&mut born);
        self.next = born;
        added
    }

    /// Multi-source Dijkstra over flat, open edges from every state `use_state`
    /// accepts, out to `radius_m` of walking. Fare gates are never crossed:
    /// a gate line is a wall to anything but a step. Leaves `dist`, `source`
    /// and `touched` valid for the current epoch. Zero allocations.
    fn flood(&mut self, ctx: Ctx, radius_m: f32, use_state: impl Fn(&Hyp) -> bool) {
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.stamp.iter_mut().for_each(|s| *s = 0);
            self.epoch = 1;
        }
        self.heap.clear();
        self.touched.clear();
        let epoch = self.epoch;
        let mut sources = std::mem::take(&mut self.sources);
        sources.clear();
        for (i, h) in self.hyps.iter().enumerate() {
            if !use_state(h) {
                continue;
            }
            if at_end(h.t) {
                sources.push((ctx.near_node(h.edge, h.t), 0.0, i as u32));
                continue;
            }
            // A car or escalator only lets out at an end.
            if ctx.topo.motion(h.edge) == Motion::Ride {
                continue;
            }
            let e = ctx.graph.edge(h.edge);
            let len = ctx.topo.hlen[h.edge as usize];
            let gate_half = e.fare_gate;
            if ctx.may_move(h.edge, h.t, false) && !(gate_half && h.t >= 0.5) {
                sources.push((e.from, h.t * len, i as u32));
            }
            if ctx.may_move(h.edge, h.t, true) && !(gate_half && h.t < 0.5) {
                sources.push((e.to, (1.0 - h.t) * len, i as u32));
            }
        }
        for &(node, d, source) in &sources {
            self.relax(node, d, source, epoch);
        }
        self.sources = sources;
        while let Some(Frontier { dist, node }) = self.heap.pop() {
            if dist > self.dist[node as usize] {
                continue;
            }
            for &(edge, other) in ctx.topo.incident(node) {
                if ctx.topo.motion(edge) != Motion::Flat || ctx.graph.edge(edge).fare_gate || !ctx.gate.can_enter(ctx.graph, edge, node) {
                    continue;
                }
                let d = dist + ctx.topo.hlen[edge as usize];
                if d <= radius_m {
                    let source = self.source[node as usize];
                    self.relax(other, d, source, epoch);
                }
            }
        }
    }

    /// Floods walking distance from the beam's credible states (within
    /// `REACH_SOURCE_LOG` of the best) out to `radius_m`, never through a
    /// fare gate; read the result with [`reach_dist`](Self::reach_dist).
    pub fn reach(&mut self, ctx: Ctx, radius_m: f32) {
        self.flood(ctx, radius_m, |h| h.logw >= -REACH_SOURCE_LOG);
    }

    /// Walking distance from the beam to `node` found by the last [`reach`](Self::reach).
    pub fn reach_dist(&self, node: NodeIdx) -> Option<f32> {
        let n = node as usize;
        (self.stamp.get(n) == Some(&self.epoch) && self.dist[n].is_finite()).then(|| self.dist[n])
    }

    /// Posterior share of the beam inside the paid fare area (any non-unpaid zone).
    pub fn paid_mass(&self, ctx: Ctx) -> f32 {
        let (mut paid, mut total) = (0.0f32, 0.0f32);
        for h in &self.hyps {
            let w = h.logw.exp();
            total += w;
            if hyp_zone(ctx, h) != UNPAID_ZONE {
                paid += w;
            }
        }
        if total > 0.0 {
            paid / total
        } else {
            0.0
        }
    }

    fn relax(&mut self, node: NodeIdx, d: f32, source: u32, epoch: u32) {
        let n = node as usize;
        if self.stamp[n] != epoch {
            self.stamp[n] = epoch;
            self.dist[n] = f32::INFINITY;
            self.touched.push(node);
        }
        if d < self.dist[n] {
            self.dist[n] = d;
            self.source[n] = source;
            self.heap.push(Frontier { dist: d, node });
        }
    }

    /// Radio fix: Gaussian in the plane, plus `ln p(wrong floor)` for states
    /// off the observed storey. Returns the renormalisation shift.
    pub fn radio(&mut self, ctx: Ctx, xy: [f32; 2], sigma_m: f32, floor: Option<(GroupIdx, f32)>) -> f32 {
        let inv = 0.5 / (sigma_m * sigma_m);
        for h in &mut self.hyps {
            let p = ctx.pos(h.edge, h.t);
            let (dx, dy) = (p[0] - xy[0], p[1] - xy[1]);
            h.logw -= (dx * dx + dy * dy) * inv;
            if let Some((group, ln_wrong)) = floor {
                if ctx.group(h.edge, h.t) != group {
                    h.logw += ln_wrong;
                }
            }
        }
        self.normalize(ctx)
    }

    /// Releases `in_cab` hypotheses paused at an intermediate elevator landing
    /// onto the landing's flat edge (used when a zero-step / wheelchair rider
    /// stays plateaued longer than any door dwell).
    #[inline(never)]
    pub fn release_cab_at_intermediate(&mut self, ctx: Ctx) -> bool {
        let mut released = false;
        for h in &mut self.hyps {
            if h.in_cab && ctx.is_intermediate_elevator_stop(h.edge, h.t) {
                h.t = if h.t < 0.5 { 0.0 } else { 1.0 };
                h.in_cab = false;
                released = true;
            }
        }
        if released {
            self.normalize(ctx);
        }
        released
    }

    /// Applies `-penalty` to every hypothesis whose fare zone fails to match
    /// `(paid, exact_zone)`, normalises when any state survives in the confirmed
    /// zone, and returns how many states matched (leaving the beam untouched if 0).
    #[inline(never)]
    pub fn penalize_zone(&mut self, ctx: Ctx, paid: bool, exact_zone: Option<ZoneIdx>, penalty: f32) -> usize {
        let matches = |h: &Hyp| {
            let z = hyp_zone(ctx, h);
            match exact_zone {
                Some(target) => z == target,
                None if paid => z != UNPAID_ZONE,
                None => z == UNPAID_ZONE,
            }
        };
        let kept = self.hyps.iter().filter(|h| matches(h)).count();
        if kept == 0 {
            return 0;
        }
        let best_matching_logw = self.hyps.iter().filter(|h| matches(h)).map(|h| h.logw).fold(f32::NEG_INFINITY, f32::max);
        let ceiling = best_matching_logw - penalty;
        for h in &mut self.hyps {
            if !matches(h) {
                h.logw = h.logw.min(ceiling);
            }
        }
        self.normalize(ctx);
        kept
    }

    /// Merges coincident states, prunes, keeps the best `beam`, renormalises.
    /// Returns the log weight subtracted to bring the best state to 0.
    pub fn normalize(&mut self, ctx: Ctx) -> f32 {
        if self.hyps.is_empty() {
            return 0.0;
        }
        let cfg = self.config;
        for h in &mut self.hyps {
            h.t = h.t.clamp(0.0, 1.0);
            if at_end(h.t) {
                if h.in_cab && ctx.graph.edge(h.edge).connector == Some(ConnectorKind::Elevator) {
                    // Stay inside the elevator cab at the stop landing rather
                    // than ejecting onto `Motion::Flat` (`F-07a`).
                    h.t = if h.t < 0.5 { 0.0 } else { 1.0 };
                } else if let Some((edge, t)) = ctx.at_node(ctx.near_node(h.edge, h.t)) {
                    h.edge = edge;
                    h.t = t;
                    h.in_cab = false;
                }
            }
        }
        let bucket = |h: &Hyp| {
            let e = ctx.graph.edge(h.edge);
            let dz = (ctx.graph.node_xyz(e.to)[2] - ctx.graph.node_xyz(e.from)[2]).abs();
            let len = ctx.topo.hlen[h.edge as usize].max(dz);
            (h.t * len / cfg.merge_m).round() as i32
        };
        knz_core::sort::shell_sort_lt(&mut self.hyps, &mut |a, b| {
            a.edge
                .cmp(&b.edge)
                .then_with(|| bucket(a).cmp(&bucket(b)))
                .then_with(|| a.in_cab.cmp(&b.in_cab))
                .then_with(|| b.logw.total_cmp(&a.logw))
                .then_with(|| a.t.total_cmp(&b.t))
                == Ordering::Less
        });
        let mut merged: Vec<Hyp> = std::mem::take(&mut self.next);
        merged.clear();
        let mut key = None;
        for h in &self.hyps {
            let k = (h.edge, bucket(h), h.in_cab);
            match merged.last_mut() {
                Some(last) if key == Some(k) => last.logw = log_add(last.logw, h.logw),
                _ => {
                    merged.push(*h);
                    key = Some(k);
                }
            }
        }
        std::mem::swap(&mut self.hyps, &mut merged);
        self.next = merged;

        let max = self.max_logw();
        if !max.is_finite() {
            self.hyps.clear();
            return 0.0;
        }
        self.hyps.retain(|h| h.logw >= max - cfg.prune_log);
        // Enforce `max_per_edge` quota while `self.hyps` is still grouped by `edge`
        // (zero allocations, reusing `self.next`), preserving parallel-corridor modes.
        let quota = cfg.max_per_edge;
        if quota > 0 && self.hyps.len() > quota {
            let mut capped = std::mem::take(&mut self.next);
            capped.clear();
            let mut i = 0;
            while i < self.hyps.len() {
                let edge = self.hyps[i].edge;
                let mut j = i + 1;
                while j < self.hyps.len() && self.hyps[j].edge == edge {
                    j += 1;
                }
                let slice = &mut self.hyps[i..j];
                if slice.len() > quota {
                    sort_hyps_by_weight(slice);
                    capped.extend_from_slice(&slice[..quota]);
                } else {
                    capped.extend_from_slice(slice);
                }
                i = j;
            }
            std::mem::swap(&mut self.hyps, &mut capped);
            self.next = capped;
        }
        sort_hyps_by_weight(&mut self.hyps);
        self.hyps.truncate(cfg.beam);
        for h in &mut self.hyps {
            h.logw -= max;
        }
        max
    }

    /// Posterior per storey and the estimate on `prefer` (when any state is
    /// on it) or on the most probable storey. Zero heap allocations.
    #[inline(never)]
    pub fn summary(&self, ctx: Ctx, prefer: Option<GroupIdx>) -> Option<Summary> {
        let mut raw_masses = [(0u16, 0.0f32, 0.0f32); MAX_GROUPS];
        let mut n_raw = 0usize;
        let mut settled_masses = [(0u16, 0.0f32, 0.0f32); MAX_GROUPS];
        let mut n_settled = 0usize;
        let mut total = 0.0f32;
        let mut transit_w = 0.0f32;
        for h in &self.hyps {
            let w = h.logw.exp();
            total += w;
            add_slot3(&mut raw_masses, &mut n_raw, ctx.group(h.edge, h.t), w, 0.0);
            if let Some(sg) = ctx.settled_group_hyp(h) {
                let z = ctx.graph.node_xyz(ctx.near_node(h.edge, h.t))[2];
                add_slot3(&mut settled_masses, &mut n_settled, sg, w, w * z);
            } else {
                transit_w += w;
            }
        }
        if total <= 0.0 || n_raw == 0 {
            return None;
        }
        let mut best = (raw_masses[0].0, raw_masses[0].1);
        let mut pref = None;
        for &(g, w, _) in &raw_masses[..n_raw] {
            if w > best.1 || (w == best.1 && g < best.0) {
                best = (g, w);
            }
            if prefer == Some(g) {
                pref = Some((g, w));
            }
        }
        let (group, mass) = pref.unwrap_or(best);
        let mut settled_w = 0.0f32;
        let mut settled_z = None;
        let mut best_settled_slot: Option<(GroupIdx, f32, f32)> = None;
        let mut alt_settled_slot: Option<(GroupIdx, f32)> = None;
        for &(g, w, wz) in &settled_masses[..n_settled] {
            if g == group && w > 0.0 {
                settled_w = w;
                settled_z = Some(wz / w);
            } else if g != group && w > 0.0 && alt_settled_slot.is_none_or(|b| w > b.1 || (w == b.1 && g < b.0)) {
                alt_settled_slot = Some((g, w));
            }
            if best_settled_slot.is_none_or(|b| w > b.1 || (w == b.1 && g < b.0)) {
                best_settled_slot = Some((g, w, wz));
            }
        }
        let best_settled = best_settled_slot.filter(|b| b.1 > 0.0).map(|(g, w, wz)| (g, w / total, wz / w));
        let alt_settled = alt_settled_slot.map(|(g, w)| (g, w / total));
        // `hyps` is sorted best first.
        let mut top_a = None;
        let mut anchor_a = [0.0f32; 3];
        let mut top_b = None;
        let mut anchor_b = [0.0f32; 3];
        for h in &self.hyps {
            if ctx.group(h.edge, h.t) != group {
                continue;
            }
            let p = ctx.pos(h.edge, h.t);
            if top_a.is_none() {
                top_a = Some(*h);
                anchor_a = p;
            } else if top_b.is_none() && (p[0] - anchor_a[0]).hypot(p[1] - anchor_a[1]) > CLUSTER_M {
                top_b = Some(*h);
                anchor_b = p;
                break;
            }
        }
        let top_a = top_a?;
        let (mut sw_a, mut sum_a) = (0.0f32, [0.0f32; 3]);
        let (mut sw_b, mut sum_b) = (0.0f32, [0.0f32; 3]);
        for h in &self.hyps {
            if ctx.group(h.edge, h.t) != group {
                continue;
            }
            let p = ctx.pos(h.edge, h.t);
            let w = h.logw.exp();
            if (p[0] - anchor_a[0]).hypot(p[1] - anchor_a[1]) <= CLUSTER_M {
                sw_a += w;
                sum_a[0] += w * p[0];
                sum_a[1] += w * p[1];
                sum_a[2] += w * p[2];
            } else if top_b.is_some() && (p[0] - anchor_b[0]).hypot(p[1] - anchor_b[1]) <= CLUSTER_M {
                sw_b += w;
                sum_b[0] += w * p[0];
                sum_b[1] += w * p[1];
                sum_b[2] += w * p[2];
            }
        }
        let inv_a = 1.0 / sw_a.max(1e-12);
        let mean_a = [sum_a[0] * inv_a, sum_a[1] * inv_a, sum_a[2] * inv_a];
        let mut sq = 0.0f32;
        for h in &self.hyps {
            if ctx.group(h.edge, h.t) != group {
                continue;
            }
            let p = ctx.pos(h.edge, h.t);
            sq += h.logw.exp() * ((p[0] - mean_a[0]).powi(2) + (p[1] - mean_a[1]).powi(2));
        }
        let mass_denom = mass.max(1e-12);
        let mode_a = ModeCluster { edge: top_a.edge, t: top_a.t, xyz: mean_a, mass_frac: sw_a / mass_denom };
        let mode_b = top_b.filter(|_| sw_b / mass_denom >= 0.05).and_then(|tb| {
            let mean_b = [sum_b[0] / sw_b, sum_b[1] / sw_b, sum_b[2] / sw_b];
            ((mean_b[0] - mean_a[0]).hypot(mean_b[1] - mean_a[1]) >= 4.5).then_some(ModeCluster {
                edge: tb.edge,
                t: tb.t,
                xyz: mean_b,
                mass_frac: sw_b / mass_denom,
            })
        });
        Some(Summary {
            edge: top_a.edge,
            t: top_a.t,
            group,
            group_mass: mass / total,
            settled_mass: settled_w / total,
            settled_z,
            transit_mass: transit_w / total,
            xyz: mean_a,
            spread_m: (sq / mass_denom).sqrt(),
            cluster_mass: sw_a / total,
            mode_a,
            mode_b,
            best_settled,
            alt_settled,
            in_cab: top_a.in_cab,
        })
    }
}

fn add_slot3(table: &mut [(GroupIdx, f32, f32); MAX_GROUPS], len: &mut usize, g: GroupIdx, w: f32, wz: f32) {
    for slot in &mut table[..*len] {
        if slot.0 == g {
            slot.1 += w;
            slot.2 += wz;
            return;
        }
    }
    if *len < MAX_GROUPS {
        table[*len] = (g, w, wz);
        *len += 1;
    } else {
        debug_assert!(false, "storey group count exceeded MAX_GROUPS ({MAX_GROUPS})");
    }
}

/// States entering vertical connectors at `node` toward `z_obs`, following
/// a shaft or flight onward while the barometer is still further away.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn chain(
    ctx: Ctx,
    node: NodeIdx,
    came: Option<EdgeIdx>,
    z_obs: f32,
    logw: f32,
    gate_m: f32,
    allow_climb: bool,
    heading: Option<(f32, f32)>,
    depth: u8,
    out: &mut Vec<Hyp>,
) {
    let zn = ctx.graph.node_xyz(node)[2];
    let want = z_obs - zn;
    if want.abs() <= gate_m || depth > 3 {
        return;
    }
    let esc_pen_raw = |edge: EdgeIdx, forward: bool| -> Option<f32> {
        let (h_deg, w) = heading?;
        let b = ctx.travel_bearing_deg(edge, forward)?;
        Some(w * ESCALATOR_BEARING_KAPPA * (1.0 - (h_deg - b).to_radians().cos()))
    };
    // Make escalator heading penalties relative to the best-aligned passable
    // escalator departing `node` so heading strictly separates competing
    // escalator banks without penalizing escalators against stairs/elevators.
    let mut min_esc_pen = f32::INFINITY;
    if heading.is_some() {
        for &(edge, other) in ctx.topo.incident(node) {
            let e = ctx.graph.edge(edge);
            if Some(edge) == came
                || !ctx.topo.motion(edge).vertical()
                || e.connector != Some(ConnectorKind::Escalator)
                || !ctx.gate.can_enter(ctx.graph, edge, node)
            {
                continue;
            }
            if (ctx.graph.node_xyz(other)[2] - zn) * want <= 0.0 {
                continue;
            }
            if let Some(p) = esc_pen_raw(edge, e.from == node) {
                min_esc_pen = min_esc_pen.min(p);
            }
        }
    }
    for &(edge, other) in ctx.topo.incident(node) {
        let motion = ctx.topo.motion(edge);
        if Some(edge) == came || !motion.vertical() || (!allow_climb && motion == Motion::Climb) || !ctx.gate.can_enter(ctx.graph, edge, node) {
            continue;
        }
        let zo = ctx.graph.node_xyz(other)[2];
        if (zo - zn) * want <= 0.0 {
            continue;
        }
        let frac = (want / (zo - zn)).clamp(0.0, 1.0);
        let e = ctx.graph.edge(edge);
        let forward = e.from == node;
        let in_cab = e.connector == Some(ConnectorKind::Elevator);
        let esc_pen = if e.connector == Some(ConnectorKind::Escalator) && min_esc_pen.is_finite() {
            esc_pen_raw(edge, forward).map_or(0.0, |p| (p - min_esc_pen).max(0.0))
        } else {
            0.0
        };
        let hyp_logw = logw - esc_pen;
        out.push(Hyp { edge, t: if forward { frac } else { 1.0 - frac }, logw: hyp_logw, in_cab });
        if frac >= 1.0 {
            // Apply heading disambiguation only on the first flight so
            // switchback multi-flight escalators are never penalized on flight 2+.
            chain(ctx, other, Some(edge), z_obs, hyp_logw - 0.5, gate_m, allow_climb, None, depth + 1, out);
        }
    }
}

/// The fare zone a state stands in; on a gate edge, the zone of its nearer end.
#[inline]
fn hyp_zone(ctx: Ctx, h: &Hyp) -> ZoneIdx {
    let e = ctx.graph.edge(h.edge);
    if e.fare_gate {
        ctx.graph.node_zone(ctx.near_node(h.edge, h.t))
    } else {
        e.zone
    }
}

/// A state this close to an end of its edge stands on that end's node.
#[inline]
fn at_end(t: f32) -> bool {
    t <= 1e-4 || t >= 1.0 - 1e-4
}

fn log_add(a: f32, b: f32) -> f32 {
    let (hi, lo) = if a >= b { (a, b) } else { (b, a) };
    hi + (lo - hi).exp().ln_1p()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim;
    use crate::topology::{EdgeGate, Topology};
    use knz_core::routing::overlay::GraphOverlayMask;

    #[test]
    fn gate_penalty_perpendicular_and_reverse_apply_full_chute() {
        let pkg = sim::load(&sim::synthetic_gate_zone());
        let graph = pkg.graph();
        let topo = Topology::build(graph, pkg.levels());
        let mask = GraphOverlayMask::new(graph);
        let mut gate = EdgeGate::default();
        gate.sync(graph, &mask);
        let ctx = Ctx { graph, topo: &topo, gate: &gate };

        let fare_gate_edge = (0..graph.edge_count() as EdgeIdx).find(|&e| graph.edge(e).fare_gate).expect("fixture must contain a fare gate");
        let e = graph.edge(fare_gate_edge);

        let mut hmm = Hmm::new(HmmConfig::default(), graph.node_count());
        hmm.step_heading_weight = 1.0;

        // 90° (perpendicular): cos == 0.0 → full chute
        let (a, b) = (graph.node_xyz(e.from), graph.node_xyz(e.to));
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let perp = (-dy).atan2(dx);
        hmm.step_dir = [perp.sin(), perp.cos()];
        let penalty_90 = hmm.gate_penalty(ctx, fare_gate_edge, e.from, e.to);
        assert!(penalty_90 >= FARE_GATE_CROSS_PENALTY + FARE_GATE_CHUTE_PENALTY * 0.99, "90° (cos≈0) must apply full chute: got {penalty_90}");

        // 180° (reverse): cos == -1.0 → full chute
        hmm.step_dir = [-dx / dx.hypot(dy), -dy / dx.hypot(dy)];
        let penalty_180 = hmm.gate_penalty(ctx, fare_gate_edge, e.from, e.to);
        assert!(penalty_180 >= FARE_GATE_CROSS_PENALTY + FARE_GATE_CHUTE_PENALTY * 0.99, "180° (cos≈-1) must apply full chute: got {penalty_180}");

        // 0° (aligned): cos == 1.0 → no chute
        hmm.step_dir = [dx / dx.hypot(dy), dy / dx.hypot(dy)];
        let penalty_0 = hmm.gate_penalty(ctx, fare_gate_edge, e.from, e.to);
        assert!((penalty_0 - FARE_GATE_CROSS_PENALTY).abs() < 0.01, "0° (cos≈1) must have no chute: got {penalty_0}");
    }

    #[test]
    fn escalator_branch_disambiguates_banks_using_authored_bearings() {
        use knz_core::testkit::{fake_glb, rfc3339, Fixture, GraphAuthor, ANCHOR, LEVEL_1F, LEVEL_2F, NOW_MS};
        use serde_json::json;

        let mut g = GraphAuthor::new();
        // Shared concourse hub on 1F branching to three co-located up-escalators
        // whose authored travel bearings point East (90°), North (0°), and West (270°).
        g.node(1, 0.0, 0.0, LEVEL_1F, "landing");
        g.node(2, 10.0, 0.0, LEVEL_1F, "walk");
        g.node(10, 0.0, 0.0, LEVEL_2F, "landing");
        g.node(11, 0.0, 0.0, LEVEL_2F, "landing");
        g.node(12, 0.0, 0.0, LEVEL_2F, "landing");
        g.edge(1, 2, json!({ "width_m": 4.0 }));
        g.edge(1, 10, json!({ "connector": "escalator", "step_free": false, "one_way": true, "reversible": true, "asset_id": "esc-e", "start_bearing_deg": 270.0, "end_bearing_deg": 90.0 }));
        g.edge(1, 11, json!({ "connector": "escalator", "step_free": false, "one_way": true, "reversible": true, "asset_id": "esc-n", "start_bearing_deg": 180.0, "end_bearing_deg": 0.0 }));
        g.edge(1, 12, json!({ "connector": "escalator", "step_free": false, "one_way": true, "reversible": true, "asset_id": "esc-w", "start_bearing_deg": 90.0, "end_bearing_deg": 270.0 }));

        let fixture = Fixture {
            manifest: json!({
                "schema_version": "1.1",
                "station_id": "sim-esc-bearings",
                "name": { "ja": "模擬エスカレータ方位", "en": "Simulated Escalator Bearings" },
                "generated_at": rfc3339(NOW_MS),
                "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
                "frame": "station-local-tp",
                "floors": [
                    { "level_id": LEVEL_1F.0, "ordinal": 0, "short_name": "1F", "name": { "ja": "1F", "en": "1F" }, "z_m": LEVEL_1F.1, "glb_path": "3d/0.glb" },
                    { "level_id": LEVEL_2F.0, "ordinal": 1, "short_name": "2F", "name": { "ja": "2F", "en": "2F" }, "z_m": LEVEL_2F.1, "glb_path": "3d/1.glb" }
                ],
                "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
                "credits": ["Synthetic escalator bearing fixture"],
            }),
            graph: g.graph("1.1"),
            pois: json!({ "schema_version": "1.1", "pois": [] }),
            blobs: vec![("3d/0.glb".into(), fake_glb(64, 0)), ("3d/1.glb".into(), fake_glb(64, 1))],
            texts: Vec::new(),
            align_store: true,
            write_checksums: true,
            write_content_hash: true,
        };
        let pkg = sim::load(&fixture);
        let graph = pkg.graph();
        let topo = Topology::build(graph, pkg.levels());
        let mask = GraphOverlayMask::new(graph);
        let mut gate = EdgeGate::default();
        gate.sync(graph, &mask);
        let ctx = Ctx { graph, topo: &topo, gate: &gate };

        let edge_to = |to_id: u32| -> EdgeIdx {
            let to = graph.node_index(to_id).unwrap();
            (0..graph.edge_count() as EdgeIdx).find(|&e| graph.edge(e).to == to).unwrap()
        };
        let (esc_e, esc_n, esc_w) = (edge_to(10), edge_to(11), edge_to(12));
        let start = graph.node_index(1).unwrap();
        let z_mid = (LEVEL_1F.1 + LEVEL_2F.1) as f32 * 0.5;

        // Heading East (90°): East bank > North bank > West bank, and West is still non-zero (finite).
        let mut hmm = Hmm::new(HmmConfig::default(), graph.node_count());
        hmm.reset_exact_at_node(ctx, start);
        hmm.set_heading(Some(90.0));
        hmm.altitude(ctx, z_mid, 1.2, true);
        let w = |hmm: &Hmm, edge: EdgeIdx| hmm.hypotheses().iter().find(|h| h.edge == edge).map(|h| h.logw).expect("hypothesis kept");
        let (we, wn, ww) = (w(&hmm, esc_e), w(&hmm, esc_n), w(&hmm, esc_w));
        assert!(we > wn + 1.5, "aligned East ({we}) must outrank perpendicular North ({wn})");
        assert!(wn > ww + 1.5, "perpendicular North ({wn}) must outrank opposite West ({ww})");
        assert!(ww.is_finite(), "opposite bank must stay penalized, not zeroed");

        // Heading West (270°): West bank immediately outranks East bank.
        hmm.reset_exact_at_node(ctx, start);
        hmm.set_heading(Some(270.0));
        hmm.altitude(ctx, z_mid, 1.2, true);
        let (we2, ww2) = (w(&hmm, esc_e), w(&hmm, esc_w));
        assert!(ww2 > we2 + 3.0, "West heading must favor West bank ({ww2}) over East ({we2})");

        // Missing heading: all three equidistant banks receive equal weight.
        hmm.reset_exact_at_node(ctx, start);
        hmm.set_heading(None);
        hmm.altitude(ctx, z_mid, 1.2, true);
        let (we0, wn0, ww0) = (w(&hmm, esc_e), w(&hmm, esc_n), w(&hmm, esc_w));
        assert!((we0 - wn0).abs() < 1e-4 && (we0 - ww0).abs() < 1e-4, "unknown heading must not bias banks: {we0}, {wn0}, {ww0}");

        // Reversed traversal (to -> from) reads start_bearing_deg (270° on esc_e).
        assert_eq!(ctx.travel_bearing_deg(esc_e, true), Some(90.0));
        assert_eq!(ctx.travel_bearing_deg(esc_e, false), Some(270.0));
    }

    #[test]
    fn switchback_multi_flight_escalator_does_not_penalize_second_flight_or_side_approach() {
        use knz_core::testkit::{fake_glb, rfc3339, Fixture, GraphAuthor, ANCHOR, NOW_MS};
        use serde_json::json;

        let lvl_1f = ("level-1f", 0.0);
        let lvl_m2 = ("level-m2f", 4.0);
        let lvl_2f = ("level-2f", 8.0);

        let mut g = GraphAuthor::new();
        g.node(1, 0.0, 0.0, lvl_1f, "landing");
        g.node(2, 10.0, 0.0, lvl_1f, "walk");
        // 2-flight switchback escalator: 1 -> 10 (East 90°) then 10 -> 20 (West 270°),
        // alongside a competing straight-ahead 2nd flight 10 -> 22 (East 90°) so
        // recursive `heading = None` is exercised directly (not just `min_esc_pen`).
        g.node(10, 0.0, 0.0, lvl_m2, "landing");
        g.node(20, 0.0, 0.0, lvl_2f, "landing");
        g.node(22, 0.0, 0.0, lvl_2f, "landing");
        // Co-located 2-segment elevator shaft: 1 -> 11 -> 21.
        g.node(11, 0.0, 0.0, lvl_m2, "elevator");
        g.node(21, 0.0, 0.0, lvl_2f, "elevator");
        g.edge(1, 2, json!({ "width_m": 4.0 }));
        g.edge(
            1,
            10,
            json!({ "connector": "escalator", "step_free": false, "one_way": true, "asset_id": "esc-f1", "start_bearing_deg": 270.0, "end_bearing_deg": 90.0 }),
        );
        g.edge(10, 20, json!({ "connector": "escalator", "step_free": false, "one_way": true, "asset_id": "esc-f2-west", "start_bearing_deg": 90.0, "end_bearing_deg": 270.0 }));
        g.edge(10, 22, json!({ "connector": "escalator", "step_free": false, "one_way": true, "asset_id": "esc-f2-east", "start_bearing_deg": 270.0, "end_bearing_deg": 90.0 }));
        g.edge(1, 11, json!({ "connector": "elevator", "step_free": true, "asset_id": "ev-s1" }));
        g.edge(11, 21, json!({ "connector": "elevator", "step_free": true, "asset_id": "ev-s2" }));

        let fixture = Fixture {
            manifest: json!({
                "schema_version": "1.1",
                "station_id": "sim-switchback-esc",
                "name": { "ja": "模擬折返エスカレータ", "en": "Simulated Switchback Escalator" },
                "generated_at": rfc3339(NOW_MS),
                "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
                "frame": "station-local-tp",
                "floors": [
                    { "level_id": lvl_1f.0, "ordinal": 0, "short_name": "1F",  "name": { "ja": "1F",  "en": "1F"  }, "z_m": lvl_1f.1, "glb_path": "3d/0.glb" },
                    { "level_id": lvl_m2.0, "ordinal": 1, "short_name": "M2F", "name": { "ja": "M2F", "en": "M2F" }, "z_m": lvl_m2.1, "glb_path": "3d/1.glb" },
                    { "level_id": lvl_2f.0, "ordinal": 2, "short_name": "2F",  "name": { "ja": "2F",  "en": "2F"  }, "z_m": lvl_2f.1, "glb_path": "3d/2.glb" }
                ],
                "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
                "credits": ["Synthetic switchback escalator fixture"],
            }),
            graph: g.graph("1.1"),
            pois: json!({ "schema_version": "1.1", "pois": [] }),
            blobs: vec![("3d/0.glb".into(), fake_glb(64, 0)), ("3d/1.glb".into(), fake_glb(64, 1)), ("3d/2.glb".into(), fake_glb(64, 2))],
            texts: Vec::new(),
            align_store: true,
            write_checksums: true,
            write_content_hash: true,
        };
        let pkg = sim::load(&fixture);
        let graph = pkg.graph();
        let topo = Topology::build(graph, pkg.levels());
        let mask = GraphOverlayMask::new(graph);
        let mut gate = EdgeGate::default();
        gate.sync(graph, &mask);
        let ctx = Ctx { graph, topo: &topo, gate: &gate };

        let edge_to = |to_id: u32| -> EdgeIdx {
            let to = graph.node_index(to_id).unwrap();
            (0..graph.edge_count() as EdgeIdx).find(|&e| graph.edge(e).to == to).unwrap()
        };
        let (esc_f2_west, esc_f2_east, ev_s2) = (edge_to(20), edge_to(22), edge_to(21));
        let start = graph.node_index(1).unwrap();
        let mut hmm = Hmm::new(HmmConfig::default(), graph.node_count());

        // Case 1: Boarding East (90°) onto flight 1; node 10 branches to both a
        // reversed West (270°) switchback flight and a straight East (90°) flight.
        // Because recursion passes `heading = None`, the reversed switchback flight
        // must match both the straight flight and the 2-segment elevator equally.
        hmm.reset_exact_at_node(ctx, start);
        hmm.set_heading(Some(90.0));
        hmm.altitude(ctx, 6.5, 1.2, true);
        let w_esc2_w = hmm.hypotheses().iter().find(|h| h.edge == esc_f2_west).map(|h| h.logw).expect("switchback flight 2 kept");
        let w_esc2_e = hmm.hypotheses().iter().find(|h| h.edge == esc_f2_east).map(|h| h.logw).expect("straight flight 2 kept");
        let w_ev2 = hmm.hypotheses().iter().find(|h| h.edge == ev_s2).map(|h| h.logw).expect("elevator seg 2 kept");
        assert!(
            (w_esc2_w - w_esc2_e).abs() < 1e-4 && (w_esc2_w - w_ev2).abs() < 1e-4,
            "reversed flight 2 ({w_esc2_w}) must match straight flight 2 ({w_esc2_e}) and elevator ({w_ev2})"
        );

        // Case 2: Approaching from the side (North 0°) with a single escalator at node 1.
        // Relative penalty (esc_pen - min_esc_pen == 0) must not penalize the escalator against the elevator.
        hmm.reset_exact_at_node(ctx, start);
        hmm.set_heading(Some(0.0));
        hmm.altitude(ctx, 6.5, 1.2, true);
        let w_esc2_side = hmm.hypotheses().iter().find(|h| h.edge == esc_f2_west).map(|h| h.logw).expect("flight 2 kept on side approach");
        let w_ev2_side = hmm.hypotheses().iter().find(|h| h.edge == ev_s2).map(|h| h.logw).expect("elevator seg 2 kept on side approach");
        assert!((w_esc2_side - w_ev2_side).abs() < 1e-4, "single escalator approached sideways ({w_esc2_side}) must not lose to elevator ({w_ev2_side})");
    }

    #[test]
    fn open_plaza_relaxes_diagonal_heading_penalty_while_narrow_corridor_keeps_strict_discipline() {
        use knz_core::testkit::{fake_glb, rfc3339, Fixture, GraphAuthor, ANCHOR, LEVEL_1F, NOW_MS};
        use serde_json::json;

        let floor = HmmConfig::default().step_sigma_floor_m;

        // 1. Narrow / standard corridors (`width_m < 6.0` or `None` / non-finite) preserve exact legacy values.
        assert_eq!(plaza_lateral_slack(None, floor), (floor, 1.0));
        assert_eq!(plaza_lateral_slack(Some(f32::NAN), floor), (floor, 1.0));
        assert_eq!(plaza_lateral_slack(Some(2.5), floor), ((2.5 * 0.25_f32).clamp(floor, 2.0), 1.0));
        assert_eq!(plaza_lateral_slack(Some(5.99), floor), ((5.99 * 0.25_f32).clamp(floor, 2.0), 1.0));
        // Continuity at the 6.0 m boundary.
        let (s6, p6) = plaza_lateral_slack(Some(6.0), floor);
        assert!((s6 - 1.5).abs() < 1e-6 && (p6 - 1.0).abs() < 1e-6);

        // Monotonic relaxation across 6 m -> 12 m -> 20 m -> 25 m (plateau at 0.30).
        let (s12, p12) = plaza_lateral_slack(Some(12.0), floor);
        let (s25, p25) = plaza_lateral_slack(Some(25.0), floor);
        assert!(s12 > s6 && s25 > s12 && (s25 - OPEN_PLAZA_SIGMA_CAP_M).abs() < 1e-6);
        assert!(p12 < 1.0 && p12 > 0.30 && (p25 - 0.30).abs() < 1e-6);

        // 2. End-to-end HMM step comparison: walk diagonally (NE = 45°) along an east-west medial-axis spoke
        //    on a narrow corridor (2.5 m), medium plaza (12.0 m), and wide plaza (25.0 m).
        let run_diagonal_step = |width_m: Option<f64>| -> (f32, f32, f32) {
            let mut g = GraphAuthor::new();
            g.node(1, -20.0, 0.0, LEVEL_1F, "walk");
            g.node(2, 0.0, 0.0, LEVEL_1F, "walk");
            g.node(3, 20.0, 0.0, LEVEL_1F, "walk");
            let props = match width_m {
                Some(w) => json!({ "width_m": w }),
                None => json!({}),
            };
            g.edge(1, 2, props.clone());
            g.edge(2, 3, props);

            let fixture = Fixture {
                manifest: json!({
                    "schema_version": "1.1",
                    "station_id": "sim-plaza-slack",
                    "name": { "ja": "模擬広場", "en": "Simulated Plaza" },
                    "generated_at": rfc3339(NOW_MS),
                    "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
                    "frame": "station-local-tp",
                    "floors": [
                        { "level_id": LEVEL_1F.0, "ordinal": 0, "short_name": "1F", "name": { "ja": "1F", "en": "1F" }, "z_m": LEVEL_1F.1, "glb_path": "3d/0.glb" }
                    ],
                    "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
                    "credits": ["Synthetic plaza fixture"],
                }),
                graph: g.graph("1.1"),
                pois: json!({ "schema_version": "1.1", "pois": [] }),
                blobs: vec![("3d/0.glb".into(), fake_glb(64, 0))],
                texts: Vec::new(),
                align_store: true,
                write_checksums: true,
                write_content_hash: true,
            };
            let pkg = sim::load(&fixture);
            let graph = pkg.graph();
            let topo = Topology::build(graph, pkg.levels());
            let mask = GraphOverlayMask::new(graph);
            let mut gate = EdgeGate::default();
            gate.sync(graph, &mask);
            let ctx = Ctx { graph, topo: &topo, gate: &gate };

            let mid = graph.node_index(2).unwrap();
            let east_edge = (0..graph.edge_count() as EdgeIdx).find(|&e| graph.edge(e).to == graph.node_index(3).unwrap()).unwrap();
            let west_edge = (0..graph.edge_count() as EdgeIdx).find(|&e| graph.edge(e).from == graph.node_index(1).unwrap()).unwrap();

            let mut hmm = Hmm::new(HmmConfig::default(), graph.node_count());
            hmm.reset_exact_at_node(ctx, mid);
            // Step 0.75 m heading NE (45°, i.e., 45° off the East spoke and 135° off the West spoke).
            hmm.step(ctx, 0.75, 45.0, 15.0);

            let best_on = |edge: EdgeIdx, moving: bool| -> f32 {
                hmm.hypotheses()
                    .iter()
                    .filter(|h| h.edge == edge && ((ctx.pos(h.edge, h.t)[0].abs() > 0.2) == moving))
                    .map(|h| h.logw)
                    .fold(f32::NEG_INFINITY, f32::max)
            };
            let w_fwd = best_on(east_edge, true);
            let w_back = best_on(west_edge, true);
            let w_still = hmm.hypotheses().iter().filter(|h| ctx.pos(h.edge, h.t)[0].abs() <= 0.2).map(|h| h.logw).fold(f32::NEG_INFINITY, f32::max);
            (w_fwd - w_still, w_fwd - w_back, w_fwd)
        };

        let (adv_none, _, _) = run_diagonal_step(None);
        let (adv_narrow, gap_narrow, _) = run_diagonal_step(Some(2.5));
        let (adv_mid_plaza, gap_mid_plaza, _) = run_diagonal_step(Some(12.0));
        let (adv_wide_plaza, gap_wide_plaza, _) = run_diagonal_step(Some(25.0));

        // Narrow (2.5 m) and unknown width keep strict heading discipline; wide plazas smoothly relax it.
        assert!(adv_mid_plaza > adv_narrow + 1.0, "12 m plaza ({adv_mid_plaza}) must relax diagonal penalty vs 2.5 m corridor ({adv_narrow})");
        assert!(adv_wide_plaza > adv_mid_plaza + 0.15, "25 m plaza ({adv_wide_plaza}) must relax further vs 12 m plaza ({adv_mid_plaza})");
        assert!(adv_none <= adv_narrow + 0.5, "unknown width ({adv_none}) must stay at least as strict as 2.5 m ({adv_narrow})");

        // Even at 25 m open plaza, forward diagonal travel still clearly outranks standing still AND backward reversal!
        assert!(adv_wide_plaza > 0.5, "wide plaza diagonal step must advance smoothly over stand-still: {adv_wide_plaza}");
        assert!(gap_wide_plaza > 0.3, "wide plaza keeps directional preference over backward step: {gap_wide_plaza}");
        assert!(
            gap_narrow > gap_mid_plaza && gap_mid_plaza > gap_wide_plaza,
            "angular gap shrinks smoothly: {gap_narrow} > {gap_mid_plaza} > {gap_wide_plaza}"
        );
    }
}
