//! Multi-profile routing over the CSR graph and the live overlay mask.
//!
//! # Safety contract (ADR-05)
//!
//! [`Profile::StepFree`] is a hard constraint. When no step-free path exists
//! the planner returns [`RouteOutcome::StepFreeBlockedByOutage`] or
//! [`RouteOutcome::NoRoute`] — it has no code path that relaxes the
//! constraint. A non-step-free alternative is only ever *reported as
//! existing*; the caller must ask for it with another profile.

pub mod graph;
pub mod overlay;
pub mod spatial;
pub mod walk;

mod astar;

use serde::{Deserialize, Serialize};

pub use astar::RouteScratch;
use astar::{admits, search, SearchSpec};
pub use graph::INTERMEDIATE_ELEVATOR_DWELL_S;
use graph::{arc_flag, AssetIdx, ConnectorKind, EdgeIdx, Graph, NodeIdx, ZoneIdx, LEGACY_PAID_ZONE, UNPAID_ZONE};
use overlay::{edge_flag, GraphOverlayMask, OverlayStatus};

use crate::package::LoadedPackage;
use crate::search::category::PoiCategory;
use crate::time::UnixMillis;

/// Clear width a wheelchair needs, applied to
/// [`Profile::StepFree`] unless the request overrides it.
pub const DEFAULT_STEP_FREE_WIDTH_M: f32 = 0.8;
/// Clear width a stroller or heavy luggage needs, applied to
/// [`Profile::Assisted`] unless the request overrides it.
pub const DEFAULT_ASSISTED_WIDTH_M: f32 = 0.75;
/// Stair effort multiplier applied to the objective under [`Profile::Assisted`].
pub const ASSISTED_STAIRS_FACTOR: f32 = 6.0;
/// Elevator boarding-wait scale applied to the objective under [`Profile::Assisted`].
/// Reported wall-clock ETA still charges the full physical wait.
pub const ASSISTED_ELEVATOR_WAIT_FACTOR: f32 = 0.7;
/// Weight factor on outdoor edges under `prefer_indoor`.
pub const OUTDOOR_PENALTY: f32 = 5.0;
/// Upper bound on `staff_assistance_pois`.
pub const MAX_STAFF_POIS: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    /// Minimises walked metres.
    Shortest,
    /// Minimises perceived-effort generalized time: connector speeds, MLIT 2026
    /// effort weights, one elevator wait per ride, gate penalties, congestion.
    /// Reported route and step durations remain physical wall-clock seconds.
    Fastest,
    /// `Fastest`, restricted to step-free edges wide enough for a wheelchair.
    StepFree,
    /// Stroller / heavy-luggage friendly: strongly avoids stairs (`6.0x` effort
    /// penalty), discounts elevator boarding wait in the objective (`0.7x`),
    /// and enforces a `0.75 m` default clear width while keeping escalators and
    /// last-resort stairs available (not a hard ADR-05 step-free filter).
    Assisted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FarePolicy {
    /// Never cut through a fare zone the trip neither starts nor ends in.
    /// A trip that starts and ends in the same zone stays inside it and
    /// crosses no fare gate; only disconnected islands of the legacy
    /// `"paid"` zone are joined through the unpaid concourse.
    #[default]
    AvoidUnrelatedZones,
    Ignore,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RouteRequest {
    pub from: NodeIdx,
    pub to: NodeIdx,
    pub profile: Profile,
    /// Weight outdoor edges ×[`OUTDOOR_PENALTY`]: stay under cover when it is cheap to.
    pub prefer_indoor: bool,
    /// Minimum clear width. `None` = profile default.
    pub min_width_m: Option<f32>,
    pub fare_policy: FarePolicy,
}

impl RouteRequest {
    pub fn new(from: NodeIdx, to: NodeIdx, profile: Profile) -> Self {
        Self { from, to, profile, prefer_indoor: false, min_width_m: None, fare_policy: FarePolicy::default() }
    }

    fn min_width(&self) -> f32 {
        self.min_width_m.unwrap_or(match self.profile {
            Profile::StepFree => DEFAULT_STEP_FREE_WIDTH_M,
            Profile::Assisted => DEFAULT_ASSISTED_WIDTH_M,
            Profile::Shortest | Profile::Fastest => 0.0,
        })
    }
}

/// Identifies the exact inputs a result was computed from.
///
/// Results and callbacks carry the fence of the session state that produced
/// them. After a package hot-swap or an overlay change the session's fence
/// moves on, and anything still carrying an older one is dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Fence {
    pub package_generation: u64,
    pub overlay_revision: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct RouteHop {
    pub edge: EdgeIdx,
    /// True when the edge is walked `to → from`.
    pub reversed: bool,
    pub from: NodeIdx,
    pub to: NodeIdx,
    /// Time-model seconds for this hop, including congestion. An elevator
    /// hop that continues a ride carries no second wait.
    pub duration_s: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Route {
    pub fence: Fence,
    pub profile: Profile,
    pub overlay: OverlayStatus,
    /// Outage data was not provably fresh when this route was computed.
    pub stale_overlay_warning: bool,
    pub origin: NodeIdx,
    pub destination: NodeIdx,
    /// Sum of `cost_m` along the route.
    pub distance_m: f64,
    /// Time-model seconds along the route, including congestion.
    pub duration_s: f64,
    pub outdoor_m: f64,
    /// Every hop is step-free (true for any `StepFree` route by construction).
    pub step_free: bool,
    /// A minimum width was requested and some hop does not state its width.
    pub width_unverified: bool,
    pub hops: Vec<RouteHop>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockSource {
    /// Reported by the server overlay.
    Server,
    /// Reported by the traveller this session.
    User,
    Both,
}

#[derive(Debug, Clone, Serialize)]
pub struct AffectedConnector {
    pub asset_id: String,
    pub connector: Option<ConnectorKind>,
    pub fare_gate: bool,
    pub lower_level_id: String,
    pub upper_level_id: String,
    pub source: BlockSource,
    /// The route that would be used if nothing were out of service runs through this asset.
    pub on_preferred_route: bool,
}

/// Somewhere to ask for help: a staffed ticket office or information desk.
#[derive(Debug, Clone, Serialize)]
pub struct StaffAssistancePoi {
    pub poi_id: String,
    pub name: crate::package::l10n::CompactL10n,
    pub category: PoiCategory,
    pub level_id: String,
    pub node_id: u32,
    /// Reachable from the origin without steps under the current outages.
    pub reachable_step_free: bool,
    /// Step-free travel time from the origin, when reachable.
    pub eta_s: Option<f64>,
    pub straight_line_m: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct RouteSummary {
    pub distance_m: f64,
    pub duration_s: f64,
}

/// Every step-free path is cut by an outage. No route is offered.
#[derive(Debug, Clone, Serialize)]
pub struct StepFreeBlocked {
    pub fence: Fence,
    pub overlay: OverlayStatus,
    pub stale_overlay_warning: bool,
    pub origin: NodeIdx,
    pub destination: NodeIdx,
    /// Out-of-service assets lying on at least one otherwise valid step-free
    /// path from origin to destination; preferred-route assets first.
    pub blocking_asset_ids: Vec<String>,
    pub affected_connectors: Vec<AffectedConnector>,
    /// Nearest first; step-free-reachable ones before the rest.
    pub staff_assistance_pois: Vec<StaffAssistancePoi>,
    /// The step-free route that exists when nothing is out of service.
    pub unblocked_reference: RouteSummary,
    /// A route with steps exists. Never returned implicitly: the traveller
    /// must opt in by requesting another profile.
    pub non_step_free_alternative_available: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoRouteReason {
    /// Origin and destination are not connected at all.
    Disconnected,
    /// Connected, but never without steps — outages are not the cause.
    StepFreeUnavailable,
    /// Outages cut every path this profile allows.
    BlockedByOutage,
    /// Width or fare-zone constraints cannot be met.
    ConstraintsUnsatisfiable,
}

#[derive(Debug, Clone, Serialize)]
pub struct NoRoute {
    pub fence: Fence,
    pub overlay: OverlayStatus,
    pub stale_overlay_warning: bool,
    pub origin: NodeIdx,
    pub destination: NodeIdx,
    pub reason: NoRouteReason,
    pub blocking_asset_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum RouteOutcome {
    Route(Route),
    StepFreeBlockedByOutage(StepFreeBlocked),
    NoRoute(NoRoute),
}

impl RouteOutcome {
    pub fn fence(&self) -> Fence {
        match self {
            Self::Route(r) => r.fence,
            Self::StepFreeBlockedByOutage(b) => b.fence,
            Self::NoRoute(n) => n.fence,
        }
    }

    pub fn stale_overlay_warning(&self) -> bool {
        match self {
            Self::Route(r) => r.stale_overlay_warning,
            Self::StepFreeBlockedByOutage(b) => b.stale_overlay_warning,
            Self::NoRoute(n) => n.stale_overlay_warning,
        }
    }

    pub fn route(&self) -> Option<&Route> {
        match self {
            Self::Route(r) => Some(r),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteError {
    /// A node index outside this package's graph.
    UnknownNode(NodeIdx),
    /// [`CostQuery::ToEach`] targets lie in different fare zones, so one
    /// flood cannot price them all the way [`plan`] would.
    MixedFareZones { first: NodeIdx, other: NodeIdx },
}

impl std::fmt::Display for RouteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownNode(node) => write!(f, "node index {node} is not in this package's graph"),
            Self::MixedFareZones { first, other } => write!(f, "targets {first} and {other} lie in different fare zones"),
        }
    }
}

impl std::error::Error for RouteError {}

fn spec_for(graph: &Graph, mask: &GraphOverlayMask, req: &RouteRequest) -> SearchSpec {
    let time_weighted = req.profile != Profile::Shortest;
    let assisted = req.profile == Profile::Assisted;
    // Heuristic admissibility & consistency proof for split `(h_xy, h_z)`:
    // For every directed arc `(u -> v)` with `dxy = hypot(dx, dy)` and `dz = |z_v - z_u|`,
    // `Graph::build` constructs `(h_time_xy, h_time_z)` in two passes so that
    // `h_time_xy * dxy + h_time_z * dz <= (time_s - board_s) * effort_factor` identically
    // on flat, vertical, and diagonal arcs alike. Under every time-weighted profile
    // (`Fastest`, `StepFree`, `Assisted`):
    // - `stairs_factor >= 1.0` (`6.0` for `Assisted`, `1.0` otherwise),
    // - `outdoor_factor >= 1.0` (`5.0` when `prefer_indoor`, `1.0` otherwise),
    // - `riding == true` adds `INTERMEDIATE_ELEVATOR_DWELL_S.min(board_s) >= 0.0`,
    // - `riding == false` adds `board_s * elevator_wait_factor >= 0.0` (`0.7 >= 0.0`),
    // so `arc_weight(u -> v) >= (time_s - board_s) * effort_factor * mult`.
    // Scaling both rates by `mask.min_multiplier.min(1.0)` preserves consistency via
    // 2D Euclidean + 1D vertical triangle inequalities. The exact same proof applies to
    // `(h_len_xy, h_len_z)` under `Profile::Shortest`.
    let (h_xy, h_z) = if time_weighted {
        let scale = f64::from(mask.min_multiplier.min(1.0));
        (graph.h_time_xy * scale, graph.h_time_z * scale)
    } else {
        (graph.h_len_xy, graph.h_len_z)
    };
    SearchSpec {
        time_weighted,
        require_step_free: req.profile == Profile::StepFree,
        min_width_m: req.min_width(),
        outdoor_factor: if req.prefer_indoor { OUTDOOR_PENALTY } else { 1.0 },
        stairs_factor: if assisted { ASSISTED_STAIRS_FACTOR } else { 1.0 },
        elevator_wait_factor: if assisted { ASSISTED_ELEVATOR_WAIT_FACTOR } else { 1.0 },
        block_bits: edge_flag::ANY_BLOCK,
        h_xy,
        h_z,
        forbid_gates: false,
    }
}

/// The zone a same-zone trip must stay in, when `req` is one.
fn same_zone(graph: &Graph, req: &RouteRequest, policy: FarePolicy) -> Option<ZoneIdx> {
    let zone = graph.node_zone(req.from);
    (policy == FarePolicy::AvoidUnrelatedZones && graph.zones().len() > 1 && graph.node_zone(req.to) == zone).then_some(zone)
}

/// True for the legacy catch-all paid zone, whose islands may be joined through the concourse.
fn is_legacy_paid(graph: &Graph, zone: ZoneIdx) -> bool {
    &*graph.zones()[zone as usize] == LEGACY_PAID_ZONE
}

/// Extra fare-zone permissions carried forward from an active route during a
/// mid-trip detour ([`crate::session::NavSession::reroute_avoiding_step`]).
#[derive(Debug, Clone, Default)]
pub(crate) struct DetourZones {
    pub zones: Vec<ZoneIdx>,
    pub allow_gates: bool,
}

/// Sets the zones `req` may walk in. `strict` keeps a same-zone trip inside its zone.
fn set_allowed_zones(graph: &Graph, scratch: &mut RouteScratch, req: &RouteRequest, policy: FarePolicy, strict: bool, detour: Option<&DetourZones>) {
    let zones = graph.zones().len();
    scratch.zone_allowed.clear();
    scratch.zone_allowed.resize(zones, policy == FarePolicy::Ignore);
    if policy == FarePolicy::AvoidUnrelatedZones {
        let strict_zone = same_zone(graph, req, policy).filter(|_| strict);
        let unpaid = strict_zone.is_none().then_some(UNPAID_ZONE);
        for zone in [unpaid, Some(graph.node_zone(req.from)), Some(graph.node_zone(req.to))].into_iter().flatten() {
            scratch.zone_allowed[zone as usize] = true;
        }
        if let Some(detour) = detour {
            for &zone in &detour.zones {
                if let Some(slot) = scratch.zone_allowed.get_mut(zone as usize) {
                    *slot = true;
                }
            }
        }
    }
}

/// The hops of a path from [`RouteScratch::path_arcs`], in travel order.
/// Whatever the search minimised, the reported time pays one wait per ride.
fn path_hops<'a>(graph: &'a Graph, mask: &'a GraphOverlayMask, path: &'a [(NodeIdx, u32)]) -> impl Iterator<Item = RouteHop> + 'a {
    let mut riding = false;
    path.iter().map(move |&(from, arc_index)| {
        let arc = graph.forward.arcs[arc_index as usize];
        let duration_s = arc.seconds(riding) * mask.edge_multiplier[arc.edge as usize];
        riding = arc.flags & arc_flag::RIDE != 0;
        RouteHop { edge: arc.edge, reversed: arc.flags & arc_flag::REVERSED != 0, from, to: arc.node, duration_s }
    })
}

/// Metres and seconds of `hop` added to `summary`, in the order [`collect_route`] adds them.
fn add_hop(graph: &Graph, summary: &mut RouteSummary, hop: &RouteHop) {
    summary.distance_m += f64::from(graph.edge(hop.edge).cost_m);
    summary.duration_s += f64::from(hop.duration_s);
}

fn collect_route(graph: &Graph, mask: &GraphOverlayMask, scratch: &RouteScratch, req: &RouteRequest) -> (Vec<RouteHop>, RouteSummary, f64, bool, bool) {
    let mut hops = Vec::new();
    let mut summary = RouteSummary { distance_m: 0.0, duration_s: 0.0 };
    let mut outdoor_m = 0.0f64;
    let (mut step_free, mut width_unverified) = (true, false);
    for hop in path_hops(graph, mask, &scratch.path_arcs(req.to)) {
        let edge = graph.edge(hop.edge);
        add_hop(graph, &mut summary, &hop);
        hops.push(hop);
        if edge.outdoor {
            outdoor_m += f64::from(edge.cost_m);
        }
        step_free &= edge.step_free;
        width_unverified |= edge.width_m.is_none();
    }
    (hops, summary, outdoor_m, step_free, width_unverified && req.min_width() > 0.0)
}

/// Sets the fare-zone rules [`plan`] uses for `req` and runs its search,
/// leaving the result in `scratch`. Returns whether `req.to` was reached,
/// the spec searched, and whether the trip was kept inside its own zone.
fn route_search(
    graph: &Graph,
    mask: &GraphOverlayMask,
    scratch: &mut RouteScratch,
    req: &RouteRequest,
    detour: Option<&DetourZones>,
) -> (bool, SearchSpec, bool) {
    let mut spec = spec_for(graph, mask, req);
    // A same-zone trip never leaves through one gate and re-enters through
    // another. Only islands of the legacy "paid" zone, disconnected inside
    // it, are joined through the concourse — or a mid-trip detour whose
    // active route was already permitted to cross another zone or fare gate.
    let mut strict = same_zone(graph, req, req.fare_policy).is_some();
    if strict {
        let zone = graph.node_zone(req.from);
        let detour_opens = detour.is_some_and(|d| d.allow_gates || d.zones.iter().any(|&z| z != zone));
        if detour_opens {
            strict = false;
            spec.forbid_gates = false;
        } else {
            spec.forbid_gates = true;
            set_allowed_zones(graph, scratch, req, req.fare_policy, true, None);
            if zone != UNPAID_ZONE && is_legacy_paid(graph, zone) {
                let unblocked = SearchSpec { block_bits: 0, h_xy: 0.0, h_z: 0.0, ..spec };
                if !search(&graph.forward, &graph.node_xyz, mask, &unblocked, scratch, req.from, &[req.to]) {
                    strict = false;
                    spec.forbid_gates = false;
                }
            }
        }
    }
    set_allowed_zones(graph, scratch, req, req.fare_policy, strict, detour);
    let found = search(&graph.forward, &graph.node_xyz, mask, &spec, scratch, req.from, &[req.to]);
    (found, spec, strict)
}

/// Plans a route for `req` against `pkg` and the live `mask`.
///
/// `now_unix_ms` only dates the overlay; the core never reads a clock.
pub fn plan(
    pkg: &LoadedPackage,
    mask: &GraphOverlayMask,
    scratch: &mut RouteScratch,
    req: &RouteRequest,
    now_unix_ms: UnixMillis,
) -> Result<RouteOutcome, RouteError> {
    plan_with_detour(pkg, mask, scratch, req, now_unix_ms, None)
}

/// [`plan`] with extra fare-zone permissions carried over from the active route
/// being detoured from.
pub(crate) fn plan_detour(
    pkg: &LoadedPackage,
    mask: &GraphOverlayMask,
    scratch: &mut RouteScratch,
    req: &RouteRequest,
    now_unix_ms: UnixMillis,
    detour: &DetourZones,
) -> Result<RouteOutcome, RouteError> {
    plan_with_detour(pkg, mask, scratch, req, now_unix_ms, Some(detour))
}

fn plan_with_detour(
    pkg: &LoadedPackage,
    mask: &GraphOverlayMask,
    scratch: &mut RouteScratch,
    req: &RouteRequest,
    now_unix_ms: UnixMillis,
    detour: Option<&DetourZones>,
) -> Result<RouteOutcome, RouteError> {
    let graph = pkg.graph();
    for node in [req.from, req.to] {
        if node as usize >= graph.node_count() {
            return Err(RouteError::UnknownNode(node));
        }
    }
    let fence = Fence { package_generation: pkg.generation(), overlay_revision: mask.revision() };
    let overlay = mask.status(now_unix_ms);
    let (found, spec, strict) = route_search(graph, mask, scratch, req, detour);
    if found {
        let (hops, summary, outdoor_m, step_free, width_unverified) = collect_route(graph, mask, scratch, req);
        return Ok(RouteOutcome::Route(Route {
            fence,
            profile: req.profile,
            overlay,
            stale_overlay_warning: overlay.stale,
            origin: req.from,
            destination: req.to,
            distance_m: summary.distance_m,
            duration_s: summary.duration_s,
            outdoor_m,
            step_free,
            width_unverified,
            hops,
        }));
    }

    // The failed search settled exactly the nodes reachable under the
    // constraints, with final costs. Read staff desks off it before the
    // scratch is reused.
    let staff = staff_assistance(pkg, scratch, req.from);

    // Same constraints, nothing out of service.
    let unblocked = SearchSpec { block_bits: 0, h_xy: 0.0, h_z: 0.0, ..spec };
    search(&graph.forward, &graph.node_xyz, mask, &unblocked, scratch, req.from, &[]);
    if scratch.is_settled(req.to) {
        let (reference_hops, unblocked_reference, ..) = collect_route(graph, mask, scratch, req);
        let from_origin: Vec<bool> = (0..graph.node_count() as NodeIdx).map(|n| scratch.is_settled(n)).collect();
        search(&graph.reverse, &graph.node_xyz, mask, &unblocked, scratch, req.to, &[]);
        let blocking = blocking_assets(graph, mask, &unblocked, scratch, &from_origin);

        let preferred: Vec<AssetIdx> = reference_hops.iter().map(|h| graph.edge(h.edge).asset).collect();
        let mut affected: Vec<AffectedConnector> = blocking
            .iter()
            .map(|&asset| {
                let info = graph.asset(asset);
                AffectedConnector {
                    asset_id: info.key.to_string(),
                    connector: info.connector,
                    fare_gate: info.fare_gate,
                    lower_level_id: pkg.levels().get(info.level_lo).level_id.clone(),
                    upper_level_id: pkg.levels().get(info.level_hi).level_id.clone(),
                    source: match (mask.is_server_blocked(asset), mask.is_user_blocked(asset)) {
                        (true, true) => BlockSource::Both,
                        (false, true) => BlockSource::User,
                        _ => BlockSource::Server,
                    },
                    on_preferred_route: preferred.contains(&asset),
                }
            })
            .collect();
        crate::sort::shell_sort_by(&mut affected, |a, b| b.on_preferred_route.cmp(&a.on_preferred_route).then_with(|| a.asset_id.cmp(&b.asset_id)));
        let blocking_asset_ids: Vec<String> = affected.iter().map(|a| a.asset_id.clone()).collect();

        if req.profile != Profile::StepFree {
            return Ok(RouteOutcome::NoRoute(NoRoute {
                fence,
                overlay,
                stale_overlay_warning: overlay.stale,
                origin: req.from,
                destination: req.to,
                reason: NoRouteReason::BlockedByOutage,
                blocking_asset_ids,
            }));
        }

        // Reported, never returned: does a route with steps exist right now?
        let with_steps = SearchSpec { require_step_free: false, min_width_m: 0.0, ..spec };
        let non_step_free_alternative_available = search(&graph.forward, &graph.node_xyz, mask, &with_steps, scratch, req.from, &[req.to]);
        return Ok(RouteOutcome::StepFreeBlockedByOutage(StepFreeBlocked {
            fence,
            overlay,
            stale_overlay_warning: overlay.stale,
            origin: req.from,
            destination: req.to,
            blocking_asset_ids,
            affected_connectors: affected,
            staff_assistance_pois: staff,
            unblocked_reference,
            non_step_free_alternative_available,
        }));
    }

    // Outages are not the cause. Find out which constraint is.
    let reachable = |spec: SearchSpec, policy: FarePolicy, scratch: &mut RouteScratch| {
        set_allowed_zones(graph, scratch, req, policy, strict, detour);
        search(&graph.forward, &graph.node_xyz, mask, &spec, scratch, req.from, &[req.to])
    };
    let with_steps = SearchSpec { require_step_free: false, min_width_m: 0.0, block_bits: 0, ..spec };
    let reason = if req.profile == Profile::StepFree && reachable(with_steps, req.fare_policy, scratch) {
        NoRouteReason::StepFreeUnavailable
    } else if reachable(SearchSpec { forbid_gates: false, ..with_steps }, FarePolicy::Ignore, scratch) {
        NoRouteReason::ConstraintsUnsatisfiable
    } else {
        NoRouteReason::Disconnected
    };
    Ok(RouteOutcome::NoRoute(NoRoute {
        fence,
        overlay,
        stale_overlay_warning: overlay.stale,
        origin: req.from,
        destination: req.to,
        reason,
        blocking_asset_ids: Vec::new(),
    }))
}

/// Blocked assets with an edge `u → v` where `u` is reachable from the origin
/// and `v` reaches the destination, both with nothing out of service.
/// `scratch` must hold the backward flood from the destination.
fn blocking_assets(graph: &Graph, mask: &GraphOverlayMask, unblocked: &SearchSpec, scratch: &RouteScratch, from_origin: &[bool]) -> Vec<AssetIdx> {
    let mut blocking = Vec::new();
    for asset in mask.blocked_assets() {
        let on_a_path = graph.asset_edges(asset).iter().any(|&edge| {
            let e = graph.edge(edge);
            [e.from, e.to].into_iter().any(|tail| {
                from_origin[tail as usize]
                    && graph.forward.out(tail).iter().any(|arc| {
                        arc.edge == edge && scratch.is_settled(arc.node) && admits(unblocked, &scratch.zone_allowed, mask.edge_flags[edge as usize], arc)
                    })
            })
        });
        if on_a_path {
            blocking.push(asset);
        }
    }
    blocking
}

/// Staffed desks, read off the search that just failed from `origin`.
fn staff_assistance(pkg: &LoadedPackage, scratch: &RouteScratch, origin: NodeIdx) -> Vec<StaffAssistancePoi> {
    let graph = pkg.graph();
    let here = graph.node_xyz(origin);
    let mut desks: Vec<StaffAssistancePoi> = pkg
        .pois()
        .staff_desks()
        .iter()
        .map(|&index| {
            let poi = pkg.pois().get(index);
            let eta_s = scratch.real(poi.node).map(|r| f64::from(r.seconds));
            let (dx, dy, dz) = (f64::from(poi.xyz[0] - here[0]), f64::from(poi.xyz[1] - here[1]), f64::from(poi.xyz[2] - here[2]));
            StaffAssistancePoi {
                poi_id: poi.id.clone(),
                name: poi.name.clone(),
                category: poi.category,
                level_id: pkg.levels().get(poi.level).level_id.clone(),
                node_id: graph.node_id(poi.node),
                reachable_step_free: eta_s.is_some(),
                eta_s,
                straight_line_m: (dx * dx + dy * dy + dz * dz).sqrt(),
            }
        })
        .collect();
    crate::sort::shell_sort_by(&mut desks, |a, b| {
        b.reachable_step_free
            .cmp(&a.reachable_step_free)
            .then_with(|| a.eta_s.unwrap_or(f64::MAX).total_cmp(&b.eta_s.unwrap_or(f64::MAX)))
            .then_with(|| a.straight_line_m.total_cmp(&b.straight_line_m))
            .then_with(|| a.poi_id.cmp(&b.poi_id))
    });
    desks.truncate(MAX_STAFF_POIS);
    desks
}

/// Travel cost from `origin` to every node under `req`'s profile and
/// constraints (`req.to` is ignored). `f32::INFINITY` marks unreachable
/// nodes. Seconds for time-weighted profiles, metres for `Shortest`.
pub fn costs_from(pkg: &LoadedPackage, mask: &GraphOverlayMask, scratch: &mut RouteScratch, req: &RouteRequest) -> Result<Vec<f32>, RouteError> {
    let graph = pkg.graph();
    if req.from as usize >= graph.node_count() {
        return Err(RouteError::UnknownNode(req.from));
    }
    let spec = SearchSpec { h_xy: 0.0, h_z: 0.0, ..spec_for(graph, mask, req) };
    let flood = RouteRequest { to: req.from, ..*req };
    set_allowed_zones(graph, scratch, &flood, req.fare_policy, false, None);
    search(&graph.forward, &graph.node_xyz, mask, &spec, scratch, req.from, &[]);
    let mut costs = vec![f32::INFINITY; graph.node_count()];
    for node in scratch.settled() {
        costs[node as usize] = scratch.real(node).map_or(f32::INFINITY, |r| if spec.time_weighted { r.seconds } else { r.metres });
    }
    Ok(costs)
}

/// The walks [`walk_costs`] prices.
#[derive(Debug, Clone, Copy)]
pub enum CostQuery<'a> {
    /// One origin, many targets in one fare zone: a single forward flood.
    ToEach { from: NodeIdx, targets: &'a [NodeIdx] },
    /// Many origins, one goal: one forward search per origin.
    FromEach { origins: &'a [NodeIdx], to: NodeIdx },
}

/// One row of a [`CostTable`]: a target of `ToEach` or an origin of
/// `FromEach`, with the real seconds and metres [`plan`] reports for that
/// pair, or `None` where `plan` returns no route.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct WalkCost {
    pub node: NodeIdx,
    pub cost: Option<RouteSummary>,
}

/// Rows in query order, with the fence and overlay freshness they were priced under.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CostTable {
    pub fence: Fence,
    pub rows: Vec<WalkCost>,
    pub stale_overlay: bool,
}

/// Prices `query` under `req`'s profile, width, indoor preference and fare
/// policy; `req.from` and `req.to` are ignored. Every row equals what
/// [`plan`] returns for its pair. The search runs forward only: its state is
/// `(node, riding)` and one-way connectors and gates are directed, so a
/// reversed flood would price lifts and escalators wrongly.
pub fn walk_costs(
    pkg: &LoadedPackage,
    mask: &GraphOverlayMask,
    scratch: &mut RouteScratch,
    query: CostQuery,
    req: &RouteRequest,
    now_unix_ms: UnixMillis,
) -> Result<CostTable, RouteError> {
    let graph = pkg.graph();
    let (one, many) = match query {
        CostQuery::ToEach { from, targets } => (from, targets),
        CostQuery::FromEach { origins, to } => (to, origins),
    };
    if let Some(&node) = std::iter::once(&one).chain(many).find(|&&n| n as usize >= graph.node_count()) {
        return Err(RouteError::UnknownNode(node));
    }
    let rows = match query {
        CostQuery::ToEach { from, targets } => to_each(graph, mask, scratch, &RouteRequest { from, ..*req }, targets)?,
        CostQuery::FromEach { origins, to } => {
            let mut path = Vec::new();
            origins
                .iter()
                .map(|&from| {
                    route_search(graph, mask, scratch, &RouteRequest { from, to, ..*req }, None);
                    WalkCost { node: from, cost: path_summary(graph, mask, scratch, to, &mut path) }
                })
                .collect()
        }
    };
    let fence = Fence { package_generation: pkg.generation(), overlay_revision: mask.revision() };
    Ok(CostTable { fence, rows, stale_overlay: mask.status(now_unix_ms).stale })
}

/// What [`collect_route`] would report for the last search's path to `to`,
/// or `None` when the search did not settle it. `path` is scratch space.
fn path_summary(graph: &Graph, mask: &GraphOverlayMask, scratch: &RouteScratch, to: NodeIdx, path: &mut Vec<(NodeIdx, u32)>) -> Option<RouteSummary> {
    if !scratch.is_settled(to) {
        return None;
    }
    scratch.path_arcs_into(to, path);
    let mut summary = RouteSummary { distance_m: 0.0, duration_s: 0.0 };
    for hop in path_hops(graph, mask, path) {
        add_hop(graph, &mut summary, &hop);
    }
    Some(summary)
}

/// [`plan`]'s search to every target at once: one goal-directed search per
/// set of fare-zone rules `plan` would choose, stopping once every target is
/// settled. The targets share a zone, so those rules differ only where a trip
/// inside the legacy paid zone cannot reach its target within its own island
/// and `plan` lets it cross the concourse.
fn to_each(graph: &Graph, mask: &GraphOverlayMask, scratch: &mut RouteScratch, req: &RouteRequest, targets: &[NodeIdx]) -> Result<Vec<WalkCost>, RouteError> {
    let mut rows: Vec<WalkCost> = targets.iter().map(|&node| WalkCost { node, cost: None }).collect();
    let Some(&first) = targets.first() else {
        return Ok(rows);
    };
    if let Some(&other) = targets.iter().find(|&&t| graph.node_zone(t) != graph.node_zone(first)) {
        return Err(RouteError::MixedFareZones { first, other });
    }
    let goals = |strict: &[bool], pass: bool| {
        let mut goals: Vec<NodeIdx> = targets.iter().zip(strict).filter(|&(_, &s)| s == pass).map(|(&t, _)| t).collect();
        goals.sort_unstable();
        goals.dedup();
        goals
    };
    let zone_req = RouteRequest { to: first, ..*req };
    let spec = spec_for(graph, mask, req);
    let mut path = Vec::new();
    // Per target: priced as a same-zone trip that crosses no gate.
    let mut strict = vec![same_zone(graph, &zone_req, req.fare_policy).is_some(); targets.len()];
    let zone = graph.node_zone(req.from);
    if strict[0] && zone != UNPAID_ZONE && is_legacy_paid(graph, zone) {
        set_allowed_zones(graph, scratch, &zone_req, req.fare_policy, true, None);
        let island = SearchSpec { block_bits: 0, h_xy: 0.0, h_z: 0.0, forbid_gates: true, ..spec };
        search(&graph.forward, &graph.node_xyz, mask, &island, scratch, req.from, &goals(&strict, true));
        for (strict, &target) in strict.iter_mut().zip(targets) {
            *strict = scratch.is_settled(target);
        }
    }
    for pass in [true, false] {
        let goals = goals(&strict, pass);
        if goals.is_empty() {
            continue;
        }
        set_allowed_zones(graph, scratch, &zone_req, req.fare_policy, pass, None);
        search(&graph.forward, &graph.node_xyz, mask, &SearchSpec { forbid_gates: pass, ..spec }, scratch, req.from, &goals);
        for (row, _) in rows.iter_mut().zip(&strict).filter(|&(_, &s)| s == pass) {
            row.cost = path_summary(graph, mask, scratch, row.node, &mut path);
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::{Anchor, EnuProjector, Frame};
    use crate::package::levels::Levels;
    use crate::package::manifest::Manifest;
    use crate::routing::graph::{effort_multiplier, HalfEdge, TimeModel};
    use serde_json::json;

    const ANCHOR: Anchor = Anchor { lon: 0.0, lat: 0.0, elev_m: 0.0 };

    fn build_graph(nodes: &[serde_json::Value], edges: &[serde_json::Value], time_model: TimeModel) -> Graph {
        let manifest = Manifest::parse(
            br#"{
                "schema_version":"1.0",
                "station_id":"unit-station",
                "anchor":{"lon":0.0,"lat":0.0,"elev_m":0.0},
                "floors":[
                    {"level_id":"b1f","ordinal":-1,"short_name":"B1F","z_m":-5.0,"glb_path":"b1f.glb"},
                    {"level_id":"1f","ordinal":0,"short_name":"1F","z_m":0.0,"glb_path":"1f.glb"},
                    {"level_id":"2f","ordinal":1,"short_name":"2F","z_m":5.0,"glb_path":"2f.glb"}
                ],
                "entries":{"network_graph":"g.json","poi_index":"p.json"}
            }"#,
        )
        .unwrap();
        let projector = EnuProjector::new(ANCHOR, Frame::StationLocalTp);
        let mut levels = Levels::from_floors(&manifest.floors).unwrap();
        let mut warnings = Vec::new();
        let bytes = serde_json::to_vec(&json!({
            "schema_version": "1.1",
            "nodes": nodes,
            "edges": edges,
        }))
        .unwrap();
        Graph::build("g.json", &bytes, &projector, &mut levels, time_model, &mut warnings).unwrap()
    }

    fn node_at(id: u32, x_m: f64, y_m: f64, level_id: &str, z_m: f64, kind: &str) -> serde_json::Value {
        // Near equator (lat = 0): 1 deg ~= 111319.490793 m in lon, ~110574.2758 m in lat.
        let lon = x_m / 111_319.490_793;
        let lat = y_m / 110_574.275_8;
        json!({ "id": id, "lon": lon, "lat": lat, "level_id": level_id, "z_m": z_m, "kind": kind })
    }

    fn run_route(graph: &Graph, mask: &GraphOverlayMask, req: &RouteRequest, zero_heuristic: bool) -> Option<(Vec<RouteHop>, RouteSummary, f64)> {
        let mut scratch = RouteScratch::new();
        let mut spec = spec_for(graph, mask, req);
        if zero_heuristic {
            spec.h_xy = 0.0;
            spec.h_z = 0.0;
        }
        set_allowed_zones(graph, &mut scratch, req, req.fare_policy, false, None);
        if !search(&graph.forward, &graph.node_xyz, mask, &spec, &mut scratch, req.from, &[req.to]) {
            return None;
        }
        let g = scratch.cost(req.to)?;
        let (hops, summary, ..) = collect_route(graph, mask, &scratch, req);
        Some((hops, summary, g))
    }

    #[test]
    fn half_edge_is_thirty_two_bytes_and_effort_multipliers_match_mlit_2026() {
        assert_eq!(std::mem::size_of::<HalfEdge>(), 32);

        assert_eq!(effort_multiplier(Some(ConnectorKind::Stairs), 5.0), 1.32);
        assert_eq!(effort_multiplier(Some(ConnectorKind::Stairs), 0.11), 1.32);
        assert_eq!(effort_multiplier(Some(ConnectorKind::Stairs), 0.10), 1.22);
        assert_eq!(effort_multiplier(Some(ConnectorKind::Stairs), 0.0), 1.22);
        assert_eq!(effort_multiplier(Some(ConnectorKind::Stairs), -0.10), 1.22);
        assert_eq!(effort_multiplier(Some(ConnectorKind::Stairs), -5.0), 1.22);

        assert_eq!(effort_multiplier(Some(ConnectorKind::Escalator), 5.0), 0.71);
        assert_eq!(effort_multiplier(Some(ConnectorKind::Escalator), 0.0), 0.71);
        assert_eq!(effort_multiplier(Some(ConnectorKind::Escalator), -5.0), 0.71);

        assert_eq!(effort_multiplier(Some(ConnectorKind::Ramp), 5.0), 1.10);
        assert_eq!(effort_multiplier(Some(ConnectorKind::Ramp), 0.11), 1.10);
        assert_eq!(effort_multiplier(Some(ConnectorKind::Ramp), 0.10), 1.0);
        assert_eq!(effort_multiplier(Some(ConnectorKind::Ramp), 0.0), 1.0);
        assert_eq!(effort_multiplier(Some(ConnectorKind::Ramp), -5.0), 1.0);

        for kind in [None, Some(ConnectorKind::Elevator), Some(ConnectorKind::MovingWalkway), Some(ConnectorKind::Other)] {
            assert_eq!(effort_multiplier(kind, 5.0), 1.0);
            assert_eq!(effort_multiplier(kind, 0.0), 1.0);
            assert_eq!(effort_multiplier(kind, -5.0), 1.0);
        }
    }

    #[test]
    fn fastest_prefers_parallel_escalator_over_up_stairs_with_honest_eta() {
        // Parallel 12 m flight rising dz = +5 m (sqrt(10.9087^2 + 5^2) = 12 m).
        let nodes = [node_at(1, 0.0, 0.0, "1f", 0.0, "landing"), node_at(2, 10.9087, 0.0, "2f", 5.0, "landing")];
        let edges = [
            json!({ "id": 10, "from": 1, "to": 2, "cost_m": 12.0, "step_free": false, "one_way": false, "connector": "stairs", "asset_id": "stairs-a" }),
            json!({ "id": 11, "from": 1, "to": 2, "cost_m": 12.0, "step_free": false, "one_way": true, "connector": "escalator", "asset_id": "esc-a" }),
        ];
        let graph = build_graph(&nodes, &edges, TimeModel::default());
        let mask = GraphOverlayMask::new(&graph);
        let (from, to) = (graph.node_index(1).unwrap(), graph.node_index(2).unwrap());

        for prefer_indoor in [false, true] {
            let req = RouteRequest { prefer_indoor, ..RouteRequest::new(from, to, Profile::Fastest) };
            let (hops, summary, g) = run_route(&graph, &mask, &req, false).unwrap();
            assert_eq!(hops.len(), 1);
            assert_eq!(graph.edge(hops[0].edge).connector, Some(ConnectorKind::Escalator));
            // Honest physical wall-clock ETA: 12 / 0.50 + 3.0 = 27.0 s (NOT 27.0 * 0.71 = 19.17 s).
            assert!((summary.duration_s - 27.0).abs() < 1e-3, "expected 27.0 s wall-clock ETA, got {}", summary.duration_s);
            assert!((f64::from(hops[0].duration_s) - 27.0).abs() < 1e-3);
            assert!((g - 27.0 * 0.71).abs() < 1e-3, "expected 19.17 s generalized effort, got {g}");
        }

        // Verify outdoor penalty stacks on top of effort_factor while duration_s stays honest.
        let outdoor_edges = [
            json!({ "id": 10, "from": 1, "to": 2, "cost_m": 12.0, "step_free": false, "one_way": false, "connector": "stairs", "indoor": true, "asset_id": "stairs-in" }),
            json!({ "id": 11, "from": 1, "to": 2, "cost_m": 12.0, "step_free": false, "one_way": true, "connector": "escalator", "indoor": false, "asset_id": "esc-out" }),
        ];
        let outdoor_graph = build_graph(&nodes, &outdoor_edges, TimeModel::default());
        let outdoor_mask = GraphOverlayMask::new(&outdoor_graph);
        let req_indoor = RouteRequest { prefer_indoor: true, ..RouteRequest::new(from, to, Profile::Fastest) };
        let (hops, summary, g) = run_route(&outdoor_graph, &outdoor_mask, &req_indoor, false).unwrap();
        assert_eq!(outdoor_graph.edge(hops[0].edge).connector, Some(ConnectorKind::Stairs), "indoor stairs must beat outdoor escalator under prefer_indoor");
        let expected_wall = 12.0 / 0.65;
        assert!((summary.duration_s - expected_wall).abs() < 1e-3);
        assert!((g - expected_wall * 1.32).abs() < 1e-3);
    }

    #[test]
    fn up_stairs_cost_more_than_down_stairs_and_short_stairs_beat_distant_escalator() {
        let nodes = [
            node_at(1, 0.0, 0.0, "1f", 0.0, "landing"),
            node_at(2, 10.9087, 0.0, "2f", 5.0, "landing"),
            node_at(3, 60.0, 0.0, "1f", 0.0, "landing"),
            node_at(4, 70.9087, 0.0, "2f", 5.0, "landing"),
        ];
        let edges = [
            // Direct 12 m stairs between 1 (1F) and 2 (2F).
            json!({ "id": 10, "from": 1, "to": 2, "cost_m": 12.0, "step_free": false, "one_way": false, "connector": "stairs", "asset_id": "stairs-direct" }),
            // Distant escalator: 60 m walk on 1F -> 12 m escalator -> 60 m walk on 2F.
            json!({ "id": 20, "from": 1, "to": 3, "cost_m": 60.0, "step_free": true, "one_way": false }),
            json!({ "id": 21, "from": 3, "to": 4, "cost_m": 12.0, "step_free": false, "one_way": true, "connector": "escalator", "asset_id": "esc-far" }),
            json!({ "id": 22, "from": 4, "to": 2, "cost_m": 60.0, "step_free": true, "one_way": false }),
        ];
        let graph = build_graph(&nodes, &edges, TimeModel::default());
        let mask = GraphOverlayMask::new(&graph);
        let (n1, n2) = (graph.node_index(1).unwrap(), graph.node_index(2).unwrap());

        let (up_hops, up_summary, up_g) = run_route(&graph, &mask, &RouteRequest::new(n1, n2, Profile::Fastest), false).unwrap();
        let (down_hops, down_summary, down_g) = run_route(&graph, &mask, &RouteRequest::new(n2, n1, Profile::Fastest), false).unwrap();

        // Short stairs beat the 120 m detour to the distant escalator.
        assert_eq!(up_hops.len(), 1);
        assert_eq!(graph.edge(up_hops[0].edge).connector, Some(ConnectorKind::Stairs));
        assert_eq!(down_hops.len(), 1);
        assert_eq!(graph.edge(down_hops[0].edge).connector, Some(ConnectorKind::Stairs));

        // Up-stairs (1.32x) has strictly higher objective cost than down-stairs (1.22x).
        let wall_s = 12.0 / 0.65;
        assert!((up_g - wall_s * 1.32).abs() < 1e-3, "up_g={up_g}");
        assert!((down_g - wall_s * 1.22).abs() < 1e-3, "down_g={down_g}");
        assert!(up_g > down_g);
        assert!(((up_g / down_g) - (1.32 / 1.22)).abs() < 1e-5);

        // Both directions report identical honest wall-clock ETA.
        assert!((up_summary.duration_s - wall_s).abs() < 1e-3);
        assert!((down_summary.duration_s - wall_s).abs() < 1e-3);
    }

    #[test]
    fn astar_heuristic_is_admissible_and_matches_dijkstra_on_mixed_multi_floor_graph() {
        let nodes = [
            // B1F (z = -5)
            node_at(1, 0.0, 0.0, "b1f", -5.0, "walk"),
            node_at(2, 20.0, 0.0, "b1f", -5.0, "elevator"),
            node_at(3, 40.0, 0.0, "b1f", -5.0, "walk"),
            // 1F (z = 0)
            node_at(4, 10.9087, 0.0, "1f", 0.0, "walk"),
            node_at(5, 20.0, 0.0, "1f", 0.0, "elevator"),
            node_at(6, 40.0, 0.0, "1f", 0.0, "walk"),
            node_at(7, 60.0, 0.0, "1f", 0.0, "walk"),
            // 2F (z = +5)
            node_at(8, 21.8174, 0.0, "2f", 5.0, "walk"),
            node_at(9, 20.0, 0.0, "2f", 5.0, "elevator"),
            node_at(10, 40.0, 0.0, "2f", 5.0, "walk"),
            node_at(11, 60.0, 0.0, "2f", 5.0, "walk"),
        ];
        let edges = [
            // Level corridors (cost_m >= straight-line distance)
            json!({ "id": 1, "from": 1, "to": 2, "cost_m": 20.0, "step_free": true, "one_way": false }),
            json!({ "id": 2, "from": 2, "to": 3, "cost_m": 20.0, "step_free": true, "one_way": false }),
            json!({ "id": 3, "from": 4, "to": 5, "cost_m": 10.0, "step_free": true, "one_way": false }),
            json!({ "id": 4, "from": 5, "to": 6, "cost_m": 20.0, "step_free": true, "one_way": false }),
            json!({ "id": 5, "from": 6, "to": 7, "cost_m": 20.0, "step_free": true, "one_way": false, "indoor": false }),
            json!({ "id": 6, "from": 8, "to": 9, "cost_m": 2.0, "step_free": true, "one_way": false }),
            json!({ "id": 7, "from": 9, "to": 10, "cost_m": 20.0, "step_free": true, "one_way": false }),
            json!({ "id": 8, "from": 10, "to": 11, "cost_m": 20.0, "step_free": true, "one_way": false }),
            // Stairs (B1F<->1F, 1F<->2F; straight-line distance = 12 m)
            json!({ "id": 10, "from": 1, "to": 4, "cost_m": 12.0, "step_free": false, "one_way": false, "connector": "stairs", "asset_id": "st-b1-1" }),
            json!({ "id": 11, "from": 4, "to": 8, "cost_m": 12.0, "step_free": false, "one_way": false, "connector": "stairs", "asset_id": "st-1-2" }),
            // Escalators (up and down; straight-line distance 1->4 and 4->8 = 12 m)
            json!({ "id": 20, "from": 1, "to": 4, "cost_m": 12.0, "step_free": false, "one_way": true, "connector": "escalator", "asset_id": "esc-up-1" }),
            json!({ "id": 21, "from": 4, "to": 8, "cost_m": 12.0, "step_free": false, "one_way": true, "connector": "escalator", "asset_id": "esc-up-2" }),
            json!({ "id": 22, "from": 10, "to": 6, "cost_m": 12.0, "step_free": false, "one_way": true, "connector": "escalator", "asset_id": "esc-dn-1" }),
            // Ramps (step-free, uphill 1.10x, downhill 1.0x)
            json!({ "id": 30, "from": 3, "to": 6, "cost_m": 30.0, "step_free": true, "one_way": false, "connector": "ramp", "asset_id": "ramp-b1-1" }),
            json!({ "id": 31, "from": 7, "to": 11, "cost_m": 30.0, "step_free": true, "one_way": false, "connector": "ramp", "asset_id": "ramp-1-2" }),
            // 3-stop continuous elevator shaft (B1F <-> 1F <-> 2F)
            json!({ "id": 40, "from": 2, "to": 5, "cost_m": 5.0, "step_free": true, "one_way": false, "connector": "elevator", "asset_id": "ev-shaft" }),
            json!({ "id": 41, "from": 5, "to": 9, "cost_m": 5.0, "step_free": true, "one_way": false, "connector": "elevator", "asset_id": "ev-shaft" }),
        ];

        // Test both default TimeModel and a fast-escalator TimeModel where escalator effort/dxy
        // is strictly below walk rate (0.80 s/m), actively constraining h_time_xy.
        let fast_esc = TimeModel { escalator_mps: 1.0, escalator_boarding_s: 0.0, ..TimeModel::default() };
        for (idx, model) in [TimeModel::default(), fast_esc].into_iter().enumerate() {
            let graph = build_graph(&nodes, &edges, model);
            assert!(graph.h_time_xy > 0.0);
            if idx == 0 {
                // Default model: flat walk gives ~0.80 s/m horizontal and vertical elevator gives ~1.0 s/m vertical.
                assert!(graph.h_time_xy > 0.79 && graph.h_time_xy < 0.81, "h_time_xy={}", graph.h_time_xy);
                assert!(graph.h_time_z > 0.99 && graph.h_time_z < 1.01, "h_time_z={}", graph.h_time_z);
            } else {
                // Fast escalator (12 * 0.71 / 10.9087 ≈ 0.7810 s/m) strictly constrains h_time_xy below walk rate.
                assert!(graph.h_time_xy < 0.79 && graph.h_time_xy > 0.77, "expected escalator 0.71x to bound h_time_xy, got {}", graph.h_time_xy);
            }
            let mask = GraphOverlayMask::new(&graph);
            let n = graph.node_count() as NodeIdx;
            for (profile, prefer_indoor) in [
                (Profile::Shortest, false),
                (Profile::Shortest, true),
                (Profile::Fastest, false),
                (Profile::Fastest, true),
                (Profile::StepFree, false),
                (Profile::Assisted, false),
                (Profile::Assisted, true),
            ] {
                for from in 0..n {
                    for to in 0..n {
                        let req = RouteRequest { prefer_indoor, ..RouteRequest::new(from, to, profile) };
                        let astar_res = run_route(&graph, &mask, &req, false);
                        let dijkstra_res = run_route(&graph, &mask, &req, true);
                        match (astar_res, dijkstra_res) {
                            (Some((_, _, a_g)), Some((_, _, d_g))) => {
                                let a = graph.node_xyz(from);
                                let b = graph.node_xyz(to);
                                let dxy = ((f64::from(a[0] - b[0])).powi(2) + (f64::from(a[1] - b[1])).powi(2)).sqrt();
                                let dz = f64::from(a[2] - b[2]).abs();
                                let (h_xy, h_z) =
                                    if profile == Profile::Shortest { (graph.h_len_xy, graph.h_len_z) } else { (graph.h_time_xy, graph.h_time_z) };
                                let h = dxy * h_xy + dz * h_z;
                                assert!(h <= d_g + 1e-6, "heuristic inadmissible for {from}->{to} ({profile:?}): h={h} > d_g={d_g}");
                                assert!((a_g - d_g).abs() < 1e-4, "A* {a_g} != Dijkstra {d_g} for {from}->{to} ({profile:?})");
                            }
                            (None, None) => {}
                            (a, d) => panic!("reachability mismatch for {from}->{to}: astar={a:?} vs dijkstra={d:?}"),
                        }
                    }
                }
            }

            // Confirm continuous 3-stop elevator ride (2 -> 5 -> 9) pays elevator_overhead_s = 30.0 once
            // plus INTERMEDIATE_ELEVATOR_DWELL_S = 6.0 for the intermediate stop at 1F in both g and ETA.
            let (ev_b1, ev_2f) = (graph.node_index(2).unwrap(), graph.node_index(9).unwrap());
            let (_, ev_summary, ev_g) = run_route(&graph, &mask, &RouteRequest::new(ev_b1, ev_2f, Profile::StepFree), false).unwrap();
            let expected_ev = 5.0 + 30.0 + 5.0 + f64::from(INTERMEDIATE_ELEVATOR_DWELL_S); // 10 s travel + 30 s overhead + 6 s dwell = 46 s
            assert!((ev_summary.duration_s - expected_ev).abs() < 1e-3, "ev_summary={}", ev_summary.duration_s);
            assert!((ev_g - expected_ev).abs() < 1e-3, "ev_g={ev_g}");
        }
    }

    #[test]
    fn step_free_hard_blocks_stairs_and_escalators_and_weights_uphill_ramps() {
        let nodes = [node_at(1, 0.0, 0.0, "1f", 0.0, "landing"), node_at(2, 20.0, 0.0, "2f", 5.0, "landing")];
        // Even if stairs and escalators are mislabelled step_free: true, ADR-05 hard-blocks them.
        let stepped_only = [
            json!({ "id": 10, "from": 1, "to": 2, "cost_m": 12.0, "step_free": true, "one_way": false, "connector": "stairs", "asset_id": "stairs-bad" }),
            json!({ "id": 11, "from": 1, "to": 2, "cost_m": 12.0, "step_free": true, "one_way": false, "connector": "escalator", "asset_id": "esc-bad" }),
        ];
        let blocked_graph = build_graph(&nodes, &stepped_only, TimeModel::default());
        let blocked_mask = GraphOverlayMask::new(&blocked_graph);
        let (n1, n2) = (blocked_graph.node_index(1).unwrap(), blocked_graph.node_index(2).unwrap());
        assert!(run_route(&blocked_graph, &blocked_mask, &RouteRequest::new(n1, n2, Profile::StepFree), false).is_none());
        assert!(run_route(&blocked_graph, &blocked_mask, &RouteRequest::new(n2, n1, Profile::StepFree), false).is_none());

        // Add a step-free ramp alongside the stairs and escalator: StepFree uses only the ramp,
        // applying 1.10x generalized effort uphill vs 1.0x downhill while reporting honest wall-clock ETA.
        let with_ramp = [
            stepped_only[0].clone(),
            stepped_only[1].clone(),
            json!({ "id": 12, "from": 1, "to": 2, "cost_m": 25.0, "step_free": true, "one_way": false, "connector": "ramp", "asset_id": "ramp-main" }),
        ];
        let ramp_graph = build_graph(&nodes, &with_ramp, TimeModel::default());
        let ramp_mask = GraphOverlayMask::new(&ramp_graph);
        let (up_hops, up_summary, up_g) = run_route(&ramp_graph, &ramp_mask, &RouteRequest::new(n1, n2, Profile::StepFree), false).unwrap();
        let (dn_hops, dn_summary, dn_g) = run_route(&ramp_graph, &ramp_mask, &RouteRequest::new(n2, n1, Profile::StepFree), false).unwrap();

        assert_eq!(ramp_graph.edge(up_hops[0].edge).connector, Some(ConnectorKind::Ramp));
        assert_eq!(ramp_graph.edge(dn_hops[0].edge).connector, Some(ConnectorKind::Ramp));
        let wall_s = 25.0 / 1.0; // ramp_mps = 1.0
        assert!((up_summary.duration_s - wall_s).abs() < 1e-3);
        assert!((dn_summary.duration_s - wall_s).abs() < 1e-3);
        assert!((up_g - wall_s * 1.10).abs() < 1e-3, "up_g={up_g}");
        assert!((dn_g - wall_s * 1.0).abs() < 1e-3, "dn_g={dn_g}");
    }
}
