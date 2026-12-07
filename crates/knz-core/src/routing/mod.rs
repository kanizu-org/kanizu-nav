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
use graph::{arc_flag, AssetIdx, ConnectorKind, EdgeIdx, Graph, NodeIdx, ZoneIdx, LEGACY_PAID_ZONE, UNPAID_ZONE};
use overlay::{edge_flag, GraphOverlayMask, OverlayStatus};

use crate::package::LoadedPackage;
use crate::search::category::PoiCategory;
use crate::time::UnixMillis;

/// Clear width a wheelchair or stroller needs, applied to
/// [`Profile::StepFree`] unless the request overrides it.
pub const DEFAULT_STEP_FREE_WIDTH_M: f32 = 0.8;
/// Weight factor on outdoor edges under `prefer_indoor`.
pub const OUTDOOR_PENALTY: f32 = 5.0;
/// Upper bound on `staff_assistance_pois`.
pub const MAX_STAFF_POIS: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    /// Minimises walked metres.
    Shortest,
    /// Minimises seconds: connector speeds, one elevator wait per ride, gate penalties, congestion.
    Fastest,
    /// `Fastest`, restricted to step-free edges wide enough for a wheelchair.
    StepFree,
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
        self.min_width_m.unwrap_or(if self.profile == Profile::StepFree { DEFAULT_STEP_FREE_WIDTH_M } else { 0.0 })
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
}

impl std::fmt::Display for RouteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownNode(node) => write!(f, "node index {node} is not in this package's graph"),
        }
    }
}

impl std::error::Error for RouteError {}

fn spec_for(graph: &Graph, mask: &GraphOverlayMask, req: &RouteRequest) -> SearchSpec {
    let time_weighted = req.profile != Profile::Shortest;
    SearchSpec {
        time_weighted,
        require_step_free: req.profile == Profile::StepFree,
        min_width_m: req.min_width(),
        outdoor_factor: if req.prefer_indoor { OUTDOOR_PENALTY } else { 1.0 },
        block_bits: edge_flag::ANY_BLOCK,
        h_scale: if time_weighted { graph.h_scale_time * f64::from(mask.min_multiplier.min(1.0)) } else { graph.h_scale_len },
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

fn collect_route(graph: &Graph, mask: &GraphOverlayMask, scratch: &RouteScratch, req: &RouteRequest) -> (Vec<RouteHop>, RouteSummary, f64, bool, bool) {
    let mut hops = Vec::new();
    let (mut distance_m, mut duration_s, mut outdoor_m) = (0.0f64, 0.0f64, 0.0f64);
    let (mut step_free, mut width_unverified) = (true, false);
    // Whatever the search minimised, the reported time pays one wait per ride.
    let mut riding = false;
    for (from, arc_index) in scratch.path_arcs(req.to) {
        let arc = graph.forward.arcs[arc_index as usize];
        let edge = graph.edge(arc.edge);
        let hop_s = arc.seconds(riding) * mask.edge_multiplier[arc.edge as usize];
        riding = arc.flags & arc_flag::RIDE != 0;
        hops.push(RouteHop { edge: arc.edge, reversed: arc.flags & arc_flag::REVERSED != 0, from, to: arc.node, duration_s: hop_s });
        distance_m += f64::from(edge.cost_m);
        duration_s += f64::from(hop_s);
        if edge.outdoor {
            outdoor_m += f64::from(edge.cost_m);
        }
        step_free &= edge.step_free;
        width_unverified |= edge.width_m.is_none();
    }
    (hops, RouteSummary { distance_m, duration_s }, outdoor_m, step_free, width_unverified && req.min_width() > 0.0)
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
                let unblocked = SearchSpec { block_bits: 0, h_scale: 0.0, ..spec };
                if !search(&graph.forward, &graph.node_xyz, mask, &unblocked, scratch, req.from, Some(req.to)) {
                    strict = false;
                    spec.forbid_gates = false;
                }
            }
        }
    }
    set_allowed_zones(graph, scratch, req, req.fare_policy, strict, detour);
    if search(&graph.forward, &graph.node_xyz, mask, &spec, scratch, req.from, Some(req.to)) {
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
    let unblocked = SearchSpec { block_bits: 0, h_scale: 0.0, ..spec };
    search(&graph.forward, &graph.node_xyz, mask, &unblocked, scratch, req.from, None);
    if scratch.is_settled(req.to) {
        let (reference_hops, unblocked_reference, ..) = collect_route(graph, mask, scratch, req);
        let from_origin: Vec<bool> = (0..graph.node_count() as NodeIdx).map(|n| scratch.is_settled(n)).collect();
        search(&graph.reverse, &graph.node_xyz, mask, &unblocked, scratch, req.to, None);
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
        affected.sort_by(|a, b| b.on_preferred_route.cmp(&a.on_preferred_route).then_with(|| a.asset_id.cmp(&b.asset_id)));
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
        let non_step_free_alternative_available = search(&graph.forward, &graph.node_xyz, mask, &with_steps, scratch, req.from, Some(req.to));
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
        search(&graph.forward, &graph.node_xyz, mask, &spec, scratch, req.from, Some(req.to))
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
            let eta_s = scratch.cost(poi.node);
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
    desks.sort_by(|a, b| {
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
    let spec = SearchSpec { h_scale: 0.0, ..spec_for(graph, mask, req) };
    let flood = RouteRequest { to: req.from, ..*req };
    set_allowed_zones(graph, scratch, &flood, req.fare_policy, false, None);
    search(&graph.forward, &graph.node_xyz, mask, &spec, scratch, req.from, None);
    let mut costs = vec![f32::INFINITY; graph.node_count()];
    for node in scratch.settled() {
        costs[node as usize] = scratch.cost(node).unwrap_or(f64::INFINITY) as f32;
    }
    Ok(costs)
}
