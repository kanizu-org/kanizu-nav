//! A* over the CSR graph with a reusable, epoch-stamped scratch buffer.
//!
//! One function serves every search the router runs: goal-directed A*,
//! one-to-all floods (no goal, zero heuristic) and backward reachability
//! (the reverse CSR). Each relaxation reads one [`HalfEdge`], one mask byte
//! and one mask float — no hashing, no allocation.
//!
//! # Ride state
//!
//! An elevator's call-and-wait time is paid once per ride, not once per
//! floor passed, so the cost of an elevator arc depends on how the traveller
//! reached its tail. The search therefore runs over `(node, riding)` states:
//! `riding` is set on arrival by an [`arc_flag::RIDE`] arc and waives the
//! next elevator arc's boarding time. Arc costs within that state graph are
//! fixed and non-negative, so A* stays exact. Only elevator stops ever have
//! a second state; everywhere else the search does the work it did before.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use super::graph::{arc_flag, Csr, EdgeIdx, HalfEdge, NodeIdx, ZoneIdx, INTERMEDIATE_ELEVATOR_DWELL_S, UNPAID_ZONE};
use super::overlay::{edge_flag, GraphOverlayMask};
use super::RouteSummary;

/// A search state: `node << 1 | riding`.
type State = u32;
const NO_STATE: State = u32::MAX;
const RIDING: State = 1;

#[derive(Debug, Clone, Copy)]
struct Open {
    key: f64,
    /// Real seconds and metres of the state's path when it was pushed.
    seconds: f64,
    metres: f64,
    state: State,
}

impl PartialEq for Open {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Open {}

impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Open {
    /// Reversed so `BinaryHeap` pops the smallest key. Equal keys pop the
    /// path with fewer real seconds, then fewer metres, then the smallest
    /// state: a state never pops before a predecessor across a zero-weight
    /// arc, and every search is fully deterministic.
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .key
            .total_cmp(&self.key)
            .then_with(|| other.seconds.total_cmp(&self.seconds))
            .then_with(|| other.metres.total_cmp(&self.metres))
            .then_with(|| other.state.cmp(&self.state))
    }
}

/// Per-search working memory. Allocated once, reused for every query.
///
/// State is validated by an epoch stamp, so starting a search costs `O(1)`
/// instead of clearing `O(nodes)` arrays.
#[derive(Debug, Default)]
pub struct RouteScratch {
    g: Vec<f64>,
    parent: Vec<State>,
    parent_arc: Vec<u32>,
    /// `epoch` = open, `epoch + 1` = closed, anything else = untouched.
    stamp: Vec<u32>,
    epoch: u32,
    heap: BinaryHeap<Open>,
    /// States in the order they were settled.
    settled: Vec<State>,
    pub(crate) zone_allowed: Vec<bool>,
    /// Un-penalised seconds, metres and outdoor metres along each state's
    /// best path. The objective `g` applies MLIT effort multipliers, weights
    /// outdoor edges ×5 under `prefer_indoor`, or counts metres under
    /// `Shortest`; these never do. Seconds and metres add each arc in `f64`
    /// in travel order, exactly as a route's `duration_s` and `distance_m` do.
    real_s: Vec<f64>,
    real_m: Vec<f64>,
    outdoor_m: Vec<f32>,
    /// Tiered floods only: gate crossings so far, the zone the traveller is
    /// in, and the first gate crossed.
    tier: Vec<u8>,
    entry_zone: Vec<ZoneIdx>,
    gate: Vec<EdgeIdx>,
    /// Tiered floods only: per node, the tier it was first settled in.
    node_tier: Vec<u8>,
    /// Legacy-island floods only: nodes of the origin's own island, reached
    /// inside the origin zone through no gate with every outage lifted.
    origin_island: Vec<bool>,
}

/// Un-penalised travel along a settled state's best path.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RealCost {
    /// Objective value (what the search minimised).
    pub g: f64,
    pub seconds: f32,
    pub metres: f32,
    pub outdoor_m: f32,
    /// Fare gates crossed (tiered floods only; `0` otherwise).
    pub tier: u8,
    /// First fare gate crossed, or [`NO_GATE`].
    pub gate: EdgeIdx,
}

/// No fare gate crossed.
pub(crate) const NO_GATE: EdgeIdx = u32::MAX;
const UNSETTLED_TIER: u8 = u8::MAX;
/// Separates tiers in the heap key: every tier-0 state pops before any tier-1 state.
const TIER_KEY: f64 = 1e9;

