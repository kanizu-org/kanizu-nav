//! The walking graph as the HMM sees it.
//!
//! `knz-core`'s CSR is directed and tuned for A*; positioning needs an
//! undirected incidence list, each edge's horizontal length and climb, and
//! how a traveller can move along it: by walking, or only by riding.
//! Built once per package in `O(nodes + edges)`.
//!
//! Live state comes from the session's
//! [`GraphOverlayMask`](knz_core::routing::overlay::GraphOverlayMask): an
//! [`EdgeGate`] table caches, per overlay revision, which edges may be
//! entered in which direction, so closed connectors are never traversed and
//! flipped escalators run the right way.

use knz_core::package::levels::{GroupIdx, Levels};
use knz_core::routing::graph::{ConnectorKind, EdgeIdx, Graph, NodeIdx, NO_ASSET};
use knz_core::routing::overlay::GraphOverlayMask;

/// Horizontal walk per metre of rise on a typical station staircase (~32°).
pub const STAIR_RUN_PER_RISE: f32 = 1.6;
/// Height difference above which an edge changes storey.
pub const VERTICAL_DZ_M: f32 = 1.0;
/// Below this horizontal run a storey-changing edge cannot be walked by steps.
const MIN_CLIMB_RUN_M: f32 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    /// Same storey: walked.
    Flat,
    /// Changes storey and is walked: stairs, ramps.
    Climb,
    /// Changes storey without steps: elevators, escalators, short connectors.
    Ride,
}

impl Motion {
    pub fn vertical(self) -> bool {
        self != Self::Flat
    }

    pub fn walkable(self) -> bool {
        self != Self::Ride
    }
}

#[derive(Debug, Clone)]
pub struct Topology {
    adj_offsets: Vec<u32>,
    adj: Vec<(EdgeIdx, NodeIdx)>,
    pub(crate) hlen: Vec<f32>,
    /// Walking length: the horizontal run, except on stairs and escalators, whose
    /// graph geometry often compresses a flight to its landings — there it is at
    /// least what a real flight of that rise takes to walk.
    pub(crate) wlen: Vec<f32>,
    pub(crate) motion: Vec<Motion>,
    pub(crate) node_group: Vec<GroupIdx>,
    /// Smallest vertical gap between distinct storey groups in this package.
    pub(crate) min_storey_gap_m: f32,
}

impl Topology {
    pub fn build(graph: &Graph, levels: &Levels) -> Self {
        let n = graph.node_count();
        let mut degree = vec![0u32; n + 1];
        for e in graph.edges() {
            degree[e.from as usize + 1] += 1;
            if e.to != e.from {
                degree[e.to as usize + 1] += 1;
            }
        }
        for i in 0..n {
            degree[i + 1] += degree[i];
        }
        let mut cursor = degree.clone();
        let mut adj = vec![(0, 0); degree[n] as usize];
        let mut hlen = Vec::with_capacity(graph.edge_count());
        let mut wlen = Vec::with_capacity(graph.edge_count());
        let mut motion = Vec::with_capacity(graph.edge_count());
        for (i, e) in graph.edges().iter().enumerate() {
            let (a, b) = (graph.node_xyz(e.from), graph.node_xyz(e.to));
            let via = graph.edge_via_xyz(i as EdgeIdx);
            let run = if via.is_empty() {
                (b[0] - a[0]).hypot(b[1] - a[1])
            } else {
                let mut total = 0.0f32;
                let mut prev = a;
                for &pt in via {
                    total += (pt[0] - prev[0]).hypot(pt[1] - prev[1]);
                    prev = pt;
                }
                total + (b[0] - prev[0]).hypot(b[1] - prev[1])
            };
            let dz = (b[2] - a[2]).abs();
            hlen.push(run);
            let elevator = e.connector == Some(ConnectorKind::Elevator);
            let escalator = e.connector == Some(ConnectorKind::Escalator);
            let riding = elevator || escalator;
            let cross_storey = dz > VERTICAL_DZ_M || !levels.same_floor(graph.node_level(e.from), graph.node_level(e.to)) && dz > 0.3;
            let m = if elevator {
                Motion::Ride
            } else {
                match (cross_storey, riding || run < MIN_CLIMB_RUN_M) {
                    (false, _) => Motion::Flat,
                    (true, false) => Motion::Climb,
                    (true, true) => Motion::Ride,
                }
            };
            motion.push(m);
            wlen.push(if m == Motion::Climb || escalator { run.max(dz * STAIR_RUN_PER_RISE) } else { run });
            adj[cursor[e.from as usize] as usize] = (i as EdgeIdx, e.to);
            cursor[e.from as usize] += 1;
            if e.to != e.from {
                adj[cursor[e.to as usize] as usize] = (i as EdgeIdx, e.from);
                cursor[e.to as usize] += 1;
            }
        }
        let node_group: Vec<GroupIdx> = (0..n as NodeIdx).map(|node| levels.get(graph.node_level(node)).group).collect();
        let groups = levels.groups();
        let mut min_gap = f32::INFINITY;
        for i in 0..groups.len() {
            let zi = levels.get(groups[i].canonical_level).z_m as f32;
            for gj in &groups[i + 1..] {
                let zj = levels.get(gj.canonical_level).z_m as f32;
                let gap = (zi - zj).abs();
                if gap > 0.5 {
                    min_gap = min_gap.min(gap);
                }
            }
        }
        let min_storey_gap_m = if min_gap.is_finite() { min_gap } else { 5.0 };
        Self { adj_offsets: degree, adj, hlen, wlen, motion, node_group, min_storey_gap_m }
    }

