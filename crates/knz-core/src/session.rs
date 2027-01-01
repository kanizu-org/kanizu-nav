//! Navigation session: one pinned package, its live overlay, and the fence
//! that keeps asynchronous consumers honest.
//!
//! # Pinning and hot-swap (ADR-02)
//!
//! A [`NavSession`] owns an `Arc<LoadedPackage>`. While the session lives,
//! the archive mapping it routes over cannot be unmapped, whatever the
//! [`PackageSlot`] is doing. A package update is loaded as a new
//! `LoadedPackage` (new generation) and swapped into the slot; sessions
//! already running finish on the package they started with, and the next
//! session picks up the new one.
//!
//! A long-lived session takes an update without being rebuilt:
//! [`NavSession::stage_package_update`] parks the new package beside the
//! trip in progress, and [`NavSession::commit_staged_package`] swaps it in
//! between trips.
//!
//! # Fencing
//!
//! Every result carries a [`Fence`] `(package_generation, overlay_revision)`.
//! A consumer holding a result checks [`NavSession::is_current`] (or routes
//! callbacks through a [`FenceTracker`]) and drops anything computed against
//! a package or overlay that has since been replaced.

use std::sync::{Arc, Mutex, RwLock};

use crate::guidance::{self, GuidedRoute, Labels, Step};
use crate::package::LoadedPackage;
use crate::routing::graph::{Graph, NodeIdx, ZoneIdx};
use crate::routing::overlay::{GraphOverlayMask, Overlay, OverlayError, OverlayReport, OverlayStatus};
use crate::routing::walk::{self, PoiCostCache, PoiWalk, WalkKey, WalkOrigin};
use crate::routing::{self, CostQuery, CostTable, DetourZones, Fence, Route, RouteError, RouteOutcome, RouteRequest, RouteScratch};
use crate::search::category::{summarize_categories, CategoriesSummary};
use crate::search::{SearchHit, SearchQuery};
use crate::time::UnixMillis;