impl RouteScratch {
    pub fn new() -> Self {
        Self::default()
    }

    /// `next`'s real travel = `from`'s plus one arc.
    #[inline(always)]
    fn carry_real(&mut self, from: usize, next: usize, arc: &HalfEdge, seconds: f32) {
        self.real_s[next] = self.real_s[from] + f64::from(seconds);
        self.real_m[next] = self.real_m[from] + f64::from(arc.len_m);
        self.outdoor_m[next] = self.outdoor_m[from] + if arc.flags & arc_flag::OUTDOOR != 0 { arc.len_m } else { 0.0 };
    }

    fn begin(&mut self, node_count: usize) {
        let states = node_count * 2;
        if self.stamp.len() != states {
            self.g = vec![0.0; states];
            self.parent = vec![NO_STATE; states];
            self.parent_arc = vec![0; states];
            self.stamp = vec![0; states];
            self.real_s = vec![0.0; states];
            self.real_m = vec![0.0; states];
            self.outdoor_m = vec![0.0; states];
            self.epoch = 0;
        }
        if self.epoch >= u32::MAX - 3 {
            self.stamp.fill(0);
            self.epoch = 0;
        }
        self.epoch += 2;
        self.heap.clear();
        self.settled.clear();
    }

    /// `(objective, real seconds, real metres)` of a state: what searches
    /// minimise, in that order.
    fn label(&self, state: State) -> (f64, f64, f64) {
        let i = state as usize;
        (self.g[i], self.real_s[i], self.real_m[i])
    }

    /// The settled state of `node` with the smallest [`label`](Self::label); on foot wins a full tie.
    fn best_state(&self, node: NodeIdx) -> Option<State> {
        let closed = self.epoch + 1;
        [node << 1, node << 1 | RIDING].into_iter().filter(|&state| self.stamp[state as usize] == closed).min_by(|&a, &b| {
            let (a, b) = (self.label(a), self.label(b));
            a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.total_cmp(&b.2))
        })
    }

    /// True when the last search settled `node` (its cost is final).
    pub(crate) fn is_settled(&self, node: NodeIdx) -> bool {
        self.best_state(node).is_some()
    }

    /// Final cost of a settled node in the last search's objective.
    #[cfg(test)]
    pub(crate) fn cost(&self, node: NodeIdx) -> Option<f64> {
        self.best_state(node).map(|state| self.g[state as usize])
    }

    /// Un-penalised travel to a settled node: the state the search ranks
    /// first (fewest gates, then cheapest objective).
    pub(crate) fn real(&self, node: NodeIdx) -> Option<RealCost> {
        let closed = self.epoch + 1;
        let tiered = !self.node_tier.is_empty();
        [node << 1, node << 1 | RIDING]
            .into_iter()
            .filter(|&state| self.stamp[state as usize] == closed)
            .map(|state| {
                let i = state as usize;
                let (tier, gate) = if tiered { (self.tier[i], self.gate[i]) } else { (0, NO_GATE) };
                RealCost { g: self.g[i], seconds: self.real_s[i] as f32, metres: self.real_m[i] as f32, outdoor_m: self.outdoor_m[i], tier, gate }
            })
            .min_by(|a, b| a.tier.cmp(&b.tier).then(a.g.total_cmp(&b.g)))
    }

    /// Settled nodes in settling order. An elevator stop reached both on
    /// foot and by car appears twice.
    pub(crate) fn settled(&self) -> impl Iterator<Item = NodeIdx> + '_ {
        self.settled.iter().map(|&state| state >> 1)
    }

    /// The last search's cheapest path from its start to `node`, as
    /// `(tail, arc)` with `arc` an index into the CSR that was searched.
    pub(crate) fn path_arcs(&self, node: NodeIdx) -> Vec<(NodeIdx, u32)> {
        let mut out = Vec::new();
        let Some(mut at) = self.best_state(node) else {
            return out;
        };
        while self.parent[at as usize] != NO_STATE {
            let parent = self.parent[at as usize];
            out.push((parent >> 1, self.parent_arc[at as usize]));
            at = parent;
        }
        out.reverse();
        out
    }

    /// Metres and seconds of the last search's cheapest path to `node`: the
    /// sums a [`Route`](super::Route) along it reports, added in the same order.
    pub(crate) fn summary(&self, node: NodeIdx) -> Option<RouteSummary> {
        let (_, duration_s, distance_m) = self.label(self.best_state(node)?);
        Some(RouteSummary { distance_m, duration_s })
    }
}

