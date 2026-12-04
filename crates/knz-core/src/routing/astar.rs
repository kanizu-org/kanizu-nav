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

use super::graph::{arc_flag, Csr, HalfEdge, NodeIdx};
use super::overlay::{edge_flag, GraphOverlayMask};

/// A search state: `node << 1 | riding`.
type State = u32;
const NO_STATE: State = u32::MAX;
const RIDING: State = 1;

#[derive(Debug, Clone, Copy)]
struct Open {
    key: f64,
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
    /// Reversed so `BinaryHeap` pops the smallest key; equal keys pop the
    /// smallest state, which makes every search fully deterministic.
    fn cmp(&self, other: &Self) -> Ordering {
        other.key.total_cmp(&self.key).then_with(|| other.state.cmp(&self.state))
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
}

impl RouteScratch {
    pub fn new() -> Self {
        Self::default()
    }

    fn begin(&mut self, node_count: usize) {
        let states = node_count * 2;
        if self.stamp.len() != states {
            self.g = vec![0.0; states];
            self.parent = vec![NO_STATE; states];
            self.parent_arc = vec![0; states];
            self.stamp = vec![0; states];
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

    /// The cheaper settled state of `node`; on foot wins a tie.
    fn best_state(&self, node: NodeIdx) -> Option<State> {
        let closed = self.epoch + 1;
        [node << 1, node << 1 | RIDING]
            .into_iter()
            .filter(|&state| self.stamp[state as usize] == closed)
            .min_by(|&a, &b| self.g[a as usize].total_cmp(&self.g[b as usize]))
    }

    /// True when the last search settled `node` (its cost is final).
    pub(crate) fn is_settled(&self, node: NodeIdx) -> bool {
        self.best_state(node).is_some()
    }

    /// Final cost of a settled node in the last search's objective.
    pub(crate) fn cost(&self, node: NodeIdx) -> Option<f64> {
        self.best_state(node).map(|state| self.g[state as usize])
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
    /// Mask bits that forbid an edge: `ANY_BLOCK` normally, `0` to ask
    /// "what if nothing were out of service".
    pub block_bits: u8,
    /// Heuristic metres → objective units. Zero turns A* into Dijkstra.
    pub h_scale: f64,
}

/// Whether `arc` may be traversed under `spec` and the mask's current state.
#[inline(always)]
pub(crate) fn admits(spec: &SearchSpec, zone_allowed: &[bool], mask_flags: u8, arc: &HalfEdge) -> bool {
    if mask_flags & spec.block_bits != 0 {
        return false;
    }
    let one_way = arc.flags & arc_flag::ONEWAY_ANY;
    if one_way != 0 && (one_way == arc_flag::ONEWAY_CONTRA) != (mask_flags & edge_flag::FLIPPED != 0) {
        return false;
    }
    if spec.require_step_free && arc.flags & arc_flag::STEP_FREE == 0 {
        return false;
    }
    arc.width_m >= spec.min_width_m && zone_allowed[arc.zone as usize]
}

/// Runs the search from `start`. Returns whether `goal` was settled; with no
/// goal, floods everything reachable and returns `false`.
pub(crate) fn search(
    csr: &Csr,
    node_xyz: &[[f32; 3]],
    mask: &GraphOverlayMask,
    spec: &SearchSpec,
    scratch: &mut RouteScratch,
    start: NodeIdx,
    goal: Option<NodeIdx>,
) -> bool {
    scratch.begin(node_xyz.len());
    let (open, closed) = (scratch.epoch, scratch.epoch + 1);
    let zone_allowed = std::mem::take(&mut scratch.zone_allowed);

    let goal_xyz = goal.map(|g| node_xyz[g as usize]);
    let heuristic = |node: NodeIdx| -> f64 {
        match goal_xyz {
            Some(target) if spec.h_scale > 0.0 => {
                let p = node_xyz[node as usize];
                let (dx, dy, dz) = (f64::from(p[0] - target[0]), f64::from(p[1] - target[1]), f64::from(p[2] - target[2]));
                (dx * dx + dy * dy + dz * dz).sqrt() * spec.h_scale
            }
            _ => 0.0,
        }
    };

    // Every trip starts on foot.
    let origin: State = start << 1;
    scratch.g[origin as usize] = 0.0;
    scratch.parent[origin as usize] = NO_STATE;
    scratch.stamp[origin as usize] = open;
    scratch.heap.push(Open { key: heuristic(start), state: origin });

    // Metres do not depend on how an arc was reached: one state per node.
    let ride_bit = if spec.time_weighted { arc_flag::RIDE } else { 0 };
    let mut found = false;
    while let Some(Open { state, .. }) = scratch.heap.pop() {
        if scratch.stamp[state as usize] == closed {
            continue;
        }
        scratch.stamp[state as usize] = closed;
        scratch.settled.push(state);
        let (node, riding) = (state >> 1, state & RIDING != 0);
        if goal == Some(node) {
            found = true;
            break;
        }
        let g_here = scratch.g[state as usize];
        let first_arc = csr.offsets[node as usize];
        for (i, arc) in csr.out(node).iter().enumerate() {
            let next = (arc.node << 1 | State::from(arc.flags & ride_bit != 0)) as usize;
            if scratch.stamp[next] == closed || !admits(spec, &zone_allowed, mask.edge_flags[arc.edge as usize], arc) {
                continue;
            }
            let mut weight = if spec.time_weighted { arc.seconds(riding) * mask.edge_multiplier[arc.edge as usize] } else { arc.len_m };
            if arc.flags & arc_flag::OUTDOOR != 0 {
                weight *= spec.outdoor_factor;
            }
            let g_next = g_here + f64::from(weight);
            if scratch.stamp[next] != open || g_next < scratch.g[next] {
                scratch.stamp[next] = open;
                scratch.g[next] = g_next;
                scratch.parent[next] = state;
                scratch.parent_arc[next] = first_arc + i as u32;
                scratch.heap.push(Open { key: g_next + heuristic(arc.node), state: next as State });
            }
        }
    }

    scratch.zone_allowed = zone_allowed;
    found
}
