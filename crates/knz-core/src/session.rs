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
//! # Fencing
//!
//! Every result carries a [`Fence`] `(package_generation, overlay_revision)`.
//! A consumer holding a result checks [`NavSession::is_current`] (or routes
//! callbacks through a [`FenceGate`]) and drops anything computed against a
//! package or overlay that has since been replaced.

use std::sync::{Arc, Mutex, RwLock};

use crate::guidance::{self, GuidedRoute, Labels};
use crate::package::LoadedPackage;
use crate::routing::graph::NodeIdx;
use crate::routing::overlay::{GraphOverlayMask, Overlay, OverlayError, OverlayReport, OverlayStatus};
use crate::routing::{self, Fence, Route, RouteError, RouteOutcome, RouteRequest, RouteScratch};
use crate::search::{SearchHit, SearchQuery};
use crate::time::UnixMillis;

pub struct NavSession {
    pkg: Arc<LoadedPackage>,
    mask: GraphOverlayMask,
    scratch: RouteScratch,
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
        Self { pkg, mask, scratch: RouteScratch::new() }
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

    pub fn search(&self, query: &SearchQuery) -> Vec<SearchHit> {
        self.pkg.search_index().search(self.pkg.pois(), self.pkg.levels(), query)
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
        self.block_and_reroute(asset_id, step.from_node, &RouteRequest { to: guided.destination, ..*request }, now_unix_ms)
    }
}

/// Admits results and callbacks in fence order and drops the rest.
///
/// Platform callbacks cross thread and language boundaries and can arrive
/// late or out of order. Routing each one through `admit` guarantees the UI
/// never regresses to state computed against an older package or overlay.
#[derive(Debug, Default)]
pub struct FenceGate {
    latest: Mutex<Option<Fence>>,
}

impl FenceGate {
    pub fn new() -> Self {
        Self::default()
    }

    /// True when `fence` is at least as new as everything admitted so far.
    pub fn admit(&self, fence: Fence) -> bool {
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