/// What a search may traverse and what it minimises.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SearchSpec {
    /// Minimise seconds (with congestion) rather than metres.
    pub time_weighted: bool,
    pub require_step_free: bool,
    /// Edges narrower than this are excluded; unknown widths pass.
    pub min_width_m: f32,
    /// Weight factor for outdoor edges (`1.0` = no preference).
    pub outdoor_factor: f32,
    /// Extra objective multiplier on stairs (`1.0` normally, `6.0` for `Profile::Assisted`).
    pub stairs_factor: f32,
    /// Objective scale on elevator boarding wait when not already riding (`1.0` normally, `0.7` for `Profile::Assisted`).
    pub elevator_wait_factor: f32,
    /// Mask bits that forbid an edge: `ANY_BLOCK` normally, `0` to ask
    /// "what if nothing were out of service".
    pub block_bits: u8,
    /// Heuristic horizontal & vertical rates (`h = h_xy * hypot(dx, dy) + h_z * |dz|`).
    /// Both zero turns A* into Dijkstra.
    pub h_xy: f64,
    pub h_z: f64,
    /// Never cross a fare gate (strict same-zone routing).
    pub forbid_gates: bool,
}

/// Whether `arc` may be traversed under `spec` and the mask's current state.
#[inline(always)]
pub(crate) fn admits(spec: &SearchSpec, zone_allowed: &[bool], mask_flags: u8, arc: &HalfEdge) -> bool {
    if spec.forbid_gates && arc.flags & arc_flag::FARE_GATE != 0 {
        return false;
    }
    passable(spec, mask_flags, arc) && zone_allowed[arc.zone as usize]
}

/// [`admits`] without the zone and gate rules.
#[inline(always)]
fn passable(spec: &SearchSpec, mask_flags: u8, arc: &HalfEdge) -> bool {
    if mask_flags & spec.block_bits != 0 {
        return false;
    }
    let one_way = arc.flags & arc_flag::ONEWAY_ANY;
    if one_way != 0 && (one_way == arc_flag::ONEWAY_CONTRA) != (mask_flags & edge_flag::FLIPPED != 0) {
        return false;
    }
    !(spec.require_step_free && arc.flags & arc_flag::STEP_FREE == 0) && arc.width_m >= spec.min_width_m
}

/// `(objective weight, real seconds)` of crossing `arc`.
#[inline(always)]
fn arc_weight(spec: &SearchSpec, mask: &GraphOverlayMask, arc: &HalfEdge, riding: bool) -> (f32, f32) {
    let mult = mask.edge_multiplier[arc.edge as usize];
    let seconds = arc.seconds(riding) * mult;
    let mut weight = if spec.time_weighted {
        let obj_s = if riding || arc.board_s == 0.0 { seconds } else { ((arc.time_s - arc.board_s) + arc.board_s * spec.elevator_wait_factor) * mult };
        let mut w = obj_s * arc.effort_factor;
        if arc.flags & arc_flag::STAIRS != 0 {
            w *= spec.stairs_factor;
        }
        w
    } else {
        arc.len_m
    };
    if arc.flags & arc_flag::OUTDOOR != 0 {
        weight *= spec.outdoor_factor;
    }
    (weight, seconds)
}

/// Fare-zone rules of a [`flood_tiers`] search.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TierRules {
    /// The zone the traveller starts in.
    pub origin_zone: ZoneIdx,
    /// The origin zone is the legacy catch-all `"paid"` zone, whose
    /// disconnected islands may be joined through the unpaid concourse.
    pub legacy_islands: bool,
}

/// `(tier, zone, first gate)` after crossing `arc` from a state in `tier`
/// and `zone` whose first gate so far is `gate`; `None` when the
/// [`flood_tiers`] rules forbid the crossing.
#[inline(always)]
fn tier_step(
    node_zone: &[ZoneIdx],
    rules: TierRules,
    origin_island: &[bool],
    arc: &HalfEdge,
    tier: u8,
    zone: ZoneIdx,
    gate: EdgeIdx,
) -> Option<(u8, ZoneIdx, EdgeIdx)> {
    if arc.flags & arc_flag::FARE_GATE != 0 {
        let beyond = node_zone[arc.node as usize];
        match tier {
            0 => Some((1, beyond, arc.edge)),
            // Only into a genuinely disconnected island: an outage inside the
            // origin's own island is never routed around through the concourse.
            1 if rules.legacy_islands
                && zone == UNPAID_ZONE
                && beyond == rules.origin_zone
                && !origin_island.get(arc.node as usize).copied().unwrap_or(false) =>
            {
                Some((2, beyond, gate))
            }
            _ => None,
        }
    } else {
        (arc.zone == zone).then_some((tier, zone, gate))
    }
}