pub struct NavSession {
    pkg: Arc<LoadedPackage>,
    mask: GraphOverlayMask,
    scratch: RouteScratch,
    /// Per-POI walks from recent origins (`search.nearest`, ranked search).
    walks: PoiCostCache,
    /// A newer package waiting for the next session boundary.
    staged: Option<Arc<LoadedPackage>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetourError {
    /// The step uses no connector or gate, so there is nothing to block.
    NoAssetOnStep,
    StepOutOfRange(usize),
    UnknownAsset(String),
    /// The guided route was computed against a different package or overlay.
    StaleRoute {
        route: Fence,
        current: Fence,
    },
    Route(RouteError),
}

impl std::fmt::Display for DetourError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoAssetOnStep => write!(f, "this step has no connector or gate to block"),
            Self::StepOutOfRange(index) => write!(f, "step index {index} is out of range"),
            Self::UnknownAsset(id) => write!(f, "asset {id:?} is not in this package"),
            Self::StaleRoute { route, current } => write!(f, "route fence {route:?} is behind the session fence {current:?}"),
            Self::Route(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for DetourError {}

impl NavSession {
    pub fn new(pkg: Arc<LoadedPackage>) -> Self {
        let mask = GraphOverlayMask::new(pkg.graph());
        Self { pkg, mask, scratch: RouteScratch::new(), walks: PoiCostCache::new(), staged: None }
    }

    /// Stages a package update that arrived while this session is in use.
    ///
    /// Nothing changes for the trip in progress: every answer keeps coming
    /// from the pinned package until
    /// [`commit_staged_package`](Self::commit_staged_package) runs. Staging
    /// again replaces an update that was not committed yet.
    ///
    /// Returns false, and stages nothing, unless `pkg` is a newer load than
    /// the pinned package and anything already staged. Installing an older
    /// one would move the fence backwards.
    pub fn stage_package_update(&mut self, pkg: Arc<LoadedPackage>) -> bool {
        let newest = self.staged.as_ref().unwrap_or(&self.pkg).generation();
        if pkg.generation() <= newest {
            return false;
        }
        self.staged = Some(pkg);
        true
    }

    pub fn has_staged_package(&self) -> bool {
        self.staged.is_some()
    }

    /// Swaps in the staged package and returns the session's new fence, or
    /// `None` when nothing is staged. Call it between trips.
    ///
    /// The swap is one step for this session: the package, the overlay mask
    /// and the search memory change together, and the returned fence is
    /// newer than every fence issued before it, so answers still in flight
    /// from the old package fail [`is_current`](Self::is_current) and are
    /// dropped by a [`FenceTracker`]. Whoever still holds the old `Arc`
    /// keeps its archive alive.
    ///
    /// Blocks the traveller reported carry over when the new package still
    /// has an asset by that id; a block on an anonymous asset cannot be
    /// matched and is dropped. Server overlay state does not carry over: it
    /// was resolved against the old graph. Until the host applies
    /// `overlay.json` again the overlay reads as missing and every outcome
    /// carries the stale warning.
    pub fn commit_staged_package(&mut self) -> Option<Fence> {
        let next = self.staged.take()?;
        let mut mask = GraphOverlayMask::new(next.graph());
        let old = self.pkg.graph();
        for asset in self.mask.blocked_assets().filter(|&asset| self.mask.is_user_blocked(asset) && !old.asset(asset).anonymous) {
            mask.block_asset(next.graph(), &old.asset(asset).key);
        }
        self.pkg = next;
        self.mask = mask;
        self.scratch = RouteScratch::new();
        self.walks.clear();
        Some(self.fence())
    }

    /// The package this session is pinned to.
    pub fn package(&self) -> &Arc<LoadedPackage> {
        &self.pkg
    }

    pub fn mask(&self) -> &GraphOverlayMask {
        &self.mask
    }

    /// The fence a result computed right now would carry.
    pub fn fence(&self) -> Fence {
        Fence { package_generation: self.pkg.generation(), overlay_revision: self.mask.revision() }
    }

    /// False once the overlay has changed since `fence` was issued, or when
    /// `fence` belongs to another package generation.
    pub fn is_current(&self, fence: Fence) -> bool {
        fence == self.fence()
    }

    pub fn overlay_status(&self, now_unix_ms: UnixMillis) -> OverlayStatus {
        self.mask.status(now_unix_ms)
    }

    /// Applies a server overlay. An overlay for another station is rejected;
    /// one older than the overlay already applied is dropped
    /// (`report.applied == false`) and the fence does not move.
    pub fn apply_overlay(&mut self, overlay: &Overlay) -> Result<OverlayReport, OverlayError> {
        if let Some(station) = &overlay.station_id {
            let expected = &self.pkg.manifest().station_id;
            if station != expected {
                return Err(OverlayError::StationMismatch { expected: expected.clone(), found: station.clone() });
            }
        }
        Ok(self.mask.apply_server(self.pkg.graph(), self.pkg.levels(), overlay))
    }

    pub fn apply_overlay_json(&mut self, json: &[u8]) -> Result<OverlayReport, OverlayError> {
        self.apply_overlay(&Overlay::parse(json)?)
    }

    /// Marks an asset blocked for this session. Returns its canonical id.
    pub fn block_asset(&mut self, id: &str) -> Option<String> {
        self.mask.block_asset(self.pkg.graph(), id).map(str::to_owned)
    }

    /// Withdraws a session block. Server-reported outages stay in force.
    pub fn unblock_asset(&mut self, id: &str) -> Option<String> {
        self.mask.unblock_asset(self.pkg.graph(), id).map(str::to_owned)
    }

    pub fn clear_user_blocks(&mut self) {
        self.mask.clear_user_blocks(self.pkg.graph());
    }

    pub fn route(&mut self, request: &RouteRequest, now_unix_ms: UnixMillis) -> Result<RouteOutcome, RouteError> {
        routing::plan(&self.pkg, &self.mask, &mut self.scratch, request, now_unix_ms)
    }

    pub fn guide(&self, route: &Route, labels: &Labels) -> GuidedRoute {
        guidance::build(&self.pkg, route, labels)
    }

    /// Travel cost from `request.from` to every node; see [`routing::costs_from`].
    pub fn costs_from(&mut self, request: &RouteRequest) -> Result<Vec<f32>, RouteError> {
        routing::costs_from(&self.pkg, &self.mask, &mut self.scratch, request)
    }

    /// Real walking seconds and metres for many pairs at once, each equal to
    /// what [`route`](Self::route) returns for it; see [`routing::walk_costs`].
    pub fn walk_costs(&mut self, query: CostQuery, request: &RouteRequest, now_unix_ms: UnixMillis) -> Result<CostTable, RouteError> {
        routing::walk_costs(&self.pkg, &self.mask, &mut self.scratch, query, request, now_unix_ms)
    }

    /// Walk from `origin` to every POI under `request`'s profile, indexed
    /// like [`LoadedPackage::pois`]; see [`walk::poi_walks`]. Cached per
    /// fence, profile and origin, with a [`walk::ORIGIN_JITTER_M`] guard.
    pub fn poi_walks(&mut self, origin: WalkOrigin, request: &RouteRequest) -> Result<&[PoiWalk], RouteError> {
        let key = WalkKey::new(self.fence(), request);
        let (pkg, mask, scratch) = (&self.pkg, &self.mask, &mut self.scratch);
        let request = RouteRequest { from: origin.node, ..*request };
        self.walks.get_or_compute(key, origin, || walk::poi_walks(pkg, mask, scratch, &request))
    }

    /// Uncached [`walk::poi_walks_ignoring_outages`] from `request.from`.
    pub fn poi_walks_ignoring_outages(&mut self, request: &RouteRequest) -> Result<Vec<PoiWalk>, RouteError> {
        walk::poi_walks_ignoring_outages(&self.pkg, &self.mask, &mut self.scratch, request)
    }

    /// [`WalkOrigin`] of a graph node, with its own position as the raw point.
    pub fn node_origin(&self, node: NodeIdx) -> WalkOrigin {
        let graph = self.pkg.graph();
        WalkOrigin { node, xyz: graph.node_xyz(node), level: graph.node_level(node), zone: graph.node_zone(node) }
    }

    /// The walk cache, for footprint checks.
    pub fn walk_cache(&self) -> &PoiCostCache {
        &self.walks
    }

    pub fn search(&self, query: &SearchQuery) -> Vec<SearchHit> {
        self.pkg.search_index().search(self.pkg.pois(), self.pkg.levels(), query)
    }

    /// Ordered quick-chips, browseable categories with exact counts, and fare-zone availability.
    pub fn categories(&self) -> CategoriesSummary {
        summarize_categories(self.pkg.pois())
    }

    /// One-tap "Elevator blocked? Reroute", fully offline: blocks `asset_id`
    /// for this session and replans `request` from `from`.
    ///
    /// Under `StepFree` the result is a step-free detour or
    /// `StepFreeBlockedByOutage` — never a route with steps.
    pub fn block_and_reroute(&mut self, asset_id: &str, from: NodeIdx, request: &RouteRequest, now_unix_ms: UnixMillis) -> Result<RouteOutcome, DetourError> {
        if self.block_asset(asset_id).is_none() {
            return Err(DetourError::UnknownAsset(asset_id.to_owned()));
        }
        self.route(&RouteRequest { from, ..*request }, now_unix_ms).map_err(DetourError::Route)
    }

    /// [`block_and_reroute`](Self::block_and_reroute) addressed by guidance
    /// step: blocks the connector step `step_index` uses and replans from
    /// where that step begins.
    pub fn reroute_avoiding_step(
        &mut self,
        guided: &GuidedRoute,
        step_index: usize,
        request: &RouteRequest,
        now_unix_ms: UnixMillis,
    ) -> Result<RouteOutcome, DetourError> {
        if !self.is_current(guided.fence) {
            return Err(DetourError::StaleRoute { route: guided.fence, current: self.fence() });
        }
        let step = guided.steps.get(step_index).ok_or(DetourError::StepOutOfRange(step_index))?;
        let asset_id = step.asset_id.as_deref().ok_or(DetourError::NoAssetOnStep)?;
        let detour = detour_zones(self.pkg.graph(), guided, step);
        if self.block_asset(asset_id).is_none() {
            return Err(DetourError::UnknownAsset(asset_id.to_owned()));
        }
        let req = RouteRequest { from: step.from_node, to: guided.destination, ..*request };
        routing::plan_detour(&self.pkg, &self.mask, &mut self.scratch, &req, now_unix_ms, &detour).map_err(DetourError::Route)
    }
}

/// Fare-zone and gate permissions already exercised by `guided` from `step`
/// onward (or before any gate was crossed), so mid-trip detours do not turn an
/// outage into `ConstraintsUnsatisfiable` when `step.from_node` shares a zone
/// with `guided.destination`.
fn detour_zones(graph: &Graph, guided: &GuidedRoute, step: &Step) -> DetourZones {
    let (pt_start, pt_end) = step.point_range;
    let first_hop = if pt_start < pt_end {
        guided.points.get(pt_start as usize + 1).map_or(0, |p| p.hop as usize)
    } else {
        guided.points.get(pt_start as usize).map_or(0, |p| p.hop as usize)
    }
    .min(guided.hop_edges.len());
    let prefix = &guided.hop_edges[..first_hop];
    let suffix = &guided.hop_edges[first_hop..];

    let from_zone = graph.node_zone(step.from_node);
    let mut zones: Vec<ZoneIdx> = Vec::new();
    let mut push_zone = |z: ZoneIdx| {
        if z != from_zone && !zones.contains(&z) {
            zones.push(z);
        }
    };
    let mut allow_gates = false;
    for &edge_idx in suffix {
        let edge = graph.edge(edge_idx);
        push_zone(edge.zone);
        allow_gates |= edge.fare_gate;
    }
    // Before crossing any fare gate the traveller is still on the origin side
    // of the gates (e.g. an elevator landing whose approach stubs carry no
    // paid_zone flag); keep the pre-gate zones open so the detour is not
    // trapped at the broken connector.
    if !prefix.iter().any(|&e| graph.edge(e).fare_gate) {
        if let Some(origin) = guided.steps.first() {
            push_zone(graph.node_zone(origin.from_node));
        }
        for &edge_idx in prefix {
            push_zone(graph.edge(edge_idx).zone);
        }
    }
    DetourZones { zones, allow_gates }
}

/// Accepts results and callbacks in fence order and drops the rest (ADR-02).
///
/// Platform callbacks cross thread and language boundaries and can arrive
/// late or out of order. Routing each one through `accept` guarantees the UI
/// never regresses to state computed against an older package or overlay.
#[derive(Debug, Default)]
pub struct FenceTracker {
    latest: Mutex<Option<Fence>>,
}

impl FenceTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// True when `fence` is at least as new as everything accepted so far.
    /// A stale fence returns false and leaves the tracker unchanged.
    pub fn accept(&self, fence: Fence) -> bool {
        let mut latest = self.latest.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if latest.is_some_and(|seen| fence < seen) {
            return false;
        }
        *latest = Some(fence);
        true
    }

    pub fn latest(&self) -> Option<Fence> {
        *self.latest.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The app-wide "current package" for a station, swappable while sessions run.
#[derive(Debug)]
pub struct PackageSlot {
    current: RwLock<Arc<LoadedPackage>>,
}

impl PackageSlot {
    pub fn new(pkg: Arc<LoadedPackage>) -> Self {
        Self { current: RwLock::new(pkg) }
    }

    /// The package new sessions should pin.
    pub fn current(&self) -> Arc<LoadedPackage> {
        self.current.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    /// Installs `next` and returns the package it replaced. Sessions holding
    /// the old `Arc` keep it alive until they end.
    ///
    /// `next` is handed back unchanged when its generation is not newer than
    /// the current one, so a slow loader cannot overwrite a newer package.
    pub fn swap(&self, next: Arc<LoadedPackage>) -> Result<Arc<LoadedPackage>, Arc<LoadedPackage>> {
        let mut current = self.current.write().unwrap_or_else(|poisoned| poisoned.into_inner());
        if next.generation() <= current.generation() {
            return Err(next);
        }
        Ok(std::mem::replace(&mut *current, next))
    }
}
