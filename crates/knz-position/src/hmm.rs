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
//!   never enter a riding connector (elevator, escalator) and never leave
//!   the graph, so there is no transition through a wall.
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
use knz_core::routing::graph::{EdgeIdx, Graph, NodeIdx};
use serde::{Deserialize, Serialize};

use crate::topology::{EdgeGate, Motion, Topology};

/// A ride this close (in height) to an end has arrived there.
const RIDE_END_SNAP_M: f32 = 0.6;
/// Step lengths tried per PDR step, as multiples of the reported one.
const STEP_SCALES: [f32; 3] = [0.7, 1.0, 1.3];
/// States this close to the best one form the reported cluster.
const CLUSTER_M: f32 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HmmConfig {
    /// States kept after each update.
    pub beam: usize,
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

/// One weighted state.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Hyp {
    pub edge: EdgeIdx,
    pub t: f32,
    pub logw: f32,
}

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
        [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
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

/// Where the beam is and how sure it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Summary {
    pub edge: EdgeIdx,
    pub t: f32,
    pub group: GroupIdx,
    /// Posterior mass of `group`.
    pub group_mass: f32,
    /// Weighted mean of the states clustered around the best one.
    pub xyz: [f32; 3],
    pub spread_m: f32,
}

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
    /// `(edge, t, hidden)`: a step candidate and the horizontal progress
    /// its walk made on flights beyond what their compressed geometry shows.
    cand: Vec<(EdgeIdx, f32, [f32; 2])>,
    // Multi-source Dijkstra scratch, reused across updates.
    dist: Vec<f32>,
    source: Vec<u32>,
    stamp: Vec<u32>,
    epoch: u32,
    heap: BinaryHeap<Frontier>,
    touched: Vec<NodeIdx>,
}

impl Hmm {
    pub fn new(config: HmmConfig, node_count: usize) -> Self {
        Self { config, dist: vec![0.0; node_count], source: vec![0; node_count], stamp: vec![0; node_count], ..Self::default() }
    }

    pub fn hypotheses(&self) -> &[Hyp] {
        &self.hyps
    }

    pub fn is_empty(&self) -> bool {
        self.hyps.is_empty()
    }

