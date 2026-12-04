//! Turn-by-turn guidance: a route's hops compressed into the handful of
//! decisions a traveller actually makes, with bilingual text.
//!
//! Text here is plain localized strings; shaping, line breaking and Dynamic
//! Type belong to the platform (ADR-02). Every step also carries the
//! structured fields the text was built from, so a host UI can render its
//! own wording.

pub mod tracker;

use serde::Serialize;

use crate::package::levels::LevelIdx;
use crate::package::manifest::L10n;
use crate::package::LoadedPackage;
use crate::routing::graph::{ConnectorKind, Graph, NodeIdx, NO_ASSET, UNPAID_ZONE};
use crate::routing::{Fence, Route, RouteHop};

/// Heading changes below this are "keep going".
const STRAIGHT_BELOW_DEG: f32 = 35.0;
/// Up to here a turn is "slight".
const SLIGHT_BELOW_DEG: f32 = 60.0;
/// Beyond this it is a U-turn.
const UTURN_ABOVE_DEG: f32 = 150.0;
/// A walking leg shorter than this is not worth its own instruction.
const MIN_LEG_M: f64 = 7.0;
/// Headings are measured over this much path either side of a vertex, so
/// digitising jitter and gentle multi-vertex bends read as one turn.
const HEADING_SPAN_M: f64 = 2.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Maneuver {
    Start,
    Continue,
    TurnLeft,
    TurnRight,
    SlightLeft,
    SlightRight,
    UTurn,
    TakeElevator,
    TakeEscalator,
    TakeStairs,
    TakeRamp,
    TakeMovingWalkway,
    PassTicketGate,
    Arrive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VerticalDirection {
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GateDirection {
    /// Into the paid area.
    Enter,
    Exit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FloorChange {
    pub from_level_id: String,
    pub to_level_id: String,
    pub from_short_name: String,
    pub to_short_name: String,
    pub direction: VerticalDirection,
}

#[derive(Debug, Clone, Serialize)]
pub struct Step {
    pub maneuver: Maneuver,
    /// Level the step starts on.
    pub level_id: String,
    /// Set only when the step ends on a different storey.
    pub floor_change: Option<FloorChange>,
    pub instruction: L10n,
    pub detail: Option<L10n>,
    pub distance_m: f64,
    pub duration_s: f64,
    /// Distance walked from the origin once this step is complete.
    pub cumulative_m: f64,
    /// Inclusive range of [`GuidedRoute::points`] this step covers.
    pub point_range: (u32, u32),
    /// Graph node the traveller stands on when the step begins — the origin
    /// for a reroute issued from this step.
    pub from_node: NodeIdx,
    pub from_node_id: u32,
    /// The connector or gate this step uses. Feed it to
    /// `NavSession::block_asset` for the one-tap "blocked? reroute" detour.
    pub asset_id: Option<String>,
    pub step_free: bool,
    pub outdoor: bool,
    pub ic_only: bool,
    pub gate_direction: Option<GateDirection>,
    /// Signed heading change entering this step; positive is left.
    pub turn_deg: Option<f32>,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct RoutePoint {
    /// `(east, north, up)` metres in the package frame.
    pub xyz: [f32; 3],
    pub lon_lat: [f64; 2],
    pub level: LevelIdx,
    /// Index of the hop this vertex belongs to.
    pub hop: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConnectorUse {
    pub kind: ConnectorKind,
    pub asset_id: Option<String>,
    pub from_level_id: String,
    pub to_level_id: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub distance_m: f64,
    pub duration_s: f64,
    /// Levels in the order the route visits them.
    pub level_ids: Vec<String>,
    pub connectors: Vec<ConnectorUse>,
    pub gates: u32,
    pub outdoor_m: f64,
    pub step_free: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct GuidedRoute {
    pub fence: Fence,
    pub points: Vec<RoutePoint>,
    /// Cumulative 3D length at each polyline vertex.
    pub cumulative_m: Vec<f64>,
    pub steps: Vec<Step>,
    pub summary: Summary,
    pub destination: NodeIdx,
}

/// Names for the two ends of the trip, as shown to the traveller.
#[derive(Debug, Clone)]
pub struct Labels {
    pub origin: L10n,
    pub destination: L10n,
}

impl Default for Labels {
    fn default() -> Self {
        Self { origin: L10n::new("現在地", "your location"), destination: L10n::new("目的地", "your destination") }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GroupKind {
    Walk,
    /// A walked edge that ends on another storey without a declared connector.
    LevelWalk,
    Gate,
    Connector(ConnectorKind),
}

struct Group {
    kind: GroupKind,
    /// `[start, end)` hop indices.
    hops: std::ops::Range<usize>,
}

fn heading_deg(a: [f32; 3], b: [f32; 3]) -> f32 {
    (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees()
}

fn turn_between(from_deg: f32, to_deg: f32) -> f32 {
    let mut d = to_deg - from_deg;
    while d > 180.0 {
        d -= 360.0;
    }
    while d < -180.0 {
        d += 360.0;
    }
    d
}

fn maneuver_for_turn(turn_deg: Option<f32>) -> Maneuver {
    let Some(d) = turn_deg else { return Maneuver::Continue };
    let magnitude = d.abs();
    // ENU: counter-clockwise (positive) is a left turn.
    match (magnitude, d > 0.0) {
        (m, _) if m < STRAIGHT_BELOW_DEG => Maneuver::Continue,
        (m, _) if m > UTURN_ABOVE_DEG => Maneuver::UTurn,
        (m, true) if m < SLIGHT_BELOW_DEG => Maneuver::SlightLeft,
        (m, false) if m < SLIGHT_BELOW_DEG => Maneuver::SlightRight,
        (_, true) => Maneuver::TurnLeft,
        (_, false) => Maneuver::TurnRight,
    }
}

fn metres(distance_m: f64) -> u32 {
    let rounded = if distance_m >= 100.0 { (distance_m / 10.0).round() * 10.0 } else { distance_m.round() };
    rounded.max(1.0) as u32
}

fn connector_noun(kind: ConnectorKind) -> L10n {
    match kind {
        ConnectorKind::Stairs => L10n::new("階段", "the stairs"),
        ConnectorKind::Escalator => L10n::new("エスカレーター", "the escalator"),
        ConnectorKind::Elevator => L10n::new("エレベーター", "the elevator"),
        ConnectorKind::Ramp => L10n::new("スロープ", "the ramp"),
        ConnectorKind::MovingWalkway => L10n::new("動く歩道", "the moving walkway"),
        ConnectorKind::Other => L10n::new("連絡通路", "the connector"),
    }
}

fn connector_maneuver(kind: ConnectorKind) -> Maneuver {
    match kind {
        ConnectorKind::Stairs => Maneuver::TakeStairs,
        ConnectorKind::Escalator => Maneuver::TakeEscalator,
        ConnectorKind::Elevator => Maneuver::TakeElevator,
        ConnectorKind::Ramp => Maneuver::TakeRamp,
        ConnectorKind::MovingWalkway => Maneuver::TakeMovingWalkway,
        ConnectorKind::Other => Maneuver::Continue,
    }
}

fn walk_instruction(maneuver: Maneuver, distance: u32, target: &L10n, reaches_target: bool, first: bool) -> L10n {
    let (ja_lead, en_lead) = match maneuver {
        Maneuver::TurnLeft => ("左に曲がり、", "Turn left and walk"),
        Maneuver::TurnRight => ("右に曲がり、", "Turn right and walk"),
        Maneuver::SlightLeft => ("斜め左に進み、", "Bear left and walk"),
        Maneuver::SlightRight => ("斜め右に進み、", "Bear right and walk"),
        Maneuver::UTurn => ("Uターンして、", "Make a U-turn and walk"),
        _ if first => ("", "Walk"),
        _ => ("そのまま", "Continue"),
    };
    if reaches_target {
        L10n::new(format!("{ja_lead}{}まで{distance}m進む", target.ja), format!("{en_lead} {distance} m to {}", target.en))
    } else {
        L10n::new(format!("{ja_lead}{}方面へ{distance}m進む", target.ja), format!("{en_lead} {distance} m toward {}", target.en))
    }
}

struct Builder<'a> {
    pkg: &'a LoadedPackage,
    graph: &'a Graph,
    hops: &'a [RouteHop],
    points: Vec<RoutePoint>,
    cumulative: Vec<f64>,
    /// Last polyline vertex of each hop.
    hop_end: Vec<usize>,
}

impl Builder<'_> {
    fn hop_start(&self, hop: usize) -> usize {
        if hop == 0 {
            0
        } else {
            self.hop_end[hop - 1]
        }
    }

    fn level_id(&self, level: LevelIdx) -> String {
        self.pkg.levels().get(level).level_id.clone()
    }

    /// The name a storey is shown under: that of its canonical level.
    fn floor_name(&self, level: LevelIdx) -> String {
        let levels = self.pkg.levels();
        levels.get(levels.canonical(level)).short_name.clone()
    }

    /// Heading along the path through vertex `at`, looking `HEADING_SPAN_M`
    /// back (`forward = false`) or ahead, without leaving `[lo, hi]`.
    fn heading(&self, at: usize, forward: bool, lo: usize, hi: usize) -> Option<f32> {
        let here = self.points[at].xyz;
        let mut other = at;
        loop {
            if forward {
                if other >= hi {
                    break;
                }
                other += 1;
            } else {
                if other <= lo {
                    break;
                }
                other -= 1;
            }
            let there = self.points[other].xyz;
            let flat = f64::from((there[0] - here[0]).hypot(there[1] - here[1]));
            if flat >= 0.5 && (self.cumulative[other] - self.cumulative[at]).abs() >= HEADING_SPAN_M {
                break;
            }
        }
        let there = self.points[other].xyz;
        if (there[0] - here[0]).hypot(there[1] - here[1]) < 0.5 {
            return None;
        }
        Some(if forward { heading_deg(here, there) } else { heading_deg(there, here) })
    }

    fn group_kind(&self, hop: &RouteHop) -> GroupKind {
        let edge = self.graph.edge(hop.edge);
        let levels = self.pkg.levels();
        if let Some(kind) = edge.connector {
            GroupKind::Connector(kind)
        } else if edge.fare_gate {
            GroupKind::Gate
        } else if !levels.same_floor(self.graph.node_level(hop.from), self.graph.node_level(hop.to)) {
            GroupKind::LevelWalk
        } else {
            GroupKind::Walk
        }
    }

    fn groups(&self) -> Vec<Group> {
        let mut groups: Vec<Group> = Vec::new();
        for (i, hop) in self.hops.iter().enumerate() {
            let kind = self.group_kind(hop);
            let merges = groups.last().is_some_and(|last| {
                let previous = self.graph.edge(self.hops[last.hops.start].edge);
                match (last.kind, kind) {
                    (GroupKind::Walk, GroupKind::Walk) | (GroupKind::LevelWalk, GroupKind::LevelWalk) => true,
                    // One physical connector walked as several edges (a stair with landings).
                    (GroupKind::Connector(a), GroupKind::Connector(b)) => {
                        a == b && previous.asset != NO_ASSET && previous.asset == self.graph.edge(hop.edge).asset
                    }
                    _ => false,
                }
            });
            match groups.last_mut() {
                Some(last) if merges => last.hops.end = i + 1,
                _ => groups.push(Group { kind, hops: i..i + 1 }),
            }
        }
        groups
    }

    /// What the walk before `group` is heading for.
    fn target_name(&self, group: Option<&Group>, destination: &L10n) -> L10n {
        let Some(group) = group else { return destination.clone() };
        let edge = self.graph.edge(self.hops[group.hops.start].edge);
        match group.kind {
            GroupKind::Gate => edge.name.clone().unwrap_or_else(|| L10n::new("改札", "the ticket gate")),
            GroupKind::Connector(kind) => edge.name.clone().unwrap_or_else(|| connector_noun(kind)),
            GroupKind::Walk | GroupKind::LevelWalk => destination.clone(),
        }
    }

    fn floor_change(&self, from: LevelIdx, to: LevelIdx, from_z: f32, to_z: f32) -> Option<FloorChange> {
        if self.pkg.levels().same_floor(from, to) {
            return None;
        }
        Some(FloorChange {
            from_level_id: self.level_id(from),
            to_level_id: self.level_id(to),
            from_short_name: self.floor_name(from),
            to_short_name: self.floor_name(to),
            direction: if to_z > from_z { VerticalDirection::Up } else { VerticalDirection::Down },
        })
    }
}

/// Builds the step list for `route`.
pub fn build(pkg: &LoadedPackage, route: &Route, labels: &Labels) -> GuidedRoute {
    let graph = pkg.graph();
    let hops = &route.hops[..];

    let mut points: Vec<RoutePoint> = Vec::new();
    let mut hop_end = Vec::with_capacity(hops.len());
    for (i, hop) in hops.iter().enumerate() {
        let node_point =
            |node: NodeIdx| RoutePoint { xyz: graph.node_xyz(node), lon_lat: graph.node_lon_lat(node), level: graph.node_level(node), hop: i as u32 };
        if i == 0 {
            points.push(node_point(hop.from));
        }
        let (via_xyz, via_lon_lat) = (graph.edge_via_xyz(hop.edge), graph.edge_via_lon_lat(hop.edge));
        let level = graph.node_level(hop.from);
        let mut via = |v: usize| points.push(RoutePoint { xyz: via_xyz[v], lon_lat: via_lon_lat[v], level, hop: i as u32 });
        if hop.reversed {
            (0..via_xyz.len()).rev().for_each(&mut via);
        } else {
            (0..via_xyz.len()).for_each(&mut via);
        }
        points.push(node_point(hop.to));
        hop_end.push(points.len() - 1);
    }
    if points.is_empty() {
        points.push(RoutePoint { xyz: graph.node_xyz(route.origin), lon_lat: graph.node_lon_lat(route.origin), level: graph.node_level(route.origin), hop: 0 });
    }
    let mut cumulative = vec![0.0f64; points.len()];
    for i in 1..points.len() {
        let (a, b) = (points[i - 1].xyz, points[i].xyz);
        let (dx, dy, dz) = (f64::from(b[0] - a[0]), f64::from(b[1] - a[1]), f64::from(b[2] - a[2]));
        cumulative[i] = cumulative[i - 1] + (dx * dx + dy * dy + dz * dz).sqrt();
    }

    let b = Builder { pkg, graph, hops, points, cumulative, hop_end };
    let groups = b.groups();
    let origin_level = graph.node_level(route.origin);
    let mut steps = vec![Step {
        maneuver: Maneuver::Start,
        level_id: b.level_id(origin_level),
        floor_change: None,
        instruction: L10n::new(format!("{}から出発", labels.origin.ja), format!("Start from {}", labels.origin.en)),
        detail: None,
        distance_m: 0.0,
        duration_s: 0.0,
        cumulative_m: 0.0,
        point_range: (0, 0),
        from_node: route.origin,
        from_node_id: graph.node_id(route.origin),
        asset_id: None,
        step_free: true,
        outdoor: false,
        ic_only: false,
        gate_direction: None,
        turn_deg: None,
    }];

    let mut last_heading: Option<f32> = None;
    let mut connectors: Vec<ConnectorUse> = Vec::new();
    let mut gates = 0u32;
    for (gi, group) in groups.iter().enumerate() {
        let group_hops = &hops[group.hops.clone()];
        let (first_hop, last_hop) = (group_hops[0], group_hops[group_hops.len() - 1]);
        let (a, z) = (b.hop_start(group.hops.start), b.hop_end[group.hops.end - 1]);
        let group_len = b.cumulative[z] - b.cumulative[a];
        let group_s: f64 = group_hops.iter().map(|h| f64::from(h.duration_s)).sum();
        let step_free = group_hops.iter().all(|h| graph.edge(h.edge).step_free);
        let first_edge = graph.edge(first_hop.edge);
        let (from_level, to_level) = (graph.node_level(first_hop.from), graph.node_level(last_hop.to));
        let asset_id = (first_edge.asset != NO_ASSET).then(|| graph.asset(first_edge.asset).key.to_string());

        match group.kind {
            GroupKind::Walk => {
                let target = b.target_name(groups.get(gi + 1), &labels.destination);
                // Cut the run at real corners so each card is one decision.
                let mut cuts = vec![a];
                for i in a + 1..z {
                    let (Some(into), Some(out_of)) = (b.heading(i, false, a, z), b.heading(i, true, a, z)) else { continue };
                    let since_cut = b.cumulative[i] - b.cumulative[*cuts.last().expect("seeded")];
                    let remaining = b.cumulative[z] - b.cumulative[i];
                    if turn_between(into, out_of).abs() >= STRAIGHT_BELOW_DEG && since_cut >= MIN_LEG_M && remaining >= MIN_LEG_M {
                        cuts.push(i);
                    }
                }
                cuts.push(z);
                let outdoor = group_hops.iter().any(|h| graph.edge(h.edge).outdoor);
                for (c, leg) in cuts.windows(2).enumerate() {
                    let (s, e) = (leg[0], leg[1]);
                    if e <= s {
                        continue;
                    }
                    let heading = b.heading(s, true, s, e);
                    let turn_deg = match (last_heading, heading) {
                        (Some(from), Some(to)) => Some(turn_between(from, to)),
                        _ => None,
                    };
                    let maneuver = maneuver_for_turn(turn_deg);
                    let distance_m = b.cumulative[e] - b.cumulative[s];
                    let reaches_target = c + 2 == cuts.len();
                    let from_node = if s == a { first_hop.from } else { hops[b.points[s].hop as usize].to };
                    steps.push(Step {
                        maneuver,
                        level_id: b.level_id(b.points[s].level),
                        floor_change: None,
                        instruction: walk_instruction(maneuver, metres(distance_m), &target, reaches_target, steps.len() == 1),
                        detail: outdoor.then(|| L10n::new("屋外を通ります", "Outdoors")),
                        distance_m,
                        duration_s: if group_len > 0.0 { group_s * distance_m / group_len } else { 0.0 },
                        cumulative_m: b.cumulative[e],
                        point_range: (s as u32, e as u32),
                        from_node,
                        from_node_id: graph.node_id(from_node),
                        asset_id: None,
                        step_free,
                        outdoor,
                        ic_only: false,
                        gate_direction: None,
                        turn_deg,
                    });
                    last_heading = b.heading(e, false, s, e).or(heading);
                }
                continue;
            }
            GroupKind::Gate => {
                gates += 1;
                let zone_after = hops.get(group.hops.end).map(|h| graph.edge(h.edge).zone);
                let zone_before = group.hops.start.checked_sub(1).map(|i| graph.edge(hops[i].edge).zone);
                let gate_direction = match (zone_before, zone_after) {
                    (_, Some(after)) => Some(if after == UNPAID_ZONE { GateDirection::Exit } else { GateDirection::Enter }),
                    (Some(before), None) => Some(if before == UNPAID_ZONE { GateDirection::Enter } else { GateDirection::Exit }),
                    (None, None) => None,
                };
                let name = first_edge.name.clone().unwrap_or_else(|| L10n::new("改札", "the ticket gate"));
                let detail = match (first_edge.ic_only, gate_direction) {
                    (true, _) => Some(L10n::new("ICカード専用改札です", "IC cards only")),
                    (false, Some(GateDirection::Enter)) => Some(L10n::new("改札内へ入場", "Enter the paid area")),
                    (false, Some(GateDirection::Exit)) => Some(L10n::new("改札外へ出場", "Exit the paid area")),
                    (false, None) => None,
                };
                steps.push(Step {
                    maneuver: Maneuver::PassTicketGate,
                    level_id: b.level_id(from_level),
                    floor_change: None,
                    instruction: L10n::new(format!("{}を通る", name.ja), format!("Pass through {}", name.en)),
                    detail,
                    distance_m: group_len,
                    duration_s: group_s,
                    cumulative_m: b.cumulative[z],
                    point_range: (a as u32, z as u32),
                    from_node: first_hop.from,
                    from_node_id: graph.node_id(first_hop.from),
                    asset_id,
                    step_free,
                    outdoor: false,
                    ic_only: first_edge.ic_only,
                    gate_direction,
                    turn_deg: None,
                });
            }
            GroupKind::Connector(_) | GroupKind::LevelWalk => {
                let floor_change = b.floor_change(from_level, to_level, graph.node_xyz(first_hop.from)[2], graph.node_xyz(last_hop.to)[2]);
                let (maneuver, instruction, detail) = match (group.kind, &floor_change) {
                    (GroupKind::Connector(kind), Some(change)) => {
                        let noun = first_edge.name.clone().unwrap_or_else(|| connector_noun(kind));
                        let (ja_verb, en_way) = match change.direction {
                            VerticalDirection::Up => ("上がる", "up"),
                            VerticalDirection::Down => ("下りる", "down"),
                        };
                        let instruction = L10n::new(
                            format!("{}で{}へ{ja_verb}", noun.ja, change.to_short_name),
                            format!("Take {} {en_way} to {}", noun.en, change.to_short_name),
                        );
                        let detail = (kind == ConnectorKind::Elevator).then(|| {
                            let span = format!("{} → {}", change.from_short_name, change.to_short_name);
                            L10n::same(span)
                        });
                        connectors.push(ConnectorUse {
                            kind,
                            asset_id: asset_id.clone(),
                            from_level_id: change.from_level_id.clone(),
                            to_level_id: change.to_level_id.clone(),
                        });
                        (connector_maneuver(kind), instruction, detail)
                    }
                    (GroupKind::Connector(kind), None) => {
                        // A moving walkway or a level ramp: ridden or crossed without leaving the floor.
                        let noun = first_edge.name.clone().unwrap_or_else(|| connector_noun(kind));
                        let instruction = if kind == ConnectorKind::MovingWalkway {
                            L10n::new(format!("{}に乗る", noun.ja), format!("Ride {}", noun.en))
                        } else {
                            L10n::new(format!("{}を進む", noun.ja), format!("Take {}", noun.en))
                        };
                        (connector_maneuver(kind), instruction, Some(L10n::new("同じ階を進みます", "Stays on this floor")))
                    }
                    (_, change) => {
                        let to = change.as_ref().map_or_else(|| b.floor_name(to_level), |c| c.to_short_name.clone());
                        (Maneuver::Continue, L10n::new(format!("そのまま{to}へ進む"), format!("Continue through to {to}")), None)
                    }
                };
                steps.push(Step {
                    maneuver,
                    level_id: b.level_id(from_level),
                    floor_change,
                    instruction,
                    detail,
                    distance_m: group_len,
                    duration_s: group_s,
                    cumulative_m: b.cumulative[z],
                    point_range: (a as u32, z as u32),
                    from_node: first_hop.from,
                    from_node_id: graph.node_id(first_hop.from),
                    asset_id,
                    step_free,
                    outdoor: group_hops.iter().any(|h| graph.edge(h.edge).outdoor),
                    ic_only: false,
                    gate_direction: None,
                    turn_deg: None,
                });
            }
        }
        // Heading on leaving a gate or connector: its last horizontal run, if it has one.
        last_heading = b.heading(z, false, a, z);
    }

    let last_point = b.points.len() - 1;
    let destination_level = graph.node_level(route.destination);
    steps.push(Step {
        maneuver: Maneuver::Arrive,
        level_id: b.level_id(destination_level),
        floor_change: None,
        instruction: L10n::new(format!("{}に到着", labels.destination.ja), format!("Arrive at {}", labels.destination.en)),
        detail: None,
        distance_m: 0.0,
        duration_s: 0.0,
        cumulative_m: b.cumulative[last_point],
        point_range: (last_point as u32, last_point as u32),
        from_node: route.destination,
        from_node_id: graph.node_id(route.destination),
        asset_id: None,
        step_free: true,
        outdoor: false,
        ic_only: false,
        gate_direction: None,
        turn_deg: None,
    });

    let mut level_ids: Vec<String> = vec![b.level_id(origin_level)];
    for hop in hops {
        let id = b.level_id(graph.node_level(hop.to));
        if level_ids.last() != Some(&id) {
            level_ids.push(id);
        }
    }

    GuidedRoute {
        fence: route.fence,
        summary: Summary {
            distance_m: route.distance_m,
            duration_s: route.duration_s,
            level_ids,
            connectors,
            gates,
            outdoor_m: route.outdoor_m,
            step_free: route.step_free,
        },
        points: b.points,
        cumulative_m: b.cumulative,
        steps,
        destination: route.destination,
    }
}