/// After a [`flood_tiers`] search: arrive `share` of the way along `edge`,
/// entering it at the settled node `end` and heading for `other`.
///
/// `share == 0.0` crosses nothing and reads `end` as settled. Otherwise
/// the partial crossing obeys exactly what the flood would: the arc must be
/// [`passable`] (outages, step-free, width, one-way direction) and allowed
/// by the fare-zone rules from `end`'s state, an elevator ride pays its
/// boarding time unless already riding, and `prefer_indoor` weights the
/// outdoor objective.
#[allow(clippy::too_many_arguments)]
pub(crate) fn approach(
    csr: &Csr,
    node_zone: &[ZoneIdx],
    mask: &GraphOverlayMask,
    spec: &SearchSpec,
    rules: TierRules,
    scratch: &RouteScratch,
    end: NodeIdx,
    other: NodeIdx,
    edge: EdgeIdx,
    share: f32,
) -> Option<RealCost> {
    if share <= 0.0 {
        return scratch.real(end);
    }
    let arc = csr.out(end).iter().find(|arc| arc.edge == edge && arc.node == other)?;
    if !passable(spec, mask.edge_flags[edge as usize], arc) {
        return None;
    }
    let closed = scratch.epoch + 1;
    let multiplier = mask.edge_multiplier[edge as usize];
    let outdoor = arc.flags & arc_flag::OUTDOOR != 0;
    [end << 1, end << 1 | RIDING]
        .into_iter()
        .filter(|&state| scratch.stamp[state as usize] == closed)
        .filter_map(|state| {
            let i = state as usize;
            let (tier, _, gate) = tier_step(node_zone, rules, &scratch.origin_island, arc, scratch.tier[i], scratch.entry_zone[i], scratch.gate[i])?;
            let riding = state & RIDING != 0;
            let board = if riding {
                if arc.board_s > 0.0 {
                    INTERMEDIATE_ELEVATOR_DWELL_S.min(arc.board_s)
                } else {
                    0.0
                }
            } else {
                arc.board_s
            };
            let ride_s = (arc.time_s - arc.board_s) * share;
            let seconds = (ride_s + board) * multiplier;
            let mut weight = if spec.time_weighted {
                let obj_board = if riding { board } else { board * spec.elevator_wait_factor };
                let obj_s = (ride_s + obj_board) * multiplier;
                let mut w = obj_s * arc.effort_factor;
                if arc.flags & arc_flag::STAIRS != 0 {
                    w *= spec.stairs_factor;
                }
                w
            } else {
                arc.len_m * share
            };
            if outdoor {
                weight *= spec.outdoor_factor;
            }
            let metres = arc.len_m * share;
            Some(RealCost {
                g: scratch.g[i] + f64::from(weight),
                seconds: (scratch.real_s[i] + f64::from(seconds)) as f32,
                metres: (scratch.real_m[i] + f64::from(metres)) as f32,
                outdoor_m: scratch.outdoor_m[i] + if outdoor { metres } else { 0.0 },
                tier,
                gate,
            })
        })
        .min_by(|a, b| a.tier.cmp(&b.tier).then(a.g.total_cmp(&b.g)))
}

/// Marks the origin's island of a legacy paid zone: what it reaches inside
/// the zone through no gate, as if nothing were out of service (the
/// unblocked-island check `route.plan` makes).
fn mark_origin_island(csr: &Csr, mask: &GraphOverlayMask, spec: &SearchSpec, rules: TierRules, island: &mut Vec<bool>, nodes: usize, start: NodeIdx) {
    island.clear();
    if !rules.legacy_islands {
        return;
    }
    island.resize(nodes, false);
    let unblocked = SearchSpec { block_bits: 0, ..*spec };
    island[start as usize] = true;
    let mut stack = vec![start];
    while let Some(node) = stack.pop() {
        for arc in csr.out(node) {
            let next = arc.node as usize;
            if island[next]
                || arc.flags & arc_flag::FARE_GATE != 0
                || arc.zone != rules.origin_zone
                || !passable(&unblocked, mask.edge_flags[arc.edge as usize], arc)
            {
                continue;
            }
            island[next] = true;
            stack.push(arc.node);
        }
    }
}