    pub fn clear(&mut self) {
        self.hyps.clear();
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
                self.hyps.push(Hyp { edge, t, logw });
            }
        }
        self.normalize(ctx);
    }

    /// Replaces the beam with a fix at `node` known to `sigma_m`: the node
    /// plus states along its walkable edges, Gaussian in walking distance.
    pub fn reset_spread(&mut self, ctx: Ctx, node: NodeIdx, sigma_m: f32) -> bool {
        self.hyps.clear();
        let Some((edge, t)) = ctx.at_node(node) else { return false };
        self.hyps.push(Hyp { edge, t, logw: 0.0 });
        let inv = 0.5 / (sigma_m * sigma_m).max(1e-3);
        let spacing = self.config.merge_m * 1.5;
        for &(edge, _) in ctx.topo.incident(node) {
            if ctx.topo.motion(edge) != Motion::Flat || ctx.gate.is_blocked(edge) {
                continue;
            }
            let len = ctx.topo.hlen[edge as usize];
            let forward = ctx.graph.edge(edge).from == node;
            let mut d = spacing;
            while d < len && d <= 2.0 * sigma_m {
                let f = d / len;
                self.hyps.push(Hyp { edge, t: if forward { f } else { 1.0 - f }, logw: -d * d * inv });
                d += spacing;
            }
        }
        self.normalize(ctx);
        true
    }

    /// Replaces the beam with a fix `t` of the way along `edge`, known to
    /// `sigma_m`: the point plus states either side of it along the edge.
    pub fn reset_on_edge(&mut self, ctx: Ctx, edge: EdgeIdx, t: f32, sigma_m: f32) {
        self.hyps.clear();
        self.hyps.push(Hyp { edge, t: t.clamp(0.0, 1.0), logw: 0.0 });
        let len = ctx.topo.hlen[edge as usize].max(1e-3);
        let inv = 0.5 / (sigma_m * sigma_m).max(1e-3);
        let spacing = self.config.merge_m * 1.5;
        let mut d = spacing;
        while d <= 2.0 * sigma_m {
            for side in [t - d / len, t + d / len] {
                if (0.0..=1.0).contains(&side) {
                    self.hyps.push(Hyp { edge, t: side, logw: -d * d * inv });
                }
            }
            d += spacing;
        }
        self.normalize(ctx);
    }

    /// Adds states at the projection of `xy` onto the walkable edges around
    /// `nodes` (a fix rarely falls on a node), weighted
    /// `base - d² / 2σ²` by their distance from `xy`. `replace` drops the
    /// current beam first.
    pub fn add_projected(&mut self, ctx: Ctx, nodes: &[NodeIdx], xy: [f32; 2], sigma_m: f32, base: f32, replace: bool) -> bool {
        if replace {
            self.hyps.clear();
        }
        let inv = 0.5 / (sigma_m * sigma_m);
        let before = self.hyps.len();
        for &node in nodes {
            for &(edge, _) in ctx.topo.incident(node) {
                if ctx.topo.motion(edge) != Motion::Flat || ctx.gate.is_blocked(edge) {
                    continue;
                }
                let e = ctx.graph.edge(edge);
                let (a, b) = (ctx.graph.node_xyz(e.from), ctx.graph.node_xyz(e.to));
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let len2 = dx * dx + dy * dy;
                let t = if len2 > 1e-6 { (((xy[0] - a[0]) * dx + (xy[1] - a[1]) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
                let (px, py) = (a[0] + dx * t, a[1] + dy * t);
                let d2 = (px - xy[0]).powi(2) + (py - xy[1]).powi(2);
                self.hyps.push(Hyp { edge, t, logw: base - d2 * inv });
            }
        }
        let added = self.hyps.len() > before;
        self.normalize(ctx);
        added
    }

    pub fn max_logw(&self) -> f32 {
        self.hyps.iter().map(|h| h.logw).fold(f32::NEG_INFINITY, f32::max)
    }

    /// PDR step: walk every state one step along the graph.
    ///
    /// Candidates land at 0.7, 1.0 and 1.3 step lengths so along-track
    /// uncertainty spreads symmetrically. The likelihood is anisotropic:
    /// along the PDR vector the error is step-length error; across it,
    /// corridor width plus heading error.
    pub fn step(&mut self, ctx: Ctx, step_length_m: f32, heading_deg: f32, heading_accuracy_deg: f32) {
        let cfg = self.config;
        let length = step_length_m.clamp(0.05, 2.5);
        let (sin, cos) = heading_deg.to_radians().sin_cos();
        let u = [sin, cos];
        let sigma_heading = heading_accuracy_deg.abs().to_radians().min(std::f32::consts::PI);
        let var_along = (length * cfg.step_length_sigma).powi(2) + (length * (1.0 - sigma_heading.cos())).powi(2) + 0.05 * 0.05;
        let var_across = cfg.step_sigma_floor_m.powi(2) + (length * sigma_heading.min(std::f32::consts::FRAC_PI_2).sin()).powi(2);
        let (inv_along, inv_across) = (0.5 / var_along, 0.5 / var_across);

        let mut next = std::mem::take(&mut self.next);
        let mut cand = std::mem::take(&mut self.cand);
        next.clear();
        for h in &self.hyps {
            let p0 = ctx.pos(h.edge, h.t);
            cand.clear();
            for scale in STEP_SCALES {
                self.expand(ctx, *h, length * scale, &mut cand);
            }
            for &(edge, t, hidden) in &cand {
                let p = ctx.pos(edge, t);
                // A flight drawn shorter than it walks still advances the
                // traveller along its own direction.
                let (ex, ey) = (p[0] + hidden[0] - p0[0] - length * u[0], p[1] + hidden[1] - p0[1] - length * u[1]);
                let along = ex * u[0] + ey * u[1];
                let across = ex * u[1] - ey * u[0];
                next.push(Hyp { edge, t, logw: h.logw - along * along * inv_along - across * across * inv_across });
            }
            next.push(Hyp { logw: h.logw - cfg.stand_still_penalty, ..*h });
        }
        std::mem::swap(&mut self.hyps, &mut next);
        self.next = next;
        self.cand = cand;
        self.normalize(ctx);
    }

    fn expand(&self, ctx: Ctx, h: Hyp, length: f32, out: &mut Vec<(EdgeIdx, f32, [f32; 2])>) {
        let e = ctx.graph.edge(h.edge);
        if at_end(h.t) {
            // Standing on a node: every edge the gate lets it enter, whichever
            // one names the node.
            self.walk_from(ctx, ctx.near_node(h.edge, h.t), None, length, [0.0; 2], 1, out);
            return;
        }
        if ctx.topo.motion(h.edge) == Motion::Ride {
            // Steps during a ride mean the ride is over (the barometer lags
            // the last metre or so): leave from the nearer end.
            if h.t <= 0.25 || h.t >= 0.75 {
                let node = ctx.near_node(h.edge, h.t);
                self.walk_from(ctx, node, Some(h.edge), length, [0.0; 2], 1, out);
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
                out.push((h.edge, if forward { h.t + dt } else { h.t - dt }, unseen(length)));
            } else {
                let node = if forward { e.to } else { e.from };
                self.walk_from(ctx, node, Some(h.edge), length - room, unseen(room), 1, out);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_from(&self, ctx: Ctx, node: NodeIdx, came: Option<EdgeIdx>, budget: f32, hidden: [f32; 2], depth: u8, out: &mut Vec<(EdgeIdx, f32, [f32; 2])>) {
        let cap = self.config.max_candidates_per_state;
        let mut moved = false;
        for &(edge, other) in ctx.topo.incident(node) {
            if out.len() >= cap {
                return;
            }
            if Some(edge) == came || !ctx.topo.motion(edge).walkable() || !ctx.gate.can_enter(ctx.graph, edge, node) {
                continue;
            }
            moved = true;
            let forward = ctx.graph.edge(edge).from == node;
            let len = ctx.topo.wlen[edge as usize];
            let add = |walked: f32| {
                let u = ctx.unseen(edge, forward, walked);
                [hidden[0] + u[0], hidden[1] + u[1]]
            };
            if len >= budget || depth >= self.config.max_expand_depth {
                let f = if len > 0.0 { (budget / len).min(1.0) } else { 1.0 };
                out.push((edge, if forward { f } else { 1.0 - f }, add(f * len)));
            } else {
                self.walk_from(ctx, other, Some(edge), budget - len, add(len), depth + 1, out);
            }
        }
        if !moved {
            // Dead end: the walk stops at the node.
            if let Some((edge, t)) = came.map(|c| (c, if ctx.graph.edge(c).from == node { 0.0 } else { 1.0 })) {
                out.push((edge, t, hidden));
            }
        }
    }

    /// Barometric height update. `branch` lets states change storey via a
    /// nearby connector; leave it off while the barometer is unsure.
    pub fn altitude(&mut self, ctx: Ctx, z_obs: f32, sigma_m: f32, branch: bool) {
        // Rides and climbs in progress follow the barometer along their
        // connector: on a flight, height says how far up it the traveller
        // is better than a step count does (stair strides are short and
        // a package may draw the flight shorter than it walks).
        for h in &mut self.hyps {
            if ctx.topo.motion(h.edge) == Motion::Flat || at_end(h.t) {
                continue;
            }
            let e = ctx.graph.edge(h.edge);
            let (za, zb) = (ctx.graph.node_xyz(e.from)[2], ctx.graph.node_xyz(e.to)[2]);
            if (zb - za).abs() < 0.1 {
                continue;
            }
            let mut target = ((z_obs - za) / (zb - za)).clamp(0.0, 1.0);
            // Within the barometer's lag of an end, the ride is over.
            let rise = (zb - za).abs();
            if (1.0 - target) * rise < RIDE_END_SNAP_M {
                target = 1.0;
            } else if target * rise < RIDE_END_SNAP_M {
                target = 0.0;
            }
            if (target > h.t && ctx.may_move(h.edge, h.t, true)) || (target < h.t && ctx.may_move(h.edge, h.t, false)) {
                h.t = target;
            }
        }

        if branch {
            self.branch(ctx, z_obs);
        }
        let inv = 0.5 / (sigma_m * sigma_m);
        for h in &mut self.hyps {
            let dz = z_obs - ctx.pos(h.edge, h.t)[2];
            h.logw -= dz * dz * inv;
        }
        self.normalize(ctx);
    }

    fn branch(&mut self, ctx: Ctx, z_obs: f32) {
        let cfg = self.config;
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.stamp.iter_mut().for_each(|s| *s = 0);
            self.epoch = 1;
        }
        self.heap.clear();
        self.touched.clear();
        let epoch = self.epoch;

        // Sources: where every state a storey away from the barometer can
        // stand without crossing a closed or wrong-way edge.
        let mut sources: Vec<(NodeIdx, f32, u32)> = Vec::new();
        for (i, h) in self.hyps.iter().enumerate() {
            if (z_obs - ctx.pos(h.edge, h.t)[2]).abs() <= cfg.branch_gate_m {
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
            if ctx.may_move(h.edge, h.t, false) {
                sources.push((e.from, h.t * len, i as u32));
            }
            if ctx.may_move(h.edge, h.t, true) {
                sources.push((e.to, (1.0 - h.t) * len, i as u32));
            }
        }
        for (node, d, source) in sources {
            self.relax(node, d, source, epoch);
        }
        while let Some(Frontier { dist, node }) = self.heap.pop() {
            if dist > self.dist[node as usize] {
                continue;
            }
            for &(edge, other) in ctx.topo.incident(node) {
                if ctx.topo.motion(edge) != Motion::Flat || !ctx.gate.can_enter(ctx.graph, edge, node) {
                    continue;
                }
                let d = dist + ctx.topo.hlen[edge as usize];
                if d <= cfg.branch_radius_m {
                    let source = self.source[node as usize];
                    self.relax(other, d, source, epoch);
                }
            }
        }

        let inv = 0.5 / (cfg.branch_sigma_m * cfg.branch_sigma_m);
        let mut born = std::mem::take(&mut self.next);
        born.clear();
        for &node in &self.touched {
            let (d, source) = (self.dist[node as usize], self.source[node as usize]);
            let base = self.hyps[source as usize].logw - d * d * inv - cfg.branch_penalty;
            chain(ctx, node, None, z_obs, base, cfg.branch_gate_m, 0, &mut born);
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
        let gate_m = self.config.branch_gate_m;
        let top = if self.hyps.is_empty() { 0.0 } else { self.max_logw() };
        let inv = 0.5 / (sigma_m * sigma_m).max(1e-3);
        let mut born = std::mem::take(&mut self.next);
        born.clear();
        // Connector feet on the locked storey, nearest first.
        let mut feet: Vec<(f32, NodeIdx)> = (0..ctx.graph.node_count() as NodeIdx)
            .filter(|&node| ctx.topo.node_group[node as usize] == from && ctx.topo.incident(node).iter().any(|&(edge, _)| ctx.topo.motion(edge).vertical()))
            .map(|node| {
                let p = ctx.graph.node_xyz(node);
                ((p[0] - xy[0]).powi(2) + (p[1] - xy[1]).powi(2), node)
            })
            .collect();
        let mut used = 0usize;
        // Nearest first. Selection, not a sort: few feet are ever taken.
        while used < max_connectors {
            let Some(i) = (0..feet.len()).min_by(|&a, &b| feet[a].0.total_cmp(&feet[b].0).then_with(|| feet[a].1.cmp(&feet[b].1))) else { break };
            let (d2, node) = feet.swap_remove(i);
            let start = born.len();
            chain(ctx, node, None, z_obs, top - d2 * inv - penalty, gate_m, 0, &mut born);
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
                if (far_z - z_obs).abs() <= gate_m {
                    born[keep] = Hyp { t: if forward { 1.0 } else { 0.0 }, ..born[i] };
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
                if let Some((edge, t)) = ctx.at_node(ctx.near_node(h.edge, h.t)) {
                    h.edge = edge;
                    h.t = t;
                }
            }
        }
        let bucket = |h: &Hyp| {
            let e = ctx.graph.edge(h.edge);
            let dz = (ctx.graph.node_xyz(e.to)[2] - ctx.graph.node_xyz(e.from)[2]).abs();
            let len = ctx.topo.hlen[h.edge as usize].max(dz);
            (h.t * len / cfg.merge_m).round() as i32
        };
        self.hyps.sort_unstable_by(|a, b| {
            a.edge.cmp(&b.edge).then_with(|| bucket(a).cmp(&bucket(b))).then_with(|| b.logw.total_cmp(&a.logw)).then_with(|| a.t.total_cmp(&b.t))
        });
        let mut merged: Vec<Hyp> = std::mem::take(&mut self.next);
        merged.clear();
        let mut key = None;
        for h in &self.hyps {
            let k = (h.edge, bucket(h));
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
        let order = |a: &Hyp, b: &Hyp| b.logw.total_cmp(&a.logw).then_with(|| a.edge.cmp(&b.edge)).then_with(|| a.t.total_cmp(&b.t));
        if self.hyps.len() > cfg.beam {
            self.hyps.select_nth_unstable_by(cfg.beam, order);
            self.hyps.truncate(cfg.beam);
        }
        self.hyps.sort_unstable_by(order);
        for h in &mut self.hyps {
            h.logw -= max;
        }
        max
    }

    /// Posterior per storey and the estimate on `prefer` (when any state is
    /// on it) or on the most probable storey.
    pub fn summary(&self, ctx: Ctx, prefer: Option<GroupIdx>) -> Option<Summary> {
        let mut masses: Vec<(GroupIdx, f32)> = Vec::new();
        let mut total = 0.0;
        for h in &self.hyps {
            let w = h.logw.exp();
            total += w;
            let g = ctx.group(h.edge, h.t);
            match masses.iter_mut().find(|(group, _)| *group == g) {
                Some((_, m)) => *m += w,
                None => masses.push((g, w)),
            }
        }
        if total <= 0.0 {
            return None;
        }
        let best = masses.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1).then_with(|| b.0.cmp(&a.0)))?;
        let (group, mass) = prefer.and_then(|g| masses.iter().copied().find(|(m, _)| *m == g)).unwrap_or(best);
        // `hyps` is sorted best first.
        let top = self.hyps.iter().find(|h| ctx.group(h.edge, h.t) == group)?;
        let anchor = ctx.pos(top.edge, top.t);
        let (mut sw, mut sum, mut sq) = (0.0f32, [0.0f32; 3], 0.0f32);
        for h in self.hyps.iter().filter(|h| ctx.group(h.edge, h.t) == group) {
            let p = ctx.pos(h.edge, h.t);
            if (p[0] - anchor[0]).hypot(p[1] - anchor[1]) > CLUSTER_M {
                continue;
            }
            let w = h.logw.exp();
            sw += w;
            for k in 0..3 {
                sum[k] += w * p[k];
            }
        }
        let mean = [sum[0] / sw, sum[1] / sw, sum[2] / sw];
        for h in self.hyps.iter().filter(|h| ctx.group(h.edge, h.t) == group) {
            let p = ctx.pos(h.edge, h.t);
            let d2 = (p[0] - mean[0]).powi(2) + (p[1] - mean[1]).powi(2);
            sq += h.logw.exp() * d2;
        }
        Some(Summary { edge: top.edge, t: top.t, group, group_mass: mass / total, xyz: mean, spread_m: (sq / mass.max(1e-12)).sqrt() })
    }
}

/// States entering vertical connectors at `node` toward `z_obs`, following
/// a shaft or flight onward while the barometer is still further away.
#[allow(clippy::too_many_arguments)]
fn chain(ctx: Ctx, node: NodeIdx, came: Option<EdgeIdx>, z_obs: f32, logw: f32, gate_m: f32, depth: u8, out: &mut Vec<Hyp>) {
    let zn = ctx.graph.node_xyz(node)[2];
    let want = z_obs - zn;
    if want.abs() <= gate_m || depth > 3 {
        return;
    }
    for &(edge, other) in ctx.topo.incident(node) {
        if Some(edge) == came || !ctx.topo.motion(edge).vertical() || !ctx.gate.can_enter(ctx.graph, edge, node) {
            continue;
        }
        let zo = ctx.graph.node_xyz(other)[2];
        if (zo - zn) * want <= 0.0 {
            continue;
        }
        let frac = (want / (zo - zn)).clamp(0.0, 1.0);
        let forward = ctx.graph.edge(edge).from == node;
        out.push(Hyp { edge, t: if forward { frac } else { 1.0 - frac }, logw });
        if frac >= 1.0 {
            chain(ctx, other, Some(edge), z_obs, logw - 0.5, gate_m, depth + 1, out);
        }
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
