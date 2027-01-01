//! Compact CSR walking graph, built once at package load.
//!
//! `network/graph.json` uses sparse external node ids and string identifiers
//! everywhere. Loading resolves all of that into dense indices so the search
//! loop touches only flat arrays: no hashing, no string compares, no
//! allocation per expanded node.

use std::borrow::Cow;
use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::error::PackageError;
use crate::geo::EnuProjector;
use crate::package::l10n::CompactL10n;
use crate::package::levels::{LevelIdx, Levels};
use crate::package::manifest::{json_error, RawL10n, SchemaVersion};

pub type NodeIdx = u32;
pub type EdgeIdx = u32;
pub type AssetIdx = u32;
pub type ZoneIdx = u16;

pub const NO_ASSET: AssetIdx = u32::MAX;
/// Zone 0 is the unpaid concourse.
pub const UNPAID_ZONE: ZoneIdx = 0;
/// Zone name for v1.0 edges that only carry `paid_zone: true`.
pub const LEGACY_PAID_ZONE: &str = "paid";
/// Door-cycle dwell time (seconds) paid per intermediate stopping floor passed
/// during a continuous multi-floor elevator ride (instead of a full boarding wait).
pub const INTERMEDIATE_ELEVATOR_DWELL_S: f32 = 6.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorKind {
    Stairs,
    Escalator,
    Elevator,
    Ramp,
    MovingWalkway,
    /// A connector kind this reader predates. Routed on its `step_free` flag.
    Other,
}

impl ConnectorKind {
    fn parse(raw: &str) -> Self {
        match raw {
            "stairs" => Self::Stairs,
            "escalator" => Self::Escalator,
            "elevator" => Self::Elevator,
            "ramp" => Self::Ramp,
            "moving_walkway" => Self::MovingWalkway,
            _ => Self::Other,
        }
    }

    /// Stairs and escalators have steps whatever the package claims about them.
    pub fn has_steps(self) -> bool {
        matches!(self, Self::Stairs | Self::Escalator)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Walk,
    Landing,
    Gate,
    Elevator,
    Entrance,
    Platform,
}

impl NodeKind {
    fn parse(raw: Option<&str>) -> Self {
        match raw {
            Some("landing") => Self::Landing,
            Some("gate") => Self::Gate,
            Some("elevator") => Self::Elevator,
            Some("entrance") => Self::Entrance,
            Some("platform") => Self::Platform,
            _ => Self::Walk,
        }
    }
}

/// Seconds-per-metre and fixed delays behind the `Fastest` objective.
///
/// `Fastest` must not be a relabelled `Shortest`: vertical connectors and
/// fare gates cost real time that distance does not show.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct TimeModel {
    pub walk_mps: f32,
    pub stairs_mps: f32,
    pub escalator_mps: f32,
    pub escalator_boarding_s: f32,
    /// Vertical car speed, applied to the edge's `cost_m`.
    pub elevator_mps: f32,
    /// Call, wait and door time, charged once per continuous ride however
    /// many stops the car passes.
    pub elevator_overhead_s: f32,
    pub ramp_mps: f32,
    pub moving_walkway_mps: f32,
    /// Transfer penalty for passing a fare gate.
    pub fare_gate_s: f32,
}

impl Default for TimeModel {
    fn default() -> Self {
        Self {
            walk_mps: 1.25,
            stairs_mps: 0.65,
            escalator_mps: 0.5,
            escalator_boarding_s: 3.0,
            elevator_mps: 1.0,
            elevator_overhead_s: 30.0,
            ramp_mps: 1.0,
            moving_walkway_mps: 1.9,
            fare_gate_s: 5.0,
        }
    }
}

impl TimeModel {
    pub fn edge_seconds(&self, cost_m: f32, connector: Option<ConnectorKind>, fare_gate: bool) -> f32 {
        let travel = match connector {
            None | Some(ConnectorKind::Other) => cost_m / self.walk_mps,
            Some(ConnectorKind::Stairs) => cost_m / self.stairs_mps,
            Some(ConnectorKind::Escalator) => cost_m / self.escalator_mps + self.escalator_boarding_s,
            Some(ConnectorKind::Elevator) => cost_m / self.elevator_mps + self.elevator_overhead_s,
            Some(ConnectorKind::Ramp) => cost_m / self.ramp_mps,
            Some(ConnectorKind::MovingWalkway) => cost_m / self.moving_walkway_mps,
        };
        travel + if fare_gate { self.fare_gate_s } else { 0.0 }
    }

