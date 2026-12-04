//! A* over the CSR graph with a reusable, epoch-stamped scratch buffer.
//!
//! One function serves every search the router runs: goal-directed A*,
//! one-to-all floods (no goal, zero heuristic) and backward reachability
//! (the reverse CSR). Each relaxation reads one [`HalfEdge`], one mask byte
//! and one mask float — no hashing, no allocation.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use super::graph::{arc_flag, Csr, HalfEdge, NodeIdx};
use super::overlay::{edge_flag, GraphOverlayMask};

const NO_NODE: u32 = u32::MAX;

#[derive(Debug, Clone, Copy)]
struct Open {
    key: f64,
    node: NodeIdx,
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
    /// smallest node index, which makes every search fully deterministic.
    fn cmp(&self, other: &Self) -> Ordering {
        other.key.total_cmp(&self.key).then_with(|| other.node.cmp(&self.node))
    }
}

/// Per-search working memory. Allocated once, reused for every query.
///
/// Node state is validated by an epoch stamp, so starting a search costs
/// `O(1)` instead of clearing `O(nodes)` arrays.
#[derive(Debug, Default)]
pub struct RouteScratch {
    g: Vec<f64>,
    parent: Vec<NodeIdx>,
    parent_arc: Vec<u32>,
    /// `epoch` = open, `epoch + 1` = closed, anything else = untouched.
    stamp: Vec<u32>,
    epoch: u32,
    heap: BinaryHeap<Open>,
    /// Nodes in the order they were settled.
    settled: Vec<NodeIdx>,
    pub(crate) zone_allowed: Vec<bool>,
}

impl RouteScratch {
    pub fn new() -> Self {
        Self::default()
    }

    fn begin(&mut self, node_count: usize) {
        if self.stamp.len() != node_count {
            self.g = vec![0.0; node_count];
            self.parent = vec![NO_NODE; node_count];
            self.parent_arc = vec![0; node_count];
            self.stamp = vec![0; node_count];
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

    /// True when the last search settled `node` (its cost is final).
    pub(crate) fn is_settled(&self, node: NodeIdx) -> bool {
        self.stamp[node as usize] == self.epoch + 1
    }

    /// Final cost of a settled node in the last search's objective.
    pub(crate) fn cost(&self, node: NodeIdx) -> Option<f64> {
        self.is_settled(node).then(|| self.g[node as usize])
    }

    pub(crate) fn settled(&self) -> &[NodeIdx] {
        &self.settled
    }

    /// Arcs of the last search's tree from its start to `node`, as indices
    /// into the CSR that was searched.
    pub(crate) fn path_arcs(&self, node: NodeIdx) -> Vec<(NodeIdx, u32)> {
        let mut out = Vec::new();
        let mut at = node;
        while self.parent[at as usize] != NO_NODE {
            let parent = self.parent[at as usize];
            out.push((parent, self.parent_arc[at as usize]));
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

    scratch.g[start as usize] = 0.0;
    scratch.parent[start as usize] = NO_NODE;
    scratch.stamp[start as usize] = open;
    scratch.heap.push(Open { key: heuristic(start), node: start });

    let mut found = false;
    while let Some(Open { node, .. }) = scratch.heap.pop() {
        if scratch.stamp[node as usize] == closed {
            continue;
        }
        scratch.stamp[node as usize] = closed;
        scratch.settled.push(node);
        if goal == Some(node) {
            found = true;
            break;
        }
        let g_here = scratch.g[node as usize];
        let first_arc = csr.offsets[node as usize];
        for (i, arc) in csr.out(node).iter().enumerate() {
            let next = arc.node as usize;
            if scratch.stamp[next] == closed || !admits(spec, &zone_allowed, mask.edge_flags[arc.edge as usize], arc) {
                continue;
            }
            let mut weight = if spec.time_weighted { arc.time_s * mask.edge_multiplier[arc.edge as usize] } else { arc.len_m };
            if arc.flags & arc_flag::OUTDOOR != 0 {
                weight *= spec.outdoor_factor;
            }
            let g_next = g_here + f64::from(weight);
            if scratch.stamp[next] != open || g_next < scratch.g[next] {
                scratch.stamp[next] = open;
                scratch.g[next] = g_next;
                scratch.parent[next] = node;
                scratch.parent_arc[next] = first_arc + i as u32;
                scratch.heap.push(Open { key: g_next + heuristic(arc.node), node: arc.node });
            }
        }
    }

    scratch.zone_allowed = zone_allowed;
    found
}