/// One-to-all flood that never cuts through a fare zone.
///
/// Settles nodes lexicographically by `(gates crossed, cost)`, each node at
/// most once across tiers, so it costs one Dijkstra (`O(V log V)`):
///
/// - **Tier 0** stays in `origin_zone` and crosses no gate.
/// - **Tier 1** continues from the tier-0 gate frontier through exactly one
///   fare gate and then stays in the zone behind it.
/// - **Tier 2** exists only for `legacy_islands`: from the unpaid concourse
///   reached in tier 1, back through a gate into another island of the
///   origin zone. `unpaid → paid → unpaid` is never possible.
///
/// The gate's own `zone` is ignored; every other arc must lie in the zone
/// the traveller is in.
pub(crate) fn flood_tiers(
    csr: &Csr,
    node_zone: &[ZoneIdx],
    mask: &GraphOverlayMask,
    spec: &SearchSpec,
    rules: TierRules,
    scratch: &mut RouteScratch,
    start: NodeIdx,
) {
    let states = node_zone.len() * 2;
    scratch.begin(node_zone.len());
    if scratch.tier.len() != states {
        scratch.tier = vec![0; states];
        scratch.entry_zone = vec![0; states];
        scratch.gate = vec![NO_GATE; states];
    }
    scratch.node_tier.clear();
    scratch.node_tier.resize(node_zone.len(), UNSETTLED_TIER);
    mark_origin_island(csr, mask, spec, rules, &mut scratch.origin_island, node_zone.len(), start);
    let (open, closed) = (scratch.epoch, scratch.epoch + 1);

    let origin = (start << 1) as usize;
    scratch.g[origin] = 0.0;
    scratch.parent[origin] = NO_STATE;
    scratch.stamp[origin] = open;
    scratch.real_s[origin] = 0.0;
    scratch.real_m[origin] = 0.0;
    scratch.outdoor_m[origin] = 0.0;
    scratch.tier[origin] = 0;
    scratch.entry_zone[origin] = rules.origin_zone;
    scratch.gate[origin] = NO_GATE;
    scratch.heap.push(Open { key: 0.0, seconds: 0.0, metres: 0.0, state: origin as State });

    let ride_bit = if spec.time_weighted { arc_flag::RIDE } else { 0 };
    while let Some(Open { state, .. }) = scratch.heap.pop() {
        let at = state as usize;
        if scratch.stamp[at] == closed {
            continue;
        }
        let (node, riding) = (state >> 1, state & RIDING != 0);
        let tier = scratch.tier[at];
        let first = &mut scratch.node_tier[node as usize];
        if *first < tier {
            // Already reached crossing fewer gates. The state stays open and
            // never counts as settled.
            continue;
        }
        *first = tier;
        scratch.stamp[at] = closed;
        scratch.settled.push(state);
        let (g_here, zone) = (scratch.g[at], scratch.entry_zone[at]);
        for arc in csr.out(node) {
            if !passable(spec, mask.edge_flags[arc.edge as usize], arc) {
                continue;
            }
            let Some((next_tier, next_zone, gate)) = tier_step(node_zone, rules, &scratch.origin_island, arc, tier, zone, scratch.gate[at]) else {
                continue;
            };
            let next = (arc.node << 1 | State::from(arc.flags & ride_bit != 0)) as usize;
            if scratch.stamp[next] == closed || scratch.node_tier[arc.node as usize] < next_tier {
                continue;
            }
            let (weight, seconds) = arc_weight(spec, mask, arc, riding);
            let g_next = g_here + f64::from(weight);
            let better = scratch.stamp[next] != open || (next_tier, g_next) < (scratch.tier[next], scratch.g[next]);
            if better {
                scratch.stamp[next] = open;
                scratch.g[next] = g_next;
                scratch.parent[next] = state;
                scratch.tier[next] = next_tier;
                scratch.entry_zone[next] = next_zone;
                scratch.gate[next] = gate;
                scratch.carry_real(at, next, arc, seconds);
                scratch.heap.push(Open {
                    key: g_next + f64::from(next_tier) * TIER_KEY,
                    seconds: scratch.real_s[next],
                    metres: scratch.real_m[next],
                    state: next as State,
                });
            }
        }
    }
}