    /// The share of [`edge_seconds`](Self::edge_seconds) spent waiting to
    /// board, which a hop that continues a ride does not pay again.
    pub fn boarding_seconds(&self, connector: Option<ConnectorKind>) -> f32 {
        match connector {
            Some(ConnectorKind::Elevator) => self.elevator_overhead_s,
            _ => 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DoorSide {
    Front,
    Rear,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct DoorHint {
    pub entry: Option<DoorSide>,
    pub exit: Option<DoorSide>,
}

/// One authored (undirected or one-way) edge.
#[derive(Debug, Clone)]
pub struct Edge {
    /// External `edges[].id`.
    pub id: u32,
    pub from: NodeIdx,
    pub to: NodeIdx,
    pub cost_m: f32,
    /// Seconds to cross the edge on its own, boarding included.
    pub time_s: f32,
    /// The part of `time_s` that is waiting to board. A hop that continues
    /// an elevator ride waives boarding and pays only [`INTERMEDIATE_ELEVATOR_DWELL_S`]
    /// (capped at `boarding_s`).
    pub boarding_s: f32,
    /// 3D polyline length through `via`, in the package frame.
    pub geom_len_m: f32,
    /// Passable on wheels. Never true for stairs or escalators.
    pub step_free: bool,
    pub one_way: bool,
    /// One-way edge whose direction an overlay may flip.
    pub reversible: bool,
    pub fare_gate: bool,
    pub outdoor: bool,
    pub ic_only: bool,
    pub connector: Option<ConnectorKind>,
    pub zone: ZoneIdx,
    pub asset: AssetIdx,
    pub width_m: Option<f32>,
    pub unit_id: Option<Box<str>>,
    pub key: Option<Box<str>>,
    pub name: Option<CompactL10n>,
    pub door_hint: Option<DoorHint>,
    /// Outward bearing on leaving the edge at `from` when walked `to → from`,
    /// compass degrees clockwise from north in `[0, 360)` (schema 1.4, optional).
    pub start_bearing_deg: Option<f32>,
    /// Outward bearing on leaving the edge at `to` when walked `from → to`,
    /// compass degrees clockwise from north in `[0, 360)` (schema 1.4, optional).
    pub end_bearing_deg: Option<f32>,
    via_start: u32,
    via_len: u32,
}

/// A physical thing an outage can take out: one elevator shaft, one
/// escalator, one staircase, one fare gate.
#[derive(Debug, Clone, Serialize)]
pub struct Asset {
    /// Canonical id. `asset_id` when authored; a stable fallback otherwise.
    pub key: Box<str>,
    pub connector: Option<ConnectorKind>,
    pub fare_gate: bool,
    /// Lowest and highest level the asset touches.
    pub level_lo: LevelIdx,
    pub level_hi: LevelIdx,
    /// True when `key` came from an authored `asset_id` / `connector_id`.
    pub authored: bool,
    /// True when the package gives the asset no identity at all and `key` is
    /// the derived `edge:<id>`. A session can still block it; a server
    /// overlay has no id to name it by.
    pub anonymous: bool,
}

/// Connectors and fare gates a server overlay cannot address.
///
/// Their edges carry no `asset_id`, `connector_id`, `stair_assembly_id`,
/// `unit_id` or `key` — of their own or through the elevator shaft they
/// belong to — so the only handle on them is a derived `edge:<id>` key that
/// changes whenever the package is rebuilt. An outage on one of them reaches
/// the router only through a traveller's one-tap report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct AnonymousConnectors {
    /// Connector and fare-gate edges without an identity.
    pub edges: usize,
    /// How many of `edges` are elevators: the ones `StepFree` depends on.
    pub elevator_edges: usize,
    /// Assets those edges form.
    pub assets: usize,
}

pub(crate) mod arc_flag {
    pub const STEP_FREE: u16 = 1;
    pub const OUTDOOR: u16 = 1 << 1;
    /// Walks the edge `to → from`.
    pub const REVERSED: u16 = 1 << 2;
    /// One-way edge in its authored direction: usable unless flipped.
    pub const ONEWAY_FORWARD: u16 = 1 << 3;
    /// Reversible one-way edge against its authored direction: usable only when flipped.
    pub const ONEWAY_CONTRA: u16 = 1 << 4;
    pub const ONEWAY_ANY: u16 = ONEWAY_FORWARD | ONEWAY_CONTRA;
    /// An elevator arc into a stop that belongs to this elevator alone: the
    /// traveller is still in the car there, and leaving by elevator again
    /// continues the same ride.
    pub const RIDE: u16 = 1 << 5;
    /// Crosses a fare gate: leaves one fare zone for another.
    pub const FARE_GATE: u16 = 1 << 6;
    /// Stairs connector (`ConnectorKind::Stairs`).
    pub const STAIRS: u16 = 1 << 7;
}

/// MLIT 2026 empirical perceived-effort multiplier for a directed traversal
/// with vertical rise `dz = z_to - z_from` (metres).
///
/// Applied to the time-weighted routing objective only; wall-clock travel
/// durations (`time_s`, `Route::duration_s`, `RouteHop::duration_s`,
/// `PoiWalk::walk_s`) always report honest physical seconds.
pub(crate) fn effort_multiplier(connector: Option<ConnectorKind>, dz: f32) -> f32 {
    match connector {
        Some(ConnectorKind::Stairs) if dz > 0.1 => 1.32,
        Some(ConnectorKind::Stairs) => 1.22,
        Some(ConnectorKind::Escalator) => 0.71,
        Some(ConnectorKind::Ramp) if dz > 0.1 => 1.10,
        _ => 1.0,
    }
}

/// Directed half-edge: everything the relaxation step reads, in 32 bytes.
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub(crate) struct HalfEdge {
    /// Head node in the forward CSR, tail node in the reverse CSR.
    pub node: NodeIdx,
    pub edge: EdgeIdx,
    pub len_m: f32,
    pub time_s: f32,
    /// Share of `time_s` waived when the arc continues a ride.
    pub board_s: f32,
    /// MLIT 2026 perceived-effort multiplier applied to the search objective.
    pub effort_factor: f32,
    /// `+inf` when the package does not state a width.
    pub width_m: f32,
    pub zone: ZoneIdx,
    pub flags: u16,
}

impl HalfEdge {
    /// Seconds to cross, before congestion. `riding` says the traveller
    /// reached the tail inside this elevator's car: a continuing elevator
    /// segment waives the boarding wait and pays only the intermediate-stop
    /// door-cycle dwell (`INTERMEDIATE_ELEVATOR_DWELL_S`, capped at `board_s`).
    #[inline(always)]
    pub fn seconds(&self, riding: bool) -> f32 {
        if riding && self.board_s > 0.0 {
            (self.time_s - self.board_s) + INTERMEDIATE_ELEVATOR_DWELL_S.min(self.board_s)
        } else {
            self.time_s
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Csr {
    pub offsets: Vec<u32>,
    pub arcs: Vec<HalfEdge>,
}

impl Csr {
    #[inline]
    pub fn out(&self, node: NodeIdx) -> &[HalfEdge] {
        &self.arcs[self.offsets[node as usize] as usize..self.offsets[node as usize + 1] as usize]
    }

    /// `arcs` as `(tail, half_edge)` pairs; the result is grouped by tail in input order.
    fn build(node_count: usize, arcs: &[(NodeIdx, HalfEdge)]) -> Self {
        let mut offsets = vec![0u32; node_count + 1];
        for (tail, _) in arcs {
            offsets[*tail as usize + 1] += 1;
        }
        for i in 0..node_count {
            offsets[i + 1] += offsets[i];
        }
        let mut cursor = offsets.clone();
        let mut out =
            vec![HalfEdge { node: 0, edge: 0, len_m: 0.0, time_s: 0.0, board_s: 0.0, effort_factor: 1.0, width_m: 0.0, zone: 0, flags: 0 }; arcs.len()];
        for (tail, arc) in arcs {
            out[cursor[*tail as usize] as usize] = *arc;
            cursor[*tail as usize] += 1;
        }
        Self { offsets, arcs: out }
    }
}

#[derive(Debug, Clone)]
pub struct Graph {
    node_ids: Vec<u32>,
    /// `(external id, dense index)`, sorted by id.
    node_lookup: Vec<(u32, NodeIdx)>,
    pub(crate) node_xyz: Vec<[f32; 3]>,
    node_lon_lat: Vec<[f64; 2]>,
    node_level: Vec<LevelIdx>,
    node_kind: Vec<NodeKind>,
    node_zone: Vec<ZoneIdx>,
    node_unit: Vec<Option<Box<str>>>,
    edges: Vec<Edge>,
    edge_lookup: Vec<(u32, EdgeIdx)>,
    via_xyz: Vec<[f32; 3]>,
    via_lon_lat: Vec<[f64; 2]>,
    pub(crate) forward: Csr,
    pub(crate) reverse: Csr,
    zones: Vec<Box<str>>,
    assets: Vec<Asset>,
    asset_edge_offsets: Vec<u32>,
    asset_edges: Vec<EdgeIdx>,
    asset_alias: HashMap<Box<str>, AssetIdx>,
    anonymous: AnonymousConnectors,
    /// Lower bounds on cost per metre of horizontal (`xy`) and vertical (`|z|`)
    /// displacement, measured on this graph in this frame. Two-pass construction
    /// guarantees `h_xy * dxy + h_z * dz <= arc_min_cost` on every directed arc,
    /// making `h(u) = h_xy * hypot(dx, dy) + h_z * |dz|` consistent and admissible.
    pub(crate) h_len_xy: f64,
    pub(crate) h_len_z: f64,
    pub(crate) h_time_xy: f64,
    pub(crate) h_time_z: f64,
    time_model: TimeModel,
    schema_version: SchemaVersion,
}

#[derive(Deserialize)]
struct RawGraph<'a> {
    #[serde(borrow)]
    schema_version: Cow<'a, str>,
    #[serde(borrow)]
    nodes: Vec<RawNode<'a>>,
    #[serde(borrow)]
    edges: Vec<RawEdge<'a>>,
}

#[derive(Deserialize)]
struct RawNode<'a> {
    id: u64,
    lon: f64,
    lat: f64,
    #[serde(borrow)]
    level_id: Cow<'a, str>,
    z_m: f64,
    #[serde(borrow)]
    unit_id: Option<Cow<'a, str>>,
    #[serde(borrow)]
    kind: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
struct RawDoorHint<'a> {
    #[serde(borrow)]
    entry: Option<Cow<'a, str>>,
    #[serde(borrow)]
    exit: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
struct RawEdge<'a> {
    id: u64,
    from: u64,
    to: u64,
    cost_m: f64,
    step_free: bool,
    one_way: bool,
    fare_gate: Option<bool>,
    paid_zone: Option<bool>,
    #[serde(borrow)]
    connector: Option<Cow<'a, str>>,
    #[serde(borrow)]
    unit_id: Option<Cow<'a, str>>,
    #[serde(borrow)]
    stair_assembly_id: Option<Cow<'a, str>>,
    #[serde(borrow)]
    asset_id: Option<Cow<'a, str>>,
    #[serde(borrow)]
    key: Option<Cow<'a, str>>,
    reversible: Option<bool>,
    #[serde(borrow)]
    fare_zone_id: Option<Cow<'a, str>>,
    indoor: Option<bool>,
    width_m: Option<f64>,
    #[serde(borrow)]
    door_hint: Option<RawDoorHint<'a>>,
    via: Option<Vec<[f64; 3]>>,
    // Presentation hints emitted by synthetic / preview packages.
    outdoor: Option<bool>,
    #[serde(borrow)]
    connector_id: Option<Cow<'a, str>>,
    name: Option<RawL10n>,
    ic_only: Option<bool>,
    start_bearing_deg: Option<f64>,
    end_bearing_deg: Option<f64>,
}

/// A finite compass bearing folded into `[0, 360)`; anything else is dropped.
fn bearing(raw: Option<f64>) -> Option<f32> {
    let deg = (raw? as f32).rem_euclid(360.0);
    deg.is_finite().then_some(if deg >= 360.0 { 0.0 } else { deg })
}

fn door_side(raw: Option<&str>) -> Option<DoorSide> {
    match raw? {
        "front" => Some(DoorSide::Front),
        "rear" => Some(DoorSide::Rear),
        "left" => Some(DoorSide::Left),
        "right" => Some(DoorSide::Right),
        _ => None,
    }
}

fn dist3(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (dx, dy, dz) = (f64::from(b[0] - a[0]), f64::from(b[1] - a[1]), f64::from(b[2] - a[2]));
    (dx * dx + dy * dy + dz * dz).sqrt() as f32
}

struct UnionFind(Vec<u32>);

impl UnionFind {
    fn find(&mut self, mut x: u32) -> u32 {
        while self.0[x as usize] != x {
            self.0[x as usize] = self.0[self.0[x as usize] as usize];
            x = self.0[x as usize];
        }
        x
    }

    fn union(&mut self, a: u32, b: u32) {
        let (ra, rb) = (self.find(a), self.find(b));
        // The smaller index becomes the root, so group identity is input-order stable.
        if ra != rb {
            self.0[ra.max(rb) as usize] = ra.min(rb);
        }
    }
}

impl Edge {
    /// The authored outward bearing on leaving this edge, walked forward
    /// (`from → to`) or `reversed`.
    pub fn exit_bearing_deg(&self, reversed: bool) -> Option<f32> {
        if reversed {
            self.start_bearing_deg
        } else {
            self.end_bearing_deg
        }
    }
}

impl Graph {
    /// Parses and indexes `network/graph.json`. Levels the manifest does not
    /// declare are registered in `levels`; recoverable oddities are appended
    /// to `warnings`.
    pub(crate) fn build(
        entry: &str,
        bytes: &[u8],
        projector: &EnuProjector,
        levels: &mut Levels,
        time_model: TimeModel,
        warnings: &mut Vec<String>,
    ) -> Result<Self, PackageError> {
        let raw: RawGraph = serde_json::from_slice(bytes).map_err(|e| json_error(entry, &e))?;
        let schema_version = SchemaVersion::parse(entry, &raw.schema_version)?;
        let node_count = raw.nodes.len();
        // The search addresses two states per node in a `u32`.
        if node_count >= (u32::MAX / 2) as usize || raw.edges.len() >= NO_ASSET as usize {
            return Err(PackageError::schema(entry, "graph too large"));
        }

        let mut node_ids = Vec::with_capacity(node_count);
        let mut node_xyz = Vec::with_capacity(node_count);
        let mut node_lon_lat = Vec::with_capacity(node_count);
        let mut node_level = Vec::with_capacity(node_count);
        let mut node_kind = Vec::with_capacity(node_count);
        let mut node_unit = Vec::with_capacity(node_count);
        let mut undeclared_levels = 0usize;
        for (i, n) in raw.nodes.iter().enumerate() {
            let id = u32::try_from(n.id).map_err(|_| PackageError::schema(entry, format!("nodes.{i}.id: exceeds u32")))?;
            if !(-180.0..=180.0).contains(&n.lon) || !(-90.0..=90.0).contains(&n.lat) || !n.z_m.is_finite() {
                return Err(PackageError::schema(entry, format!("nodes.{i}: lon/lat out of range or z_m not finite")));
            }
            if n.level_id.is_empty() {
                return Err(PackageError::schema(entry, format!("nodes.{i}.level_id: must not be empty")));
            }
            let known = levels.len();
            let level = levels.intern(&n.level_id, n.z_m)?;
            undeclared_levels += usize::from(levels.len() > known);
            let [x, y, z] = projector.to_enu(n.lon, n.lat, n.z_m);
            node_ids.push(id);
            node_xyz.push([x as f32, y as f32, z as f32]);
            node_lon_lat.push([n.lon, n.lat]);
            node_level.push(level);
            node_kind.push(NodeKind::parse(n.kind.as_deref()));
            node_unit.push(n.unit_id.as_deref().filter(|s| !s.is_empty()).map(Box::from));
        }
        if undeclared_levels > 0 {
            warnings.push(format!("{undeclared_levels} graph level(s) are missing from manifest.floors"));
        }

        let mut node_lookup: Vec<(u32, NodeIdx)> = node_ids.iter().enumerate().map(|(i, &id)| (id, i as NodeIdx)).collect();
        crate::sort::shell_sort(&mut node_lookup);
        if let Some(dup) = node_lookup.windows(2).find(|w| w[0].0 == w[1].0) {
            return Err(PackageError::schema(entry, format!("nodes: duplicate id {}", dup[0].0)));
        }
        let resolve = |id: u64| -> Option<NodeIdx> {
            let id = u32::try_from(id).ok()?;
            node_lookup.binary_search_by_key(&id, |&(id, _)| id).ok().map(|at| node_lookup[at].1)
        };

        let mut zones: Vec<Box<str>> = vec![Box::from("")];
        let mut zone_index: HashMap<Box<str>, ZoneIdx> = HashMap::new();
        let mut edges: Vec<Edge> = Vec::with_capacity(raw.edges.len());
        // Authored identity (`asset_id` → `connector_id` → `stair_assembly_id`) per kept edge.
        let mut authored_key: Vec<Option<Box<str>>> = Vec::with_capacity(raw.edges.len());
        let mut extra_aliases: Vec<(EdgeIdx, Box<str>)> = Vec::new();
        let mut via_xyz = Vec::new();
        let mut via_lon_lat = Vec::new();
        let mut dangling = 0usize;
        let mut mislabelled_steps = 0usize;
        let mut dropped_elevator_via = 0usize;
        let mut sanitized_via_z = 0usize;
        for (i, e) in raw.edges.iter().enumerate() {
            let id = u32::try_from(e.id).map_err(|_| PackageError::schema(entry, format!("edges.{i}.id: exceeds u32")))?;
            if !e.cost_m.is_finite() || e.cost_m < 0.0 {
                return Err(PackageError::schema(entry, format!("edges.{i}.cost_m: must be a finite non-negative number")));
            }
            if e.width_m.is_some_and(|w| !w.is_finite() || w < 0.0) {
                return Err(PackageError::schema(entry, format!("edges.{i}.width_m: must be a finite non-negative number")));
            }
            let (Some(from), Some(to)) = (resolve(e.from), resolve(e.to)) else {
                dangling += 1;
                continue;
            };

            let zone_name = match e.fare_zone_id.as_deref().filter(|z| !z.is_empty()) {
                Some(zone) => Some(zone),
                None if e.paid_zone == Some(true) => Some(LEGACY_PAID_ZONE),
                None => None,
            };
            let zone = match zone_name {
                None => UNPAID_ZONE,
                Some(name) => match zone_index.get(name) {
                    Some(&zone) => zone,
                    None => {
                        let zone = ZoneIdx::try_from(zones.len()).map_err(|_| PackageError::schema(entry, "too many fare zones"))?;
                        zones.push(Box::from(name));
                        zone_index.insert(Box::from(name), zone);
                        zone
                    }
                },
            };

            let connector = e.connector.as_deref().map(ConnectorKind::parse);
            let from_xyz = node_xyz[from as usize];
            let to_xyz = node_xyz[to as usize];
            let via_start = via_xyz.len() as u32;
            let mut geom_len = 0.0f32;
            if let Some(via) = e.via.as_deref().filter(|v| !v.is_empty()) {
                for (v, &[lon, lat, z_m]) in via.iter().enumerate() {
                    if !(-180.0..=180.0).contains(&lon) || !(-90.0..=90.0).contains(&lat) || !z_m.is_finite() {
                        return Err(PackageError::schema(entry, format!("edges.{i}.via.{v}: lon/lat out of range or z_m not finite")));
                    }
                }
                if connector == Some(ConnectorKind::Elevator) && (to_xyz[2] - from_xyz[2]).abs() > 0.5 {
                    dropped_elevator_via += 1;
                } else {
                    let z_lo = from_xyz[2].min(to_xyz[2]) - 0.5;
                    let z_hi = from_xyz[2].max(to_xyz[2]) + 0.5;
                    let mut any_oob = false;
                    for &[lon, lat, z_m] in via {
                        let [x, y, z] = projector.to_enu(lon, lat, z_m);
                        let p = [x as f32, y as f32, z as f32];
                        if p[2] < z_lo || p[2] > z_hi {
                            any_oob = true;
                        }
                        via_xyz.push(p);
                        via_lon_lat.push([lon, lat]);
                    }
                    let slice = &mut via_xyz[via_start as usize..];
                    if any_oob {
                        sanitized_via_z += 1;
                        let mut total_xy = 0.0f32;
                        let mut prev_xy = from_xyz;
                        for p in slice.iter() {
                            total_xy += (p[0] - prev_xy[0]).hypot(p[1] - prev_xy[1]);
                            prev_xy = *p;
                        }
                        total_xy += (to_xyz[0] - prev_xy[0]).hypot(to_xyz[1] - prev_xy[1]);
                        let mut cum_xy = 0.0f32;
                        prev_xy = from_xyz;
                        let count = slice.len();
                        for (idx, p) in slice.iter_mut().enumerate() {
                            cum_xy += (p[0] - prev_xy[0]).hypot(p[1] - prev_xy[1]);
                            prev_xy = *p;
                            if p[2] < z_lo || p[2] > z_hi {
                                let t = if total_xy >= 1e-3 { (cum_xy / total_xy).clamp(0.0, 1.0) } else { (idx + 1) as f32 / (count + 1) as f32 };
                                p[2] = from_xyz[2] + (to_xyz[2] - from_xyz[2]) * t;
                            }
                        }
                    }
                    let mut prev = from_xyz;
                    for &p in slice.iter() {
                        geom_len += dist3(prev, p);
                        prev = p;
                    }
                    geom_len += dist3(prev, to_xyz);
                }
            }
            if via_xyz.len() as u32 == via_start {
                geom_len = dist3(from_xyz, to_xyz);
            }

            // ADR-05 defence in depth: a mislabelled staircase must not become
            // a wheelchair route. Every step-free decision downstream — the
            // search flag, reachability, POI accessibility — reads this value.
            let has_steps = connector.is_some_and(ConnectorKind::has_steps);
            mislabelled_steps += usize::from(e.step_free && has_steps);
            let fare_gate = e.fare_gate == Some(true);
            let cost_m = e.cost_m as f32;
            let non_empty = |s: &Option<Cow<str>>| s.as_deref().filter(|s| !s.is_empty()).map(Box::<str>::from);
            let edge_idx = edges.len() as EdgeIdx;
            let authored = non_empty(&e.asset_id).or_else(|| non_empty(&e.connector_id)).or_else(|| non_empty(&e.stair_assembly_id));
            for alias in [&e.asset_id, &e.connector_id, &e.stair_assembly_id, &e.key].into_iter().filter_map(non_empty) {
                extra_aliases.push((edge_idx, alias));
            }
            authored_key.push(authored);
            edges.push(Edge {
                id,
                from,
                to,
                cost_m,
                time_s: time_model.edge_seconds(cost_m, connector, fare_gate),
                boarding_s: time_model.boarding_seconds(connector),
                geom_len_m: geom_len,
                step_free: e.step_free && !has_steps,
                one_way: e.one_way,
                reversible: e.one_way && e.reversible == Some(true),
                fare_gate,
                outdoor: e.outdoor == Some(true) || e.indoor == Some(false),
                ic_only: e.ic_only == Some(true),
                connector,
                zone,
                asset: NO_ASSET,
                width_m: e.width_m.map(|w| w as f32),
                unit_id: non_empty(&e.unit_id),
                key: non_empty(&e.key),
                name: e.name.clone().map(|n| RawL10n::compact(Some(n), "")).filter(|n| !n.ja().is_empty()),
                door_hint: e.door_hint.as_ref().map(|h| DoorHint { entry: door_side(h.entry.as_deref()), exit: door_side(h.exit.as_deref()) }),
                start_bearing_deg: bearing(e.start_bearing_deg),
                end_bearing_deg: bearing(e.end_bearing_deg),
                via_start,
                via_len: via_xyz.len() as u32 - via_start,
            });
        }
        if dangling > 0 {
            warnings.push(format!("{dangling} edge(s) skipped: endpoint missing from nodes"));
        }
        if mislabelled_steps > 0 {
            warnings.push(format!("{mislabelled_steps} stairs/escalator edge(s) are flagged step_free; routed as stepped"));
        }
        if dropped_elevator_via > 0 {
            warnings.push(format!("{dropped_elevator_via} vertical elevator edge(s) had intermediate via waypoints dropped"));
        }
        if sanitized_via_z > 0 {
            warnings.push(format!("{sanitized_via_z} edge(s) had out-of-range via Z coordinates interpolated"));
        }

        let mut edge_lookup: Vec<(u32, EdgeIdx)> = edges.iter().enumerate().map(|(i, e)| (e.id, i as EdgeIdx)).collect();
        crate::sort::shell_sort(&mut edge_lookup);
        if let Some(dup) = edge_lookup.windows(2).find(|w| w[0].0 == w[1].0) {
            return Err(PackageError::schema(entry, format!("edges: duplicate id {}", dup[0].0)));
        }

        let (assets, asset_edge_offsets, asset_edges, asset_alias) = assign_assets(&mut edges, &authored_key, extra_aliases, &node_kind, &node_level, levels);
        if schema_version.is_v1_1_plus() {
            let unauthored = assets.iter().filter(|a| !a.authored && a.connector.is_some()).count();
            if unauthored > 0 {
                warnings.push(format!("{unauthored} connector asset(s) lack an authored asset_id; using derived ids"));
            }
        }
        let mut anonymous = AnonymousConnectors::default();
        for (asset, info) in assets.iter().enumerate().filter(|(_, info)| info.anonymous) {
            let members = (asset_edge_offsets[asset + 1] - asset_edge_offsets[asset]) as usize;
            anonymous.assets += 1;
            anonymous.edges += members;
            if info.connector == Some(ConnectorKind::Elevator) {
                anonymous.elevator_edges += members;
            }
        }
        if anonymous.edges > 0 {
            warnings.push(format!(
                "{} connector/fare-gate edge(s) ({} elevator) in {} asset(s) have no asset_id, connector_id, stair_assembly_id, unit_id or key; \
                 a server overlay cannot target them, only a session block by their derived edge:<id> key",
                anonymous.edges, anonymous.elevator_edges, anonymous.assets
            ));
        }

        // A stop every elevator edge of which belongs to one asset is inside
        // that elevator: passing through it by elevator is one ride.
        let mut car_at: Vec<AssetIdx> = vec![NO_ASSET; node_count];
        let mut shared_stop = vec![false; node_count];
        for e in edges.iter().filter(|e| e.connector == Some(ConnectorKind::Elevator)) {
            for end in [e.from, e.to] {
                let car = &mut car_at[end as usize];
                shared_stop[end as usize] |= *car != NO_ASSET && *car != e.asset;
                *car = e.asset;
            }
        }
        let rides_through = |e: &Edge, node: NodeIdx| e.connector == Some(ConnectorKind::Elevator) && !shared_stop[node as usize];

        // A node belongs to the zone of its first incident non-gate edge.
        let mut node_zone = vec![UNPAID_ZONE; node_count];
        let mut zone_set = vec![false; node_count];
        for e in edges.iter().filter(|e| !e.fare_gate) {
            for end in [e.from, e.to] {
                if !zone_set[end as usize] {
                    zone_set[end as usize] = true;
                    node_zone[end as usize] = e.zone;
                }
            }
        }

        let mut arcs: Vec<(NodeIdx, HalfEdge)> = Vec::with_capacity(edges.len() * 2);
        for (i, e) in edges.iter().enumerate() {
            let base = if e.step_free { arc_flag::STEP_FREE } else { 0 }
                | if e.outdoor { arc_flag::OUTDOOR } else { 0 }
                | if e.fare_gate { arc_flag::FARE_GATE } else { 0 }
                | if e.connector == Some(ConnectorKind::Stairs) { arc_flag::STAIRS } else { 0 };
            let mut push = |tail: NodeIdx, head: NodeIdx, flags: u16| {
                let dz = node_xyz[head as usize][2] - node_xyz[tail as usize][2];
                let effort_factor = effort_multiplier(e.connector, dz);
                let arc = HalfEdge {
                    node: head,
                    edge: i as EdgeIdx,
                    len_m: e.cost_m,
                    time_s: e.time_s,
                    board_s: e.boarding_s,
                    effort_factor,
                    width_m: e.width_m.unwrap_or(f32::INFINITY),
                    zone: e.zone,
                    flags: base | flags | if rides_through(e, head) { arc_flag::RIDE } else { 0 },
                };
                arcs.push((tail, arc));
            };
            if e.one_way {
                push(e.from, e.to, arc_flag::ONEWAY_FORWARD);
                if e.reversible {
                    push(e.to, e.from, arc_flag::REVERSED | arc_flag::ONEWAY_CONTRA);
                }
            } else {
                push(e.from, e.to, 0);
                push(e.to, e.from, arc_flag::REVERSED);
            }
        }
        // Two-pass split `(h_xy, h_z)` lower bound over every arc, however
        // short: in `ecef-enu` packages Earth curvature gives same-floor arcs
        // vertical differences well below a micrometre, and the bound must
        // hold across those too.
        // 1. `c_xy = min_{dxy > 0} (arc_min_cost / dxy)`, and `k = c_xy * (1 - XY_SLACK)`.
        // 2. `c_z  = min_{dz  > 0} ((arc_min_cost - k * dxy) / dz)`.
        // Every arc then satisfies `k * dxy + c_z * dz <= max(cost, k * dxy) = cost`.
        // Measuring the remainder against `k` rather than `c_xy` leaves every
        // arc at least `XY_SLACK * cost` for its vertical part, so a flat arc
        // that sets `c_xy` and dips by curvature cannot drive `c_z` to zero.
        // `arc_min_time` uses `ride_only = (time_s - board_s) * effort_factor`, which is
        // strictly `<=` both `riding == true` (`ride_only + dwell`) and `riding == false`
        // (`ride_only + board_s * wait_factor`) across every profile (including `Assisted`).
        // Differences are exact (f32 coordinates subtracted in f64), as they
        // are in the search's heuristic.
        const XY_SLACK: f64 = 1e-3;
        let extent = |tail: NodeIdx, head: NodeIdx| {
            let (a, b) = (node_xyz[tail as usize], node_xyz[head as usize]);
            let (dx, dy) = (f64::from(b[0]) - f64::from(a[0]), f64::from(b[1]) - f64::from(a[1]));
            ((dx * dx + dy * dy).sqrt(), (f64::from(b[2]) - f64::from(a[2])).abs())
        };
        let min_effort_s = |arc: &HalfEdge| f64::from((arc.time_s - arc.board_s) * arc.effort_factor);
        let (mut c_len_xy, mut c_time_xy) = (f64::INFINITY, f64::INFINITY);
        for &(tail, arc) in &arcs {
            let (dxy, _) = extent(tail, arc.node);
            if dxy > 0.0 {
                c_len_xy = c_len_xy.min(f64::from(arc.len_m) / dxy);
                c_time_xy = c_time_xy.min(min_effort_s(&arc) / dxy);
            }
        }
        let slack = |scale: f64| if scale.is_finite() { (scale * (1.0 - XY_SLACK)).max(0.0) } else { 0.0 };
        let (k_len_xy, k_time_xy) = (slack(c_len_xy), slack(c_time_xy));

        let (mut c_len_z, mut c_time_z) = (f64::INFINITY, f64::INFINITY);
        for &(tail, arc) in &arcs {
            let (dxy, dz) = extent(tail, arc.node);
            if dz > 0.0 {
                let rem_len = (f64::from(arc.len_m) - k_len_xy * dxy).max(0.0);
                c_len_z = c_len_z.min(rem_len / dz);
                let rem_time = (min_effort_s(&arc) - k_time_xy * dxy).max(0.0);
                c_time_z = c_time_z.min(rem_time / dz);
            }
        }
        // Shave one part in 10^6 so f64 rounding can never push the heuristic
        // above the true remaining cost: the heuristic stays strictly
        // consistent, and a closed state never holds a worse path than one
        // still open.
        let finish = |scale: f64| if scale.is_finite() { (scale * (1.0 - 1e-6)).max(0.0) } else { 0.0 };
        let forward = Csr::build(node_count, &arcs);
        // Walked backwards, an arc arrives at its tail: the ride flag follows.
        let reversed: Vec<(NodeIdx, HalfEdge)> = arcs
            .iter()
            .map(|&(tail, arc)| {
                let ride = if rides_through(&edges[arc.edge as usize], tail) { arc_flag::RIDE } else { 0 };
                (arc.node, HalfEdge { node: tail, flags: arc.flags & !arc_flag::RIDE | ride, ..arc })
            })
            .collect();
        let reverse = Csr::build(node_count, &reversed);

        Ok(Self {
            node_ids,
            node_lookup,
            node_xyz,
            node_lon_lat,
            node_level,
            node_kind,
            node_zone,
            node_unit,
            edges,
            edge_lookup,
            via_xyz,
            via_lon_lat,
            forward,
            reverse,
            zones,
            assets,
            asset_edge_offsets,
            asset_edges,
            asset_alias,
            anonymous,
            h_len_xy: finish(k_len_xy),
            h_len_z: finish(c_len_z),
            h_time_xy: finish(k_time_xy),
            h_time_z: finish(c_time_z),
            time_model,
            schema_version,
        })
    }

    pub fn schema_version(&self) -> SchemaVersion {
        self.schema_version
    }

    pub fn node_count(&self) -> usize {
        self.node_ids.len()
    }

    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    /// Directed half-edges in the search graph.
    pub fn arc_count(&self) -> usize {
        self.forward.arcs.len()
    }

    /// Dense index of an external `nodes[].id`. `O(log n)`; boundary use only.
    pub fn node_index(&self, id: u32) -> Option<NodeIdx> {
        self.node_lookup.binary_search_by_key(&id, |&(id, _)| id).ok().map(|at| self.node_lookup[at].1)
    }

    pub fn edge_index(&self, id: u32) -> Option<EdgeIdx> {
        self.edge_lookup.binary_search_by_key(&id, |&(id, _)| id).ok().map(|at| self.edge_lookup[at].1)
    }

    pub fn node_id(&self, node: NodeIdx) -> u32 {
        self.node_ids[node as usize]
    }

    /// `(east, north, up)` metres in the package frame.
    pub fn node_xyz(&self, node: NodeIdx) -> [f32; 3] {
        self.node_xyz[node as usize]
    }

    pub fn node_lon_lat(&self, node: NodeIdx) -> [f64; 2] {
        self.node_lon_lat[node as usize]
    }

    pub fn node_level(&self, node: NodeIdx) -> LevelIdx {
        self.node_level[node as usize]
    }

    pub fn node_kind(&self, node: NodeIdx) -> NodeKind {
        self.node_kind[node as usize]
    }

    pub fn node_zone(&self, node: NodeIdx) -> ZoneIdx {
        self.node_zone[node as usize]
    }

    pub(crate) fn node_zones(&self) -> &[ZoneIdx] {
        &self.node_zone
    }

    pub fn node_unit_id(&self, node: NodeIdx) -> Option<&str> {
        self.node_unit[node as usize].as_deref()
    }

    pub fn edge(&self, edge: EdgeIdx) -> &Edge {
        &self.edges[edge as usize]
    }

    pub fn edges(&self) -> &[Edge] {
        &self.edges
    }

    /// Outgoing and incoming `(edge, neighbor)` pairs incident to `node`.
    /// Undirected edges may appear twice (forward and reverse CSR); callers
    /// that count neighbors should deduplicate.
    pub fn node_edges(&self, node: NodeIdx) -> impl Iterator<Item = (EdgeIdx, NodeIdx)> + '_ {
        self.forward.out(node).iter().chain(self.reverse.out(node).iter()).map(|arc| (arc.edge, arc.node))
    }

    /// Admissible split `(h_xy, h_z)` lower-bound rates for time-weighted profiles (s/m).
    pub fn heuristic_rates_time(&self) -> (f64, f64) {
        (self.h_time_xy, self.h_time_z)
    }

    /// Admissible split `(h_xy, h_z)` lower-bound rates for `Profile::Shortest` (m/m).
    pub fn heuristic_rates_len(&self) -> (f64, f64) {
        (self.h_len_xy, self.h_len_z)
    }

    /// Intermediate waypoints in authored (`from → to`) order.
    pub fn edge_via_xyz(&self, edge: EdgeIdx) -> &[[f32; 3]] {
        let e = &self.edges[edge as usize];
        &self.via_xyz[e.via_start as usize..(e.via_start + e.via_len) as usize]
    }

    pub fn edge_via_lon_lat(&self, edge: EdgeIdx) -> &[[f64; 2]] {
        let e = &self.edges[edge as usize];
        &self.via_lon_lat[e.via_start as usize..(e.via_start + e.via_len) as usize]
    }

    /// Fare zone names; index 0 (`""`) is the unpaid concourse.
    pub fn zones(&self) -> &[Box<str>] {
        &self.zones
    }

    pub fn zone_index(&self, name: &str) -> Option<ZoneIdx> {
        self.zones.iter().position(|z| &**z == name).map(|i| i as ZoneIdx)
    }

    pub fn assets(&self) -> &[Asset] {
        &self.assets
    }

    pub fn asset(&self, asset: AssetIdx) -> &Asset {
        &self.assets[asset as usize]
    }

    pub fn asset_edges(&self, asset: AssetIdx) -> &[EdgeIdx] {
        &self.asset_edges[self.asset_edge_offsets[asset as usize] as usize..self.asset_edge_offsets[asset as usize + 1] as usize]
    }

    /// Resolves any identifier an overlay or a tap may carry — `asset_id`,
    /// `connector_id`, `stair_assembly_id`, a connector's `unit_id`, an edge
    /// `key`, or the `edge:<id>` fallback — to its asset.
    pub fn resolve_asset(&self, id: &str) -> Option<AssetIdx> {
        self.asset_alias.get(id).copied()
    }

    /// Connectors and fare gates no server overlay can name.
    pub fn anonymous_connectors(&self) -> AnonymousConnectors {
        self.anonymous
    }

    /// Marks the nodes of the largest area connected by step-free edges —
    /// the part of the station a wheelchair user can roam without help.
    pub fn step_free_core(&self) -> Vec<bool> {
        let n = self.node_count();
        let mut sets = UnionFind((0..n as u32).collect());
        for e in self.edges.iter().filter(|e| e.step_free) {
            sets.union(e.from, e.to);
        }
        let mut size = vec![0u32; n];
        for node in 0..n as u32 {
            size[sets.find(node) as usize] += 1;
        }
        // Largest set; the lowest root wins a tie.
        let core = (0..n).max_by_key(|&root| (size[root], std::cmp::Reverse(root)));
        (0..n as u32).map(|node| Some(sets.find(node) as usize) == core).collect()
    }

    pub fn time_model(&self) -> &TimeModel {
        &self.time_model
    }
}

type AssetTables = (Vec<Asset>, Vec<u32>, Vec<EdgeIdx>, HashMap<Box<str>, AssetIdx>);

/// Gives every connector and fare-gate edge an asset.
///
/// v1.1 packages author `asset_id`; that is authoritative. v1.0 packages do
/// not, so the fallback has to reconstruct "one physical thing":
/// - elevator edges linked through elevator nodes form one shaft, keyed by
///   the smallest `unit_id` in the shaft, else its smallest edge `key`, else
///   `edge:<id>` — blocking any stop blocks the car;
/// - other connectors and gates key on their own `unit_id`, then edge `key`,
///   then `edge:<id>`.
fn assign_assets(
    edges: &mut [Edge],
    authored_key: &[Option<Box<str>>],
    extra_aliases: Vec<(EdgeIdx, Box<str>)>,
    node_kind: &[NodeKind],
    node_level: &[LevelIdx],
    levels: &Levels,
) -> AssetTables {
    let mut shafts = UnionFind((0..edges.len() as u32).collect());
    let mut car_at_node: HashMap<NodeIdx, u32> = HashMap::new();
    for (i, e) in edges.iter().enumerate() {
        if authored_key[i].is_some() || e.connector != Some(ConnectorKind::Elevator) {
            continue;
        }
        for end in [e.from, e.to] {
            if node_kind[end as usize] == NodeKind::Elevator {
                match car_at_node.get(&end) {
                    Some(&other) => shafts.union(other, i as u32),
                    None => {
                        car_at_node.insert(end, i as u32);
                    }
                }
            }
        }
    }
    let mut shaft_key: HashMap<u32, Box<str>> = HashMap::new();
    for (i, e) in edges.iter().enumerate() {
        if authored_key[i].is_some() || e.connector != Some(ConnectorKind::Elevator) {
            continue;
        }
        let root = shafts.find(i as u32);
        if let Some(unit) = &e.unit_id {
            let best = shaft_key.entry(root).or_insert_with(|| unit.clone());
            if **unit < **best {
                *best = unit.clone();
            }
        }
    }
    // A shaft with no `unit_id` anywhere is still nameable by an edge `key`,
    // which survives a package update where `edge:<id>` does not.
    let mut shaft_edge_key: HashMap<u32, Box<str>> = HashMap::new();
    for (i, e) in edges.iter().enumerate() {
        if authored_key[i].is_some() || e.connector != Some(ConnectorKind::Elevator) {
            continue;
        }
        let root = shafts.find(i as u32);
        if let (false, Some(key)) = (shaft_key.contains_key(&root), &e.key) {
            let best = shaft_edge_key.entry(root).or_insert_with(|| key.clone());
            if **key < **best {
                *best = key.clone();
            }
        }
    }
    shaft_key.extend(shaft_edge_key);

    let mut assets: Vec<Asset> = Vec::new();
    let mut alias: HashMap<Box<str>, AssetIdx> = HashMap::new();
    let mut members: Vec<Vec<EdgeIdx>> = Vec::new();
    for i in 0..edges.len() {
        let e = &edges[i];
        let named: Option<Box<str>> = if let Some(key) = &authored_key[i] {
            Some(key.clone())
        } else if e.connector == Some(ConnectorKind::Elevator) {
            shaft_key.get(&shafts.find(i as u32)).cloned()
        } else if e.connector.is_some() || e.fare_gate {
            e.unit_id.clone().or_else(|| e.key.clone())
        } else {
            continue;
        };
        let anonymous = named.is_none();
        // A shaft is one asset: its segments all take the root segment's key.
        let key_edge = if e.connector == Some(ConnectorKind::Elevator) { shafts.find(i as u32) as usize } else { i };
        let key = named.unwrap_or_else(|| format!("edge:{}", edges[key_edge].id).into());
        let asset = *alias.entry(key.clone()).or_insert_with(|| {
            assets.push(Asset {
                key,
                connector: e.connector,
                fare_gate: e.fare_gate,
                level_lo: node_level[e.from as usize],
                level_hi: node_level[e.from as usize],
                authored: authored_key[i].is_some(),
                anonymous,
            });
            members.push(Vec::new());
            (assets.len() - 1) as AssetIdx
        });
        let info = &mut assets[asset as usize];
        for end in [e.from, e.to] {
            let level = node_level[end as usize];
            if levels.get(level).z_m < levels.get(info.level_lo).z_m {
                info.level_lo = level;
            }
            if levels.get(level).z_m > levels.get(info.level_hi).z_m {
                info.level_hi = level;
            }
        }
        members[asset as usize].push(i as EdgeIdx);
        edges[i].asset = asset;
    }

    // Secondary identifiers never shadow a canonical key.
    for (edge, name) in extra_aliases {
        let asset = edges[edge as usize].asset;
        if asset != NO_ASSET {
            alias.entry(name).or_insert(asset);
        }
    }
    for e in edges.iter().filter(|e| e.asset != NO_ASSET) {
        if let Some(unit) = &e.unit_id {
            alias.entry(unit.clone()).or_insert(e.asset);
        }
        alias.entry(format!("edge:{}", e.id).into()).or_insert(e.asset);
    }

    let mut offsets = Vec::with_capacity(assets.len() + 1);
    let mut flat = Vec::new();
    offsets.push(0);
    for list in &members {
        flat.extend_from_slice(list);
        offsets.push(flat.len() as u32);
    }
    (assets, offsets, flat, alias)
}