    /// Edges incident to `node`, with the node at their other end.
    #[inline]
    pub fn incident(&self, node: NodeIdx) -> &[(EdgeIdx, NodeIdx)] {
        &self.adj[self.adj_offsets[node as usize] as usize..self.adj_offsets[node as usize + 1] as usize]
    }

    pub fn motion(&self, edge: EdgeIdx) -> Motion {
        self.motion[edge as usize]
    }
}

mod gate_bit {
    pub const FORWARD: u8 = 1;
    pub const BACKWARD: u8 = 1 << 1;
    pub const BLOCKED: u8 = 1 << 2;
}

/// Which way each edge may be entered under the current overlay.
#[derive(Debug, Clone, Default)]
pub struct EdgeGate {
    bits: Vec<u8>,
    revision: Option<u64>,
}

impl EdgeGate {
    /// Rebuilds the table when the mask has moved on. `O(edges)` per overlay change.
    pub fn sync(&mut self, graph: &Graph, mask: &GraphOverlayMask) -> bool {
        if self.revision == Some(mask.revision()) && self.bits.len() == graph.edge_count() {
            return false;
        }
        self.bits.clear();
        self.bits.extend(graph.edges().iter().map(|e| {
            let has_asset = e.asset != NO_ASSET;
            let blocked = has_asset && mask.is_blocked(e.asset);
            let flipped = e.reversible && has_asset && mask.is_flipped(e.asset);
            let (fwd, bwd) = match (e.one_way, flipped) {
                (false, _) => (true, true),
                (true, false) => (true, false),
                (true, true) => (false, true),
            };
            (u8::from(fwd) * gate_bit::FORWARD) | (u8::from(bwd) * gate_bit::BACKWARD) | (u8::from(blocked) * gate_bit::BLOCKED)
        }));
        self.revision = Some(mask.revision());
        true
    }

    /// May a traveller move along `edge` from its `from` end toward `to`
    /// (`forward`) or the other way? Says nothing about entering it.
    #[inline]
    pub fn direction_ok(&self, edge: EdgeIdx, forward: bool) -> bool {
        self.bits[edge as usize] & if forward { gate_bit::FORWARD } else { gate_bit::BACKWARD } != 0
    }

    /// May a traveller standing on `node` step onto `edge`?
    #[inline]
    pub fn can_enter(&self, graph: &Graph, edge: EdgeIdx, node: NodeIdx) -> bool {
        let bits = self.bits[edge as usize];
        bits & gate_bit::BLOCKED == 0 && self.direction_ok(edge, graph.edge(edge).from == node)
    }

    pub fn is_blocked(&self, edge: EdgeIdx) -> bool {
        self.bits[edge as usize] & gate_bit::BLOCKED != 0
    }
}

#[cfg(test)]
mod tests {
    use knz_core::package::{LoadedPackage, OpenOptions};
    use knz_core::testkit::{fake_glb, rfc3339, Fixture, GraphAuthor, ANCHOR, LEVEL_1F, LEVEL_2F, NOW_MS};
    use serde_json::json;

    use super::*;

    #[test]
    fn escalator_uses_stair_walking_length_while_lift_keeps_run() {
        let mut g = GraphAuthor::new();
        g.node(1, 0.0, 0.0, LEVEL_1F, "escalator");
        g.node(2, 0.3, 0.0, LEVEL_2F, "escalator");
        g.node(3, 5.0, 0.0, LEVEL_1F, "elevator");
        g.node(4, 5.0, 0.0, LEVEL_2F, "elevator");
        let esc_id = g.edge(1, 2, json!({ "connector": "escalator", "one_way": true })) as u32;
        let lift_id = g.edge(3, 4, json!({ "connector": "elevator", "step_free": true })) as u32;

        let fixture = Fixture {
            manifest: json!({
                "schema_version": "1.1",
                "station_id": "topo-wlen-test",
                "name": { "ja": "模擬", "en": "Synthetic" },
                "generated_at": rfc3339(NOW_MS),
                "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
                "frame": "station-local-tp",
                "floors": [
                    { "level_id": LEVEL_1F.0, "ordinal": 0, "short_name": "1F", "name": { "ja": "1F", "en": "1F" }, "z_m": LEVEL_1F.1, "glb_path": "3d/0.glb" },
                    { "level_id": LEVEL_2F.0, "ordinal": 1, "short_name": "2F", "name": { "ja": "2F", "en": "2F" }, "z_m": LEVEL_2F.1, "glb_path": "3d/1.glb" }
                ],
                "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
                "credits": ["Synthetic topology test"],
            }),
            graph: g.graph("1.1"),
            pois: json!({ "schema_version": "1.1", "pois": [] }),
            blobs: vec![("3d/0.glb".into(), fake_glb(64, 0)), ("3d/1.glb".into(), fake_glb(64, 1))],
            texts: Vec::new(),
            align_store: true,
            write_checksums: true,
            write_content_hash: true,
        };
        let pkg = LoadedPackage::from_bytes(fixture.build().into(), &OpenOptions::default()).unwrap();
        let topo = Topology::build(pkg.graph(), pkg.levels());
        let esc_idx = pkg.graph().edge_index(esc_id).unwrap() as usize;
        let lift_idx = pkg.graph().edge_index(lift_id).unwrap() as usize;
        let dz = (LEVEL_2F.1 - LEVEL_1F.1).abs() as f32;

        assert_eq!(topo.motion[esc_idx], Motion::Ride);
        assert!((topo.wlen[esc_idx] - dz * STAIR_RUN_PER_RISE).abs() < 1e-3, "got {}", topo.wlen[esc_idx]);
        assert_eq!(topo.motion[lift_idx], Motion::Ride);
        assert!((topo.wlen[lift_idx] - topo.hlen[lift_idx]).abs() < 1e-6, "got {}", topo.wlen[lift_idx]);
    }
}