/// Runs the search from `start` until every node of `goals` (sorted, no
/// duplicates) is settled, and returns whether they all were. With no goal,
/// floods everything reachable and returns `false`. The heuristic measures
/// to the goals' bounding box, which is one point for one goal. Distance to
/// a box grows at most as fast as the distance walked, so the heuristic stays
/// consistent and each goal settles with its exact cost.
pub(crate) fn search(
    csr: &Csr,
    node_xyz: &[[f32; 3]],
    mask: &GraphOverlayMask,
    spec: &SearchSpec,
    scratch: &mut RouteScratch,
    start: NodeIdx,
    goals: &[NodeIdx],
) -> bool {
    debug_assert!(goals.windows(2).all(|w| w[0] < w[1]));
    scratch.begin(node_xyz.len());
    let (open, closed) = (scratch.epoch, scratch.epoch + 1);
    let zone_allowed = std::mem::take(&mut scratch.zone_allowed);

    let use_h = !goals.is_empty() && (spec.h_xy > 0.0 || spec.h_z > 0.0);
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for &goal in goals {
        let xyz = node_xyz[goal as usize];
        for axis in 0..3 {
            lo[axis] = lo[axis].min(f64::from(xyz[axis]));
            hi[axis] = hi[axis].max(f64::from(xyz[axis]));
        }
    }
    // Coordinates widen to f64 before subtracting: a difference of two f32
    // values is then exact, and the rates' 1e-6 shave only has to cover f64
    // rounding. Subtracting in f32 rounds by microns at 100 m, more than a
    // short edge's slack, and a closed state would keep a worse path.
    let heuristic = |node: NodeIdx| -> f64 {
        if !use_h {
            return 0.0;
        }
        let p = node_xyz[node as usize];
        let gap = |axis: usize| {
            let v = f64::from(p[axis]);
            v - v.clamp(lo[axis], hi[axis])
        };
        let (dx, dy, dz) = (gap(0), gap(1), gap(2).abs());
        (dx * dx + dy * dy).sqrt() * spec.h_xy + dz * spec.h_z
    };
    let mut unsettled = goals.len();

    // Every trip starts on foot.
    let origin: State = start << 1;
    scratch.g[origin as usize] = 0.0;
    scratch.parent[origin as usize] = NO_STATE;
    scratch.stamp[origin as usize] = open;
    scratch.real_s[origin as usize] = 0.0;
    scratch.real_m[origin as usize] = 0.0;
    scratch.outdoor_m[origin as usize] = 0.0;
    scratch.node_tier.clear();
    scratch.heap.push(Open { key: heuristic(start), seconds: 0.0, metres: 0.0, state: origin });

    // Every profile tracks the ride, even `Shortest`: its metres do not
    // depend on it, but the seconds that break its ties do.
    let ride_bit = arc_flag::RIDE;
    let mut found = false;
    while let Some(Open { state, .. }) = scratch.heap.pop() {
        if scratch.stamp[state as usize] == closed {
            continue;
        }
        scratch.stamp[state as usize] = closed;
        scratch.settled.push(state);
        let (node, riding) = (state >> 1, state & RIDING != 0);
        // A goal counts once, when its first state settles.
        if scratch.stamp[(state ^ RIDING) as usize] != closed && goals.binary_search(&node).is_ok() {
            unsettled -= 1;
            if unsettled == 0 {
                found = true;
                break;
            }
        }
        let g_here = scratch.g[state as usize];
        let first_arc = csr.offsets[node as usize];
        for (i, arc) in csr.out(node).iter().enumerate() {
            let next = (arc.node << 1 | State::from(arc.flags & ride_bit != 0)) as usize;
            if scratch.stamp[next] == closed || !admits(spec, &zone_allowed, mask.edge_flags[arc.edge as usize], arc) {
                continue;
            }
            let (weight, seconds) = arc_weight(spec, mask, arc, riding);
            let g_next = g_here + f64::from(weight);
            // Paths that tie on the objective are ranked by real seconds, then
            // real metres, so a flood and a goal-directed search settle on the
            // same path whatever order they explore in.
            let (_, s_here, m_here) = scratch.label(state);
            let label = (g_next, s_here + f64::from(seconds), m_here + f64::from(arc.len_m));
            if scratch.stamp[next] != open || label < scratch.label(next as State) {
                scratch.stamp[next] = open;
                scratch.g[next] = g_next;
                scratch.parent[next] = state;
                scratch.parent_arc[next] = first_arc + i as u32;
                scratch.carry_real(state as usize, next, arc, seconds);
                scratch.heap.push(Open {
                    key: g_next + heuristic(arc.node),
                    seconds: scratch.real_s[next],
                    metres: scratch.real_m[next],
                    state: next as State,
                });
            }
        }
    }

    scratch.zone_allowed = zone_allowed;
    found
}
