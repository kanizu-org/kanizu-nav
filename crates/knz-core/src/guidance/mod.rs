//! Turn-by-turn guidance: a route's hops compressed into the handful of
//! decisions a traveller actually makes, with bilingual text.
//!
//! Text here is plain localized strings; shaping, line breaking and Dynamic
//! Type belong to the platform (ADR-02). Every step also carries the
//! structured fields the text was built from, so a host UI can render its
//! own wording.

pub mod tracker;

use serde::Serialize;

use crate::package::l10n::CompactL10n;
use crate::package::levels::LevelIdx;
use crate::package::manifest::L10n;
use crate::package::LoadedPackage;
use crate::routing::graph::{AssetIdx, ConnectorKind, DoorHint, DoorSide, EdgeIdx, Graph, NodeIdx, ZoneIdx, NO_ASSET, UNPAID_ZONE};
use crate::routing::{Fence, Profile, Route, RouteHop};

/// Heading changes below this are "keep going".
const STRAIGHT_BELOW_DEG: f32 = 35.0;
/// Up to here a turn is "slight".
const SLIGHT_BELOW_DEG: f32 = 60.0;
/// Beyond this it is a U-turn.
const UTURN_ABOVE_DEG: f32 = 150.0;
/// A walking leg shorter than this is not worth its own instruction for gentle turns.
const MIN_LEG_M: f64 = 7.0;
/// Sharp orthogonal / vestibule turns (`|turn| >= SLIGHT_BELOW_DEG`) are kept down to this leg length.
const VESTIBULE_MIN_LEG_M: f64 = 2.5;
/// Maximum path separation (metres) between opposite-sign micro-turns collapsed as a zigzag.
const ZIGZAG_MAX_SPAN_M: f64 = 3.5;
/// Maximum net heading change (degrees) for opposite-sign micro-turns to collapse as a zigzag.
const ZIGZAG_MAX_NET_DEG: f32 = 25.0;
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
    /// Between two distinct paid fare zones.
    Transfer,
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
    /// Authored name of the fare gate or connector this step uses
    /// (`edges[].name`), or the destination of an arrival, for landmark phrasing. The step's `instruction`
    /// already carries it for the step list.
    #[serde(skip)]
    pub name: Option<CompactL10n>,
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

/// One vertical transition along a guided route: one or more consecutive
/// vertical connector hops (`stairs`, `escalator`, `elevator`, `ramp`)
/// unioned into a single source of truth for `knz_nav::Trip` and
/// cutaway transition planning.
#[derive(Debug, Clone, Serialize)]
pub struct RouteTransition {
    /// Indices into [`GuidedRoute::steps`] covered by this transition.
    pub step_indices: Vec<usize>,
    /// External graph edge IDs (`Edge.id`) traversed by this transition.
    pub edge_ids: Vec<u32>,
    /// Authored or derived asset IDs used by this transition (in order, deduplicated).
    pub asset_ids: Vec<String>,
    /// Authored graph edge `key`s along this transition's hops (in order, deduplicated).
    #[serde(skip)]
    pub edge_keys: Vec<String>,
    /// Primary asset index in [`Graph::assets`], or [`NO_ASSET`].
    #[serde(skip)]
    pub primary_asset: AssetIdx,
    pub kind: ConnectorKind,
    pub direction: VerticalDirection,
    #[serde(skip)]
    pub from_level: LevelIdx,
    #[serde(skip)]
    pub to_level: LevelIdx,
    pub from_level_id: String,
    pub to_level_id: String,
    /// Inclusive range of [`GuidedRoute::points`] covered by this transition.
    pub point_range: (u32, u32),
    /// Cumulative route metres at the transition entry and exit.
    pub start_m: f64,
    pub end_m: f64,
    /// Total time-model duration (seconds) across the transition's hops.
    pub duration_s: f64,
    /// Boarding / call-wait overhead (seconds) paid on entry (e.g. 30 s for elevators).
    pub boarding_s: f64,
    /// Entry/exit door orientation hint when authored (direction-adjusted for reversed hops).
    pub door_hint: Option<DoorHint>,
    /// Outward exit axis in compass degrees clockwise from north (`0 = N, 90 = E`), when known.
    pub exit_bearing_deg: Option<f32>,
    /// Ordered stop levels for elevators (`from_level` → intermediate stops → `to_level`).
    #[serde(skip)]
    pub stop_levels: Vec<LevelIdx>,
    /// Number of consecutive connector flights unioned into this transition.
    pub flight_count: u8,
}

