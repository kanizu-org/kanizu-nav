//! Nearest-node snapping on a uniform grid per floor.
//!
//! A tap, a search result or a position fix arrives as `(x, y, level)`; the
//! router needs a graph node. One grid per floor group keeps that a handful
//! of cell probes instead of a scan over every node.

use serde::Serialize;

use super::graph::{Graph, NodeIdx};
use crate::package::levels::{GroupIdx, LevelIdx, Levels};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LevelScope {
    /// Any level rendered from the same floor GLB — what "this floor" means
    /// to a traveller in a multi-building hub.
    #[default]
    Floor,
    /// Only the exact IMDF level.
    Exact,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Snap {
    pub node: NodeIdx,
    /// Horizontal distance from the query point.
    pub distance_m: f32,
}

/// Upper bound on the cells of one floor's grid. Node count does not bound
/// the extent: two nodes a continent apart would otherwise ask for billions
/// of 64 m cells.
const MAX_GRID_CELLS: f64 = 65_536.0;

#[derive(Debug, Clone, Default)]
struct Grid {
    min: [f32; 2],
    cell_m: f32,
    cols: usize,
    rows: usize,
    offsets: Vec<u32>,
    nodes: Vec<NodeIdx>,
}

impl Grid {
    fn build(graph: &Graph, members: &[NodeIdx]) -> Self {
        if members.is_empty() {
            return Self::default();
        }
        let (mut min, mut max) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        for &node in members {
            let p = graph.node_xyz(node);
            for axis in 0..2 {
                min[axis] = min[axis].min(p[axis]);
                max[axis] = max[axis].max(p[axis]);
            }
        }
        // f64, so neither the extent nor its area can overflow.
        let extent = |axis: usize| (f64::from(max[axis]) - f64::from(min[axis])).max(1.0);
        let (width, height) = (extent(0), extent(1));
        let area = width * height;
        // About two nodes per occupied cell on average.
        let dense = (area * 2.0 / members.len() as f64).sqrt().clamp(2.0, 64.0);
        // `(w/c + 1)(h/c + 1) = wh/c² + (w + h)/c + 1`: holding the first two
        // terms to a quarter of the budget each keeps the product under it,
        // including for a floor that is one long line.
        let cell_m = dense.max(2.0 * (area / MAX_GRID_CELLS).sqrt()).max(4.0 * (width + height) / MAX_GRID_CELLS) as f32;
        let cols = (width / f64::from(cell_m)) as usize + 1;
        let rows = (height / f64::from(cell_m)) as usize + 1;
        let cells = cols.checked_mul(rows).filter(|&cells| cells as f64 <= MAX_GRID_CELLS).expect("cell size bounds the grid");

        let mut grid = Self { min, cell_m, cols, rows, offsets: vec![0; cells + 1], nodes: vec![0; members.len()] };
        let cell_of = |grid: &Self, node: NodeIdx| {
            let p = graph.node_xyz(node);
            let (cx, cy) = grid.cell(p[0], p[1]);
            cy * grid.cols + cx
        };
        for &node in members {
            let cell = cell_of(&grid, node);
            grid.offsets[cell + 1] += 1;
        }
        for i in 0..cells {
            grid.offsets[i + 1] += grid.offsets[i];
        }
        let mut cursor = grid.offsets.clone();
        for &node in members {
            let cell = cell_of(&grid, node);
            grid.nodes[cursor[cell] as usize] = node;
            cursor[cell] += 1;
        }
        grid
    }

    /// Cell containing `(x, y)`, clamped to the grid.
    fn cell(&self, x: f32, y: f32) -> (usize, usize) {
        let clamp = |v: f32, n: usize| ((v / self.cell_m).floor().max(0.0) as usize).min(n - 1);
        (clamp(x - self.min[0], self.cols), clamp(y - self.min[1], self.rows))
    }

    fn nearest(&self, graph: &Graph, x: f32, y: f32, max_distance_m: f32, accept: impl Fn(NodeIdx) -> bool) -> Option<Snap> {
        if self.nodes.is_empty() {
            return None;
        }
        let (cx, cy) = self.cell(x, y);
        let mut best: Option<Snap> = None;
        let max_ring = self.cols.max(self.rows);
        for ring in 0..=max_ring {
            // Every cell in ring `r` is at least `(r - 1) · cell` away, even
            // for a query outside the grid (clamping is a projection).
            let ring_floor = (ring as f32 - 1.0).max(0.0) * self.cell_m;
            if ring_floor > max_distance_m || best.is_some_and(|b| b.distance_m <= ring_floor) {
                break;
            }
            let (x0, x1) = (cx.saturating_sub(ring), (cx + ring).min(self.cols - 1));
            let (y0, y1) = (cy.saturating_sub(ring), (cy + ring).min(self.rows - 1));
            for gy in y0..=y1 {
                for gx in x0..=x1 {
                    let on_ring = gx.abs_diff(cx) == ring || gy.abs_diff(cy) == ring;
                    if !on_ring {
                        continue;
                    }
                    let cell = gy * self.cols + gx;
                    for &node in &self.nodes[self.offsets[cell] as usize..self.offsets[cell + 1] as usize] {
                        if !accept(node) {
                            continue;
                        }
                        let p = graph.node_xyz(node);
                        let distance_m = (p[0] - x).hypot(p[1] - y);
                        let better = match best {
                            None => true,
                            Some(b) => distance_m < b.distance_m || (distance_m == b.distance_m && node < b.node),
                        };
                        if better && distance_m <= max_distance_m {
                            best = Some(Snap { node, distance_m });
                        }
                    }
                }
            }
        }
        best
    }
}

#[derive(Debug, Clone, Default)]
pub struct SpatialIndex {
    grids: Vec<Grid>,
}

impl SpatialIndex {
    pub(crate) fn build(graph: &Graph, levels: &Levels) -> Self {
        let mut members: Vec<Vec<NodeIdx>> = vec![Vec::new(); levels.groups().len()];
        for node in 0..graph.node_count() as NodeIdx {
            let group: GroupIdx = levels.get(graph.node_level(node)).group;
            members[group as usize].push(node);
        }
        Self { grids: members.iter().map(|m| Grid::build(graph, m)).collect() }
    }

    /// Nearest graph node to `xy` metres in the package frame on `level`,
    /// no farther than `max_distance_m`. Ties go to the lower node index.
    pub fn nearest(&self, graph: &Graph, levels: &Levels, xy: (f32, f32), level: LevelIdx, scope: LevelScope, max_distance_m: f32) -> Option<Snap> {
        let (x, y) = xy;
        let grid = self.grids.get(levels.get(level).group as usize)?;
        grid.nearest(graph, x, y, max_distance_m, |node| scope == LevelScope::Floor || graph.node_level(node) == level)
    }
}