impl RouteTransition {
    pub fn from_short_name<'a>(&self, levels: &'a crate::package::levels::Levels) -> &'a str {
        &levels.get(levels.canonical(self.from_level)).short_name
    }

    pub fn to_short_name<'a>(&self, levels: &'a crate::package::levels::Levels) -> &'a str {
        &levels.get(levels.canonical(self.to_level)).short_name
    }

    pub fn stop_names(&self, levels: &crate::package::levels::Levels) -> Vec<String> {
        self.stop_levels.iter().map(|&l| levels.get(levels.canonical(l)).short_name.clone()).collect()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GuidedRoute {
    pub fence: Fence,
    pub points: Vec<RoutePoint>,
    /// Cumulative 3D length at each polyline vertex.
    pub cumulative_m: Vec<f64>,
    pub steps: Vec<Step>,
    pub summary: Summary,
    /// Unioned vertical connector transitions along the route.
    pub transitions: Vec<RouteTransition>,
    pub destination: NodeIdx,
    /// Graph edge index for each hop (`RoutePoint::hop` indexes into this).
    #[serde(skip)]
    pub hop_edges: Vec<EdgeIdx>,
    /// Time-model seconds for each hop (including congestion; continuing rides waive boarding).
    #[serde(skip)]
    pub hop_durations_s: Vec<f32>,
    /// Boarding / wait seconds for each hop (paid on the first hop of an elevator ride).
    #[serde(skip)]
    pub hop_boarding_s: Vec<f32>,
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

/// Converts an ENU math angle (0 = east, CCW positive) to a compass bearing
/// (degrees clockwise from north, 0 = N, 90 = E).
pub(crate) fn enu_to_bearing_deg(enu_deg: f32) -> f32 {
    (90.0 - enu_deg).rem_euclid(360.0)
}

fn is_vertical_connector(kind: ConnectorKind) -> bool {
    matches!(kind, ConnectorKind::Stairs | ConnectorKind::Escalator | ConnectorKind::Elevator | ConnectorKind::Ramp)
}

fn door_side_angle(side: DoorSide) -> i16 {
    match side {
        DoorSide::Front => 0,
        DoorSide::Right => 90,
        DoorSide::Rear => 180,
        DoorSide::Left => 270,
    }
}

fn angle_to_door_side(deg: i16) -> DoorSide {
    match deg.rem_euclid(360) {
        0 => DoorSide::Front,
        90 => DoorSide::Right,
        180 => DoorSide::Rear,
        _ => DoorSide::Left,
    }
}

/// The door hint for the direction travelled, with the exit side relative
/// to the door the traveller boards through (`entry` is then `Front`), which
/// is how [`elevator_exit_bearing_deg`] reads it.
///
/// A one-sided hint walked backwards says which door the traveller leaves
/// by but not where it is relative to the one they board through, so it
/// yields no exit side: no hint beats "doors open behind you" at a
/// single-door cab.
fn oriented_door_hint(hint: DoorHint, reversed: bool) -> DoorHint {
    let (board, leave) = if reversed { (hint.exit, hint.entry) } else { (hint.entry, hint.exit) };
    match (board, leave) {
        (Some(board), Some(leave)) => {
            DoorHint { entry: Some(DoorSide::Front), exit: Some(angle_to_door_side(door_side_angle(leave) - door_side_angle(board))) }
        }
        (Some(_), None) => DoorHint { entry: Some(DoorSide::Front), exit: None },
        // Authored forward without an entry side: the cab's front is the boarding door.
        (None, leave) if !reversed => DoorHint { entry: None, exit: leave },
        (None, _) => DoorHint { entry: None, exit: None },
    }
}

/// Compass bearing (`0 = N, 90 = E`) back to an ENU math angle.
fn bearing_to_enu_deg(bearing_deg: f32) -> f32 {
    (90.0 - bearing_deg).rem_euclid(360.0)
}

fn elevator_exit_bearing_deg(approach_bearing_deg: f32, exit_side: DoorSide) -> f32 {
    // Traveller steps into the cab along `approach_bearing_deg` and turns to face the entry door.
    let facing_entry = (approach_bearing_deg + 180.0).rem_euclid(360.0);
    match exit_side {
        DoorSide::Front => facing_entry,
        DoorSide::Rear => approach_bearing_deg.rem_euclid(360.0),
        DoorSide::Left => (facing_entry - 90.0).rem_euclid(360.0),
        DoorSide::Right => (facing_entry + 90.0).rem_euclid(360.0),
    }
}

fn elevator_stops(pkg: &LoadedPackage, asset: AssetIdx, from_level: LevelIdx, to_level: LevelIdx, direction: VerticalDirection) -> Vec<LevelIdx> {
    let levels = pkg.levels();
    let from_canon = levels.canonical(from_level);
    let to_canon = levels.canonical(to_level);
    if asset == NO_ASSET {
        return vec![from_canon, to_canon];
    }
    let graph = pkg.graph();
    let mut stops: Vec<LevelIdx> = Vec::new();
    for &edge_idx in graph.asset_edges(asset) {
        let edge = graph.edge(edge_idx);
        for node in [edge.from, edge.to] {
            let canon = levels.canonical(graph.node_level(node));
            if !stops.contains(&canon) {
                stops.push(canon);
            }
        }
    }
    if !stops.contains(&from_canon) {
        stops.push(from_canon);
    }
    if !stops.contains(&to_canon) {
        stops.push(to_canon);
    }
    // Small stop list (typically 2–10 floors): simple insertion sort avoids
    // monomorphising a full `u16` quicksort in `knz-core` at `opt-level = 3`.
    for i in 1..stops.len() {
        let mut j = i;
        while j > 0 {
            let za = levels.get(stops[j - 1]).z_m;
            let zb = levels.get(stops[j]).z_m;
            let swap = match direction {
                VerticalDirection::Up => zb < za,
                VerticalDirection::Down => zb > za,
            };
            if !swap {
                break;
            }
            stops.swap(j - 1, j);
            j -= 1;
        }
    }
    let from_pos = stops.iter().position(|&l| l == from_canon);
    let to_pos = stops.iter().position(|&l| l == to_canon);
    match (from_pos, to_pos) {
        (Some(lo), Some(hi)) if lo <= hi => stops[lo..=hi].to_vec(),
        (Some(lo), Some(hi)) => stops[hi..=lo].iter().rev().copied().collect(),
        _ => vec![from_canon, to_canon],
    }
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

/// Standard Japanese station stair riser height (metres) for step-count estimates.
const STAIR_RISER_M: f64 = 0.165;
/// Maximum walk between a gate and a vertical connector for a post-gate lookahead cue.
const POST_GATE_SHORT_HOP_M: f64 = 10.0;
/// Upper clear-width bound (metres) below which [`Profile::StepFree`] steps
/// emit a tight-clearance advisory.
const TIGHT_CLEARANCE_MAX_M: f32 = 0.90;

fn is_generic_destination(target: &L10n) -> bool {
    target.ja == "目的地" && target.en == "your destination"
}

fn append_detail(base: Option<L10n>, mut extra: L10n) -> L10n {
    match base {
        Some(mut b) => {
            if b.ja.ends_with("です") || b.ja.ends_with("します") {
                b.ja.push('。');
            } else {
                b.ja.push('・');
            }
            b.ja.push_str(&extra.ja);
            b.en.push_str(" · ");
            let bytes = extra.en.as_bytes();
            if bytes.first().is_some_and(u8::is_ascii_uppercase) && bytes.get(1).is_some_and(u8::is_ascii_lowercase) {
                extra.en[..1].make_ascii_lowercase();
            }
            b.en.push_str(&extra.en);
            b
        }
        None => extra,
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
        let ja = format!("{ja_lead}{}まで{distance}m進む", target.ja);
        let en = if is_generic_destination(target) {
            format!("{en_lead} {distance} m to {}", target.en)
        } else {
            let en_landmark_lead = match maneuver {
                Maneuver::TurnLeft => "Turn left toward",
                Maneuver::TurnRight => "Turn right toward",
                Maneuver::SlightLeft => "Bear left toward",
                Maneuver::SlightRight => "Bear right toward",
                Maneuver::UTurn => "Make a U-turn toward",
                _ if first => "Head toward",
                _ => "Continue to",
            };
            format!("{en_landmark_lead} {} ({distance} m)", target.en)
        };
        L10n::new(ja, en)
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

    /// Graph node at polyline vertex `v`, or `None` when `v` is an intermediate `via` waypoint.
    fn vertex_node(&self, v: usize) -> Option<NodeIdx> {
        if v == 0 {
            return self.hops.first().map(|h| h.from);
        }
        let h = self.points[v].hop as usize;
        (self.hop_end.get(h).copied() == Some(v)).then(|| self.hops[h].to)
    }

    /// Count of distinct same-floor walkable (non-connector) neighbor nodes of `node`,
    /// capped at `3` since bend suppression only distinguishes `<= 2` from `>= 3`.
    fn same_floor_walk_degree(&self, node: NodeIdx) -> usize {
        let levels = self.pkg.levels();
        let level = self.graph.node_level(node);
        let mut neighbors = [0u32; 3];
        let mut count = 0usize;
        for (edge_idx, other) in self.graph.node_edges(node) {
            if other == node {
                continue;
            }
            if self.graph.edge(edge_idx).connector.is_some() || !levels.same_floor(level, self.graph.node_level(other)) {
                continue;
            }
            if !neighbors[..count].contains(&other) {
                neighbors[count] = other;
                count += 1;
                if count == 3 {
                    return 3;
                }
            }
        }
        count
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

    /// Adjacent fare zones and direction across a gate group.
    fn classify_gate(&self, group: &Group) -> (Option<GateDirection>, Option<ZoneIdx>, Option<ZoneIdx>) {
        let zone_before = self.hops[..group.hops.start]
            .iter()
            .rev()
            .map(|h| self.graph.edge(h.edge))
            .find(|e| !e.fare_gate)
            .map(|e| e.zone)
            .or_else(|| {
                let mut first_gate = group.hops.start;
                while first_gate > 0 && self.graph.edge(self.hops[first_gate - 1].edge).fare_gate {
                    first_gate -= 1;
                }
                Some(self.graph.node_zone(self.hops[first_gate].from))
                    .filter(|&z| z != UNPAID_ZONE)
                    .or_else(|| self.hops[first_gate..group.hops.start].iter().rev().map(|h| self.graph.edge(h.edge).zone).find(|&z| z != UNPAID_ZONE))
            });
        let zone_after = self.hops[group.hops.end..]
            .iter()
            .map(|h| self.graph.edge(h.edge))
            .find(|e| !e.fare_gate)
            .map(|e| e.zone)
            .or_else(|| {
                let mut last_gate = group.hops.end - 1;
                while last_gate + 1 < self.hops.len() && self.graph.edge(self.hops[last_gate + 1].edge).fare_gate {
                    last_gate += 1;
                }
                Some(self.graph.node_zone(self.hops[last_gate].to))
                    .filter(|&z| z != UNPAID_ZONE)
                    .or_else(|| self.hops[group.hops.end..=last_gate].iter().map(|h| self.graph.edge(h.edge).zone).find(|&z| z != UNPAID_ZONE))
            });
        let dir = match (zone_before, zone_after) {
            (Some(b), Some(a)) if b != UNPAID_ZONE && a != UNPAID_ZONE && b != a => Some(GateDirection::Transfer),
            (_, Some(after)) => Some(if after == UNPAID_ZONE { GateDirection::Exit } else { GateDirection::Enter }),
            (Some(before), None) => Some(if before == UNPAID_ZONE { GateDirection::Enter } else { GateDirection::Exit }),
            (None, None) => None,
        };
        (dir, zone_before, zone_after)
    }

    /// True when leaving `paid_a` through gate group `gi` crosses only unpaid segments
    /// before entering a different paid zone `paid_b`.
    fn is_out_of_gate_transfer_exit(&self, groups: &[Group], gi: usize, paid_a: ZoneIdx) -> bool {
        if paid_a == UNPAID_ZONE {
            return false;
        }
        let mut seen_unpaid = false;
        for next_group in &groups[gi + 1..] {
            if next_group.kind == GroupKind::Gate {
                let (dir, next_before, next_after) = self.classify_gate(next_group);
                if !seen_unpaid {
                    if dir == Some(GateDirection::Exit) && next_before == Some(paid_a) {
                        continue;
                    }
                    return false;
                }
                return dir == Some(GateDirection::Enter) && next_after.is_some_and(|paid_b| paid_b != UNPAID_ZONE && paid_b != paid_a);
            }
            if self.hops[next_group.hops.clone()].iter().any(|h| self.graph.edge(h.edge).zone != UNPAID_ZONE) {
                return false;
            }
            seen_unpaid = true;
        }
        false
    }

    /// Lookahead note when a gate is immediately followed (`<= 10 m` walk or zero walk)
    /// by a vertical connector changing storeys.
    fn post_gate_connector_lookahead(&self, groups: &[Group], gi: usize) -> Option<L10n> {
        let next = groups.get(gi + 1)?;
        let conn = match next.kind {
            GroupKind::Connector(_) => next,
            GroupKind::Walk => {
                let walk_a = self.hop_start(next.hops.start);
                let walk_z = self.hop_end[next.hops.end - 1];
                if self.cumulative[walk_z] - self.cumulative[walk_a] > POST_GATE_SHORT_HOP_M {
                    return None;
                }
                let after = groups.get(gi + 2)?;
                if !matches!(after.kind, GroupKind::Connector(_)) {
                    return None;
                }
                after
            }
            _ => return None,
        };
        let GroupKind::Connector(kind) = conn.kind else { return None };
        if !is_vertical_connector(kind) {
            return None;
        }
        let first_hop = self.hops[conn.hops.start];
        let last_hop = self.hops[conn.hops.end - 1];
        let from_level = self.graph.node_level(first_hop.from);
        let to_level = self.graph.node_level(last_hop.to);
        if self.pkg.levels().same_floor(from_level, to_level) {
            return None;
        }
        let edge = self.graph.edge(first_hop.edge);
        let noun = edge.name.as_ref().map(CompactL10n::to_l10n).unwrap_or_else(|| connector_noun(kind));
        let to_floor = self.floor_name(to_level);
        Some(L10n::new(format!("通過後すぐ{}（{to_floor}へ）", noun.ja), format!("Take {} to {to_floor} right past the gate", noun.en)))
    }

    /// What the walk before `group` is heading for.
    fn target_name(&self, group: Option<&Group>, destination: &L10n) -> L10n {
        let Some(group) = group else { return destination.clone() };
        let edge = self.graph.edge(self.hops[group.hops.start].edge);
        match group.kind {
            GroupKind::Gate => edge.name.as_ref().map(CompactL10n::to_l10n).unwrap_or_else(|| {
                if self.classify_gate(group).0 == Some(GateDirection::Transfer) {
                    L10n::new("乗り換え改札", "the transfer gate")
                } else {
                    L10n::new("改札", "the ticket gate")
                }
            }),
            GroupKind::Connector(kind) => edge.name.as_ref().map(CompactL10n::to_l10n).unwrap_or_else(|| connector_noun(kind)),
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

    /// Sub-slice of `group_hops` whose polyline segments overlap vertex range `(s, e)`.
    fn leg_hops(&self, group_hops: std::ops::Range<usize>, s: usize, e: usize) -> &[RouteHop] {
        let mut lo = group_hops.end;
        let mut hi = group_hops.start;
        for idx in group_hops {
            if self.hop_end[idx] > s && self.hop_start(idx) < e {
                lo = lo.min(idx);
                hi = hi.max(idx + 1);
            }
        }
        if lo < hi {
            &self.hops[lo..hi]
        } else {
            &[]
        }
    }

    /// Tight-clearance advisory when `Profile::StepFree` traverses a known finite
    /// clear width strictly below [`TIGHT_CLEARANCE_MAX_M`] (0.90 m).
    fn tight_clearance_note(&self, step_free_profile: bool, hops: &[RouteHop], is_gate: bool) -> Option<L10n> {
        if !step_free_profile {
            return None;
        }
        let min_w = hops
            .iter()
            .filter_map(|h| self.graph.edge(h.edge).width_m)
            .filter(|&w| w.is_finite() && w > 0.0 && w < TIGHT_CLEARANCE_MAX_M)
            .reduce(f32::min)?;
        let cm = (min_w * 100.0).round() as u32;
        let ja = if is_gate { format!("幅がやや狭め（{cm}cm）") } else { format!("通路幅がやや狭め（{cm}cm）") };
        Some(L10n::new(ja, format!("Tight clearance ({cm} cm)")))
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
        name: None,
    }];

    let step_free_profile = route.profile == Profile::StepFree;
    let mut last_heading: Option<f32> = None;
    let mut exit_heading: Option<f32> = None;
    let mut connectors: Vec<ConnectorUse> = Vec::new();
    let mut transitions: Vec<RouteTransition> = Vec::new();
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
                // Cut the run at real corners so each card is one decision:
                // 1. Collect candidate turn vertices (`|turn| >= STRAIGHT_BELOW_DEG`).
                let mut candidates: Vec<(usize, f32)> = Vec::new();
                for i in a + 1..z {
                    let (Some(into), Some(out_of)) = (b.heading(i, false, a, z), b.heading(i, true, a, z)) else { continue };
                    let turn = turn_between(into, out_of);
                    if turn.abs() >= STRAIGHT_BELOW_DEG {
                        candidates.push((i, turn));
                    }
                }
                // 2. Collapse opposite-sign zigzag micro-turns (`< 3.5 m` apart, net `< 25°`).
                let mut filtered: Vec<(usize, f32)> = Vec::with_capacity(candidates.len());
                for (i, turn) in candidates {
                    if let Some(&(prev_i, prev_turn)) = filtered.last() {
                        if b.cumulative[i] - b.cumulative[prev_i] < ZIGZAG_MAX_SPAN_M
                            && prev_turn * turn < 0.0
                            && (prev_turn + turn).abs() < ZIGZAG_MAX_NET_DEG
                        {
                            filtered.pop();
                            continue;
                        }
                    }
                    filtered.push((i, turn));
                }
                // 3. Suppress slight (`35°–60°`) bends on unbranched (`degree <= 2` / `via`)
                //    corridors, and allow sharp (`>= 60°`) vestibule turns down to 2.5 m.
                let mut cuts = vec![a];
                for (i, turn) in filtered {
                    let is_slight = turn.abs() < SLIGHT_BELOW_DEG;
                    if is_slight && b.vertex_node(i).is_none_or(|node| b.same_floor_walk_degree(node) <= 2) {
                        continue;
                    }
                    let min_leg = if is_slight { MIN_LEG_M } else { VESTIBULE_MIN_LEG_M };
                    let since_cut = b.cumulative[i] - b.cumulative[*cuts.last().expect("seeded")];
                    let remaining = b.cumulative[z] - b.cumulative[i];
                    if since_cut >= min_leg && remaining >= min_leg {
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
                    let leg_hops = b.leg_hops(group.hops.clone(), s, e);
                    let base_detail = outdoor.then(|| L10n::new("屋外を通ります", "Outdoors"));
                    let detail = match b.tight_clearance_note(step_free_profile, leg_hops, false) {
                        Some(note) => Some(append_detail(base_detail, note)),
                        None => base_detail,
                    };
                    steps.push(Step {
                        maneuver,
                        level_id: b.level_id(b.points[s].level),
                        floor_change: None,
                        instruction: walk_instruction(maneuver, metres(distance_m), &target, reaches_target, steps.len() == 1),
                        detail,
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
                        name: None,
                    });
                    last_heading = b.heading(e, false, s, e).or(heading);
                }
                continue;
            }
            GroupKind::Gate => {
                gates += 1;
                let (gate_direction, zone_before, _) = b.classify_gate(group);
                let name = first_edge.name.as_ref().map(CompactL10n::to_l10n).unwrap_or_else(|| {
                    if gate_direction == Some(GateDirection::Transfer) {
                        L10n::new("乗り換え改札", "the transfer gate")
                    } else {
                        L10n::new("改札", "the ticket gate")
                    }
                });
                let out_of_gate = gate_direction == Some(GateDirection::Exit) && zone_before.is_some_and(|pa| b.is_out_of_gate_transfer_exit(&groups, gi, pa));
                let base_detail = match (first_edge.ic_only, gate_direction, out_of_gate) {
                    (true, Some(GateDirection::Transfer), _) => Some(L10n::new("ICカード専用・乗り換え改札", "IC-card-only transfer gate")),
                    (false, Some(GateDirection::Transfer), _) => Some(L10n::new("路線間の乗り換え改札", "Transfer gate between lines")),
                    (true, Some(GateDirection::Exit), true) => Some(L10n::new(
                        "ICカード専用・改札外乗り換え（一度出場）",
                        "IC cards only · out-of-gate transfer (exit and re-enter)",
                    )),
                    (false, Some(GateDirection::Exit), true) => {
                        Some(L10n::new("改札外乗り換え（一度出場）", "Out-of-gate transfer (exit and re-enter)"))
                    }
                    (true, _, _) => Some(L10n::new("ICカード専用改札", "IC cards only")),
                    (false, Some(GateDirection::Enter), _) => Some(L10n::new("改札内へ入場", "Enter the paid area")),
                    (false, Some(GateDirection::Exit), false) => Some(L10n::new("改札外へ出場", "Exit the paid area")),
                    (false, None, _) => None,
                };
                let detail = match b.post_gate_connector_lookahead(&groups, gi) {
                    Some(lookahead) => Some(append_detail(base_detail, lookahead)),
                    None => base_detail,
                };
                let detail = match b.tight_clearance_note(step_free_profile, group_hops, true) {
                    Some(note) => Some(append_detail(detail, note)),
                    None => detail,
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
                    name: first_edge.name.clone(),
                });
            }
            GroupKind::Connector(_) | GroupKind::LevelWalk => {
                let (from_z, to_z) = (graph.node_xyz(first_hop.from)[2], graph.node_xyz(last_hop.to)[2]);
                let floor_change = b.floor_change(from_level, to_level, from_z, to_z);
                let (maneuver, instruction, detail) = match (group.kind, &floor_change) {
                    (GroupKind::Connector(kind), Some(change)) => {
                        let noun = first_edge.name.as_ref().map(CompactL10n::to_l10n).unwrap_or_else(|| connector_noun(kind));
                        let (ja_verb, en_way) = match change.direction {
                            VerticalDirection::Up => ("上がる", "up"),
                            VerticalDirection::Down => ("下りる", "down"),
                        };
                        let instruction = L10n::new(
                            format!("{}で{}へ{ja_verb}", noun.ja, change.to_short_name),
                            format!("Take {} {en_way} to {}", noun.en, change.to_short_name),
                        );
                        let mut detail = (kind == ConnectorKind::Elevator).then(|| {
                            let span = format!("{} → {}", change.from_short_name, change.to_short_name);
                            L10n::same(span)
                        });
                        if kind == ConnectorKind::Stairs {
                            let dz_m = (f64::from(to_z) - f64::from(from_z)).abs();
                            if dz_m >= 0.5 {
                                let risers = (dz_m / STAIR_RISER_M).round().max(1.0) as u32;
                                detail = Some(append_detail(detail, L10n::new(format!("約{risers}段"), format!("~{risers} steps"))));
                            }
                        }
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
                        let noun = first_edge.name.as_ref().map(CompactL10n::to_l10n).unwrap_or_else(|| connector_noun(kind));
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
                let detail = match b.tight_clearance_note(step_free_profile, group_hops, false) {
                    Some(note) => Some(append_detail(detail, note)),
                    None => detail,
                };
                let step_idx = steps.len();
                steps.push(Step {
                    maneuver,
                    level_id: b.level_id(from_level),
                    floor_change: floor_change.clone(),
                    instruction,
                    detail,
                    distance_m: group_len,
                    duration_s: group_s,
                    cumulative_m: b.cumulative[z],
                    point_range: (a as u32, z as u32),
                    from_node: first_hop.from,
                    from_node_id: graph.node_id(first_hop.from),
                    asset_id: asset_id.clone(),
                    step_free,
                    outdoor: group_hops.iter().any(|h| graph.edge(h.edge).outdoor),
                    ic_only: false,
                    gate_direction: None,
                    turn_deg: None,
                    name: first_edge.name.clone(),
                });

                if let (GroupKind::Connector(kind), Some(change)) = (group.kind, floor_change) {
                    if is_vertical_connector(kind) {
                        let edge_ids: Vec<u32> = group_hops.iter().map(|h| graph.edge(h.edge).id).collect();
                        let mut edge_keys: Vec<String> = Vec::new();
                        for key in group_hops.iter().filter_map(|h| graph.edge(h.edge).key.as_deref()) {
                            if !edge_keys.iter().any(|k| k == key) {
                                edge_keys.push(key.to_owned());
                            }
                        }
                        let primary_asset = first_edge.asset;
                        let mut step_assets: Vec<String> = Vec::new();
                        for h in group_hops {
                            let e = graph.edge(h.edge);
                            if e.asset != NO_ASSET {
                                let key = graph.asset(e.asset).key.to_string();
                                if !step_assets.contains(&key) {
                                    step_assets.push(key);
                                }
                            }
                        }
                        if step_assets.is_empty() {
                            if let Some(id) = asset_id {
                                step_assets.push(id);
                            }
                        }
                        let door_hint = {
                            let first_hint = first_edge.door_hint.map(|h| oriented_door_hint(h, first_hop.reversed));
                            let last_edge = graph.edge(last_hop.edge);
                            let last_hint = last_edge.door_hint.map(|h| oriented_door_hint(h, last_hop.reversed));
                            match (first_hint, last_hint) {
                                (Some(f), Some(l)) => Some(DoorHint { entry: f.entry, exit: l.exit.or(f.exit) }),
                                (Some(h), None) | (None, Some(h)) => Some(h),
                                (None, None) => None,
                            }
                        };
                        // Authored edge bearing, then the door hint turned by the approach
                        // heading (elevators), then the connector's own last horizontal run.
                        let exit_bearing_deg = graph.edge(last_hop.edge).exit_bearing_deg(last_hop.reversed).or_else(|| {
                            if kind == ConnectorKind::Elevator {
                                let approach = b.heading(a, false, 0, a).or(last_heading).map(enu_to_bearing_deg)?;
                                door_hint.and_then(|h| h.exit).map(|side| elevator_exit_bearing_deg(approach, side))
                            } else {
                                b.heading(z, false, a, z).map(enu_to_bearing_deg)
                            }
                        });
                        exit_heading = exit_bearing_deg.map(bearing_to_enu_deg);
                        let stop_levels = if kind == ConnectorKind::Elevator {
                            elevator_stops(pkg, primary_asset, from_level, to_level, change.direction)
                        } else {
                            vec![pkg.levels().canonical(from_level), pkg.levels().canonical(to_level)]
                        };
                        let boarding_s = f64::from(first_edge.boarding_s);
                        let start_m = b.cumulative[a];
                        let end_m = b.cumulative[z];

                        // Union consecutive vertical connector steps of the same kind and direction
                        // (e.g. chained escalators or multi-flight stairs with distinct assets).
                        // Elevators only union when they share the same physical car asset so two
                        // distinct elevators keep their separate boarding_s / Waiting stages.
                        let can_union = transitions.last().is_some_and(|prev| {
                            prev.kind == kind
                                && prev.direction == change.direction
                                && prev.step_indices.last().copied() == Some(step_idx - 1)
                                && (kind != ConnectorKind::Elevator || (primary_asset != NO_ASSET && prev.primary_asset == primary_asset))
                        });
                        if can_union {
                            let prev = transitions.last_mut().expect("checked");
                            prev.step_indices.push(step_idx);
                            prev.edge_ids.extend(edge_ids);
                            for key in edge_keys {
                                if !prev.edge_keys.contains(&key) {
                                    prev.edge_keys.push(key);
                                }
                            }
                            for id in step_assets {
                                if !prev.asset_ids.contains(&id) {
                                    prev.asset_ids.push(id);
                                }
                            }
                            prev.to_level = to_level;
                            prev.to_level_id = change.to_level_id;
                            prev.point_range.1 = z as u32;
                            prev.end_m = end_m;
                            prev.duration_s += group_s;
                            if door_hint.is_some() {
                                prev.door_hint = match (prev.door_hint, door_hint) {
                                    (Some(p), Some(n)) => Some(DoorHint { entry: p.entry, exit: n.exit.or(p.exit) }),
                                    (None, Some(n)) => Some(n),
                                    (p, None) => p,
                                };
                            }
                            if exit_bearing_deg.is_some() {
                                prev.exit_bearing_deg = exit_bearing_deg;
                            }
                            for lvl in stop_levels {
                                if prev.stop_levels.last().copied() != Some(lvl) {
                                    prev.stop_levels.push(lvl);
                                }
                            }
                            prev.flight_count = prev.flight_count.saturating_add(1);
                        } else {
                            transitions.push(RouteTransition {
                                step_indices: vec![step_idx],
                                edge_ids,
                                asset_ids: step_assets,
                                edge_keys,
                                primary_asset,
                                kind,
                                direction: change.direction,
                                from_level,
                                to_level,
                                from_level_id: change.from_level_id,
                                to_level_id: change.to_level_id,
                                point_range: (a as u32, z as u32),
                                start_m,
                                end_m,
                                duration_s: group_s,
                                boarding_s,
                                door_hint,
                                exit_bearing_deg,
                                stop_levels,
                                flight_count: 1,
                            });
                        }
                    }
                }
            }
        }
        // Heading on leaving a gate or connector: the vertical exit axis when
        // known (an elevator has no horizontal run of its own), else its last
        // horizontal run.
        last_heading = exit_heading.take().or_else(|| b.heading(z, false, a, z));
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
        name: Some(CompactL10n::from(&labels.destination)),
    });

    let mut level_ids: Vec<String> = vec![b.level_id(origin_level)];
    for hop in hops {
        let id = b.level_id(graph.node_level(hop.to));
        if level_ids.last() != Some(&id) {
            level_ids.push(id);
        }
    }

    let mut hop_edges = Vec::with_capacity(hops.len());
    let mut hop_durations_s = Vec::with_capacity(hops.len());
    let mut hop_boarding_s = Vec::with_capacity(hops.len());
    let mut prev_elevator_asset = NO_ASSET;
    for hop in hops {
        let edge = graph.edge(hop.edge);
        let continues_ride = edge.connector == Some(ConnectorKind::Elevator) && edge.asset != NO_ASSET && edge.asset == prev_elevator_asset;
        hop_edges.push(hop.edge);
        hop_durations_s.push(hop.duration_s);
        hop_boarding_s.push(if continues_ride { 0.0 } else { edge.boarding_s });
        prev_elevator_asset = if edge.connector == Some(ConnectorKind::Elevator) { edge.asset } else { NO_ASSET };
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
        transitions,
        destination: route.destination,
        hop_edges,
        hop_durations_s,
        hop_boarding_s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oriented_door_hint_computes_reversed_pairs_by_angle() {
        let rev = |entry, exit| oriented_door_hint(DoorHint { entry: Some(entry), exit: Some(exit) }, true);
        // Same-door & through-cab
        assert_eq!(rev(DoorSide::Front, DoorSide::Front).exit, Some(DoorSide::Front));
        assert_eq!(rev(DoorSide::Front, DoorSide::Rear).exit, Some(DoorSide::Rear));
        assert_eq!(rev(DoorSide::Rear, DoorSide::Front).exit, Some(DoorSide::Rear));
        // Opposite side doors
        assert_eq!(rev(DoorSide::Left, DoorSide::Right).exit, Some(DoorSide::Rear));
        assert_eq!(rev(DoorSide::Right, DoorSide::Left).exit, Some(DoorSide::Rear));
        // 90-degree pairs
        assert_eq!(rev(DoorSide::Front, DoorSide::Left).exit, Some(DoorSide::Right));
        assert_eq!(rev(DoorSide::Front, DoorSide::Right).exit, Some(DoorSide::Left));
        assert_eq!(rev(DoorSide::Left, DoorSide::Front).exit, Some(DoorSide::Left));
        assert_eq!(rev(DoorSide::Right, DoorSide::Front).exit, Some(DoorSide::Right));
        assert_eq!(rev(DoorSide::Rear, DoorSide::Left).exit, Some(DoorSide::Left));
        assert_eq!(rev(DoorSide::Rear, DoorSide::Right).exit, Some(DoorSide::Right));
        assert_eq!(rev(DoorSide::Left, DoorSide::Rear).exit, Some(DoorSide::Right));
        assert_eq!(rev(DoorSide::Right, DoorSide::Rear).exit, Some(DoorSide::Left));
        // Every two-sided hint boards through the `Front` it is measured from.
        assert_eq!(rev(DoorSide::Left, DoorSide::Right).entry, Some(DoorSide::Front));
    }

    #[test]
    fn oriented_door_hint_forward_is_relative_to_the_boarding_door() {
        let fwd = |entry, exit| oriented_door_hint(DoorHint { entry, exit }, false);
        let front = Some(DoorSide::Front);
        // The common authored forms are unchanged.
        assert_eq!(fwd(front, Some(DoorSide::Rear)), DoorHint { entry: front, exit: Some(DoorSide::Rear) });
        assert_eq!(fwd(front, front), DoorHint { entry: front, exit: front });
        assert_eq!(fwd(front, Some(DoorSide::Left)), DoorHint { entry: front, exit: Some(DoorSide::Left) });
        // A cab boarded on its left side and left on its right is a through cab.
        assert_eq!(fwd(Some(DoorSide::Left), Some(DoorSide::Right)), DoorHint { entry: front, exit: Some(DoorSide::Rear) });
        assert_eq!(fwd(Some(DoorSide::Rear), Some(DoorSide::Left)), DoorHint { entry: front, exit: Some(DoorSide::Right) });
        // Only the boarding side: the exit stays unknown.
        assert_eq!(fwd(Some(DoorSide::Left), None), DoorHint { entry: front, exit: None });
        // Only the exit side: read against the cab's front, as authored.
        assert_eq!(fwd(None, Some(DoorSide::Rear)), DoorHint { entry: None, exit: Some(DoorSide::Rear) });
        assert_eq!(fwd(None, None), DoorHint { entry: None, exit: None });
    }

    #[test]
    fn oriented_door_hint_reversed_single_door_never_guesses_an_exit_side() {
        let rev = |entry, exit| oriented_door_hint(DoorHint { entry, exit }, true);
        // Authored exit only: walked backwards the traveller boards through it and
        // the door they leave by is unknown.
        assert_eq!(rev(None, Some(DoorSide::Rear)), DoorHint { entry: Some(DoorSide::Front), exit: None });
        assert_eq!(rev(None, Some(DoorSide::Left)), DoorHint { entry: Some(DoorSide::Front), exit: None });
        // Authored entry only: they leave by it, relative to an unknown boarding door.
        for side in [DoorSide::Front, DoorSide::Rear, DoorSide::Left, DoorSide::Right] {
            assert_eq!(rev(Some(side), None), DoorHint { entry: None, exit: None }, "{side:?}");
        }
        assert_eq!(rev(None, None), DoorHint { entry: None, exit: None });
        // A single-door cab authored in full keeps its one door both ways.
        assert_eq!(rev(Some(DoorSide::Front), Some(DoorSide::Front)), DoorHint { entry: Some(DoorSide::Front), exit: Some(DoorSide::Front) });
    }

    #[test]
    fn bearing_round_trip() {
        for b in [0.0f32, 45.0, 90.0, 180.0, 270.0, 359.0] {
            let back = enu_to_bearing_deg(bearing_to_enu_deg(b));
            assert!((back - b).abs() < 1e-3, "{b} -> {back}");
        }
    }
}
