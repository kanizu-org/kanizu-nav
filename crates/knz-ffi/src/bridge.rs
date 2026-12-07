//! What a session shares with the maps that draw it.
//!
//! A [`Session`](crate::api::Session) plans routes and fuses sensors behind
//! one lock, and a call into it can take tens of milliseconds. A map renders
//! a frame every 8 ms and must never wait for that lock. So the session
//! publishes the few facts a map draws — the active route, how far along it
//! the traveller is, the latest position estimate, the blocked assets, the
//! fence — into a [`MapBridge`] at the end of every call, and a map reads
//! them from there. The cell is held only to swap or copy a handful of
//! words: neither side can stall the other.

use std::sync::{Arc, RwLock, RwLockReadGuard};

use knz_core::guidance::GuidedRoute;
use knz_core::package::levels::LevelIdx;
use knz_core::routing::{Fence, Route};
pub use knz_nav::NavView;
use knz_position::{PositionEstimate, Tier};

/// The part of a [`PositionEstimate`] a map draws.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BridgeEstimate {
    /// Strictly increasing per session.
    pub seq: u64,
    /// `(east, north, up)` metres in the package frame.
    pub xyz: [f32; 3],
    pub level: Option<LevelIdx>,
    /// 1-sigma horizontal uncertainty.
    pub accuracy_m: f32,
    pub heading_deg: Option<f32>,
    pub tier: Tier,
    pub floor_locked: bool,
}

impl From<&PositionEstimate> for BridgeEstimate {
    fn from(e: &PositionEstimate) -> Self {
        Self { seq: e.seq, xyz: e.xyz, level: e.level, accuracy_m: e.accuracy_m, heading_deg: e.heading_deg, tier: e.tier, floor_locked: e.floor_locked }
    }
}

/// One consistent view of a session, as of its last call.
#[derive(Debug, Clone)]
pub struct MapBridgeState {
    /// Bumped whenever anything below changes: a reader that has seen this
    /// revision has nothing to do.
    pub revision: u64,
    /// The session's fence. Route and estimate belong to its
    /// `package_generation`; a map of another generation must not draw them.
    pub fence: Fence,
    /// The route under guidance.
    pub route: Option<Arc<Route>>,
    /// Active guided route metadata (transitions, anchors, steps) shared lock-free with maps (`PR-F19`).
    pub guided: Option<Arc<GuidedRoute>>,
    /// Metres walked along `route`.
    pub route_progress_m: f32,
    pub estimate: Option<BridgeEstimate>,
    /// Lock-free `Copy` view of the active navigation trip (`G1`), ready for the
    /// camera director and renderer without taking the session lock.
    pub nav: Option<NavView>,
    /// Canonical ids of the assets out of service: server outages first, then the traveller's own blocks.
    pub blocked_assets: Arc<[Box<str>]>,
}

/// A handle to the shared cell. Cloning shares it.
#[derive(Debug, Clone)]
pub struct MapBridge(Arc<RwLock<MapBridgeState>>);

impl MapBridge {
    pub(crate) fn new(fence: Fence) -> Self {
        Self(Arc::new(RwLock::new(MapBridgeState {
            revision: 0,
            fence,
            route: None,
            guided: None,
            route_progress_m: 0.0,
            estimate: None,
            nav: None,
            blocked_assets: Arc::from([]),
        })))
    }

    /// The current state. Hold the guard only to copy out of it.
    pub fn read(&self) -> RwLockReadGuard<'_, MapBridgeState> {
        // Writers only swap plain values in: a panic elsewhere cannot leave the state torn.
        self.0.read().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn revision(&self) -> u64 {
        self.read().revision
    }

    /// Swaps `next` in, keeping the revision unless something changed.
    /// `next.revision` is ignored.
    pub(crate) fn publish(&self, mut next: MapBridgeState) {
        let mut state = self.0.write().unwrap_or_else(|poisoned| poisoned.into_inner());
        let same_route = match (&state.route, &next.route) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        let same_guided = match (&state.guided, &next.guided) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        let unchanged = same_route
            && same_guided
            && state.fence == next.fence
            && state.route_progress_m == next.route_progress_m
            && state.estimate == next.estimate
            && state.nav == next.nav
            && Arc::ptr_eq(&state.blocked_assets, &next.blocked_assets);
        next.revision = state.revision + u64::from(!unchanged);
        *state = next;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use knz_core::package::Verify;
    use knz_core::testkit::{demo_station, rfc3339, DemoOptions, NOW_MS};
    use knz_position::Tier;
    use serde_json::{json, Value};

    use crate::api::{Package, Session};

    fn call(session: &mut Session, method: &str, payload: Value) -> Value {
        serde_json::from_str(&session.call(method, payload.to_string().as_bytes()).unwrap_or_else(|e| panic!("{method}: {e}"))).unwrap()
    }

    fn plan(from: u32, to: u32, profile: &str) -> Value {
        json!({ "from": { "node_id": from }, "to": { "node_id": to }, "profile": profile, "now_unix_ms": NOW_MS })
    }

    #[test]
    fn the_session_publishes_its_route_progress_and_position() {
        let package = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap();
        let mut session = Session::new(&package);
        let bridge = session.bridge();
        {
            let state = bridge.read();
            assert_eq!(state.fence, session.fence());
            assert!(state.route.is_none() && state.estimate.is_none() && state.blocked_assets.is_empty());
        }

        let planned = call(&mut session, "route.plan", plan(100, 201, "shortest"));
        let after_plan = bridge.revision();
        let route = bridge.read().route.clone().expect("the planned route is kept for the map, not consumed by guidance");
        assert_eq!(route.distance_m, planned["distance_m"].as_f64().unwrap());
        assert_eq!(route.fence, session.fence());
        assert_eq!(bridge.read().route_progress_m, 0.0);

        // Reading the session changes nothing a map draws: the revision stands and the route is the same allocation.
        call(&mut session, "session.fence", json!({}));
        call(&mut session, "search.query", json!({ "text": "" }));
        assert_eq!(bridge.revision(), after_plan);
        assert!(Arc::ptr_eq(&route, bridge.read().route.as_ref().unwrap()));

        let pinned = call(&mut session, "position.pin", json!({ "at": { "node_id": 100 }, "timestamp_ms": 1_000 }));
        let estimate = bridge.read().estimate.expect("a pinned position is published");
        assert_eq!(estimate.seq, pinned["estimate"]["seq"].as_u64().unwrap());
        assert_eq!(estimate.tier, Tier::Manual);
        assert_eq!(json!(estimate.xyz), pinned["estimate"]["xyz"]);
        assert!(bridge.revision() > after_plan);

        let points = planned["guidance"]["points"].as_array().unwrap();
        let mid = &points[points.len() / 2]["xyz"];
        let tracked = call(&mut session, "track.update", json!({ "x": mid[0], "y": mid[1] }));
        let walked = tracked["progress_m"].as_f64().unwrap();
        assert!(walked > 1.0);
        assert_eq!(bridge.read().route_progress_m, walked as f32);

        // A preview planned without guidance leaves the trip in progress on the map.
        let mut request = plan(100, 111, "shortest");
        request["guidance"] = json!(false);
        let preview = call(&mut session, "route.plan", request);
        assert_eq!(preview["outcome"], "route");
        assert!(Arc::ptr_eq(&route, bridge.read().route.as_ref().unwrap()));

        call(&mut session, "position.reset", json!({}));
        assert!(bridge.read().estimate.is_none());

        // Backing out of the trip takes the route off the map, and leaves nothing to track.
        let cleared = call(&mut session, "route.clear", json!({}));
        assert_eq!(cleared["fence"], json!(session.fence()));
        assert!(bridge.read().route.is_none());
        let scrub = session.call("position.scrub", json!({ "progress_m": 1.0, "timestamp_ms": 2_000 }).to_string().as_bytes());
        assert_eq!(scrub.unwrap_err().code, "no_active_route");
    }

    #[test]
    fn blocks_refusals_and_package_swaps_reach_the_bridge() {
        let package = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap();
        let mut session = Session::new(&package);
        let bridge = session.bridge();
        let request = plan(100, 201, "step_free");
        assert_eq!(call(&mut session, "route.plan", request.clone())["outcome"], "route");
        assert!(bridge.read().route.is_some());

        let overlay = json!({
            "station_id": "demo-central", "generated_at": rfc3339(NOW_MS - 30_000), "valid_until": rfc3339(NOW_MS + 600_000),
            "outages": [{ "asset_id": "ev-a" }],
        });
        call(&mut session, "overlay.apply", overlay);
        assert_eq!(bridge.read().fence, session.fence());
        assert_eq!(bridge.read().blocked_assets.iter().map(|id| &**id).collect::<Vec<_>>(), ["ev-a"]);
        // The route planned before the outage is still the one under guidance.
        assert!(bridge.read().route.is_some());

        call(&mut session, "asset.block", json!({ "asset_id": "ev-b" }));
        assert_eq!(bridge.read().blocked_assets.iter().map(|id| &**id).collect::<Vec<_>>(), ["ev-a", "ev-b"]);
        // Both elevators down: the step-free request is refused, and the map loses its ribbon with the guidance.
        assert_eq!(call(&mut session, "route.plan", request)["outcome"], "step_free_blocked_by_outage");
        assert!(bridge.read().route.is_none());

        call(&mut session, "asset.clear_user_blocks", json!({}));
        assert_eq!(bridge.read().blocked_assets.iter().map(|id| &**id).collect::<Vec<_>>(), ["ev-a"]);

        assert_eq!(call(&mut session, "route.plan", plan(100, 201, "shortest"))["outcome"], "route");
        call(&mut session, "position.pin", json!({ "at": { "node_id": 100 }, "timestamp_ms": 1_000 }));
        let update = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap();
        assert!(session.stage_package(&update));
        let before = bridge.revision();
        assert!(session.commit_staged_package().is_some());
        let state = bridge.read();
        assert!(state.revision > before);
        assert_eq!(state.fence.package_generation, update.generation());
        assert!(state.route.is_none() && state.estimate.is_none(), "route and position belong to the package that was replaced");
    }

    #[test]
    fn a_refused_preview_ends_neither_the_guidance_nor_the_route_a_map_draws() {
        let package = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap();
        let mut session = Session::new(&package);
        let bridge = session.bridge();
        let planned = call(&mut session, "route.plan", plan(100, 201, "shortest"));
        assert_eq!(planned["outcome"], "route");
        let route = bridge.read().route.clone().expect("the trip in progress");
        let points = planned["guidance"]["points"].as_array().unwrap();
        let mid = points[points.len() / 2]["xyz"].clone();
        let walked = call(&mut session, "track.update", json!({ "x": mid[0], "y": mid[1] }))["progress_m"].as_f64().unwrap();
        assert!(walked > 1.0);
        for asset in ["ev-a", "ev-b"] {
            call(&mut session, "asset.block", json!({ "asset_id": asset }));
        }
        let revision = bridge.revision();

        let preview = |mut request: Value| {
            request["guidance"] = json!(false);
            request
        };
        // "Could I do this step-free?" No, with both lifts out. And nothing wide enough for a 99 m load.
        let mut wide = plan(100, 201, "shortest");
        wide["min_width_m"] = json!(99.0);
        let refusals = [
            ("route.plan", preview(plan(100, 201, "step_free")), "step_free_blocked_by_outage"),
            ("route.plan", preview(wide.clone()), "no_route"),
            ("route.reroute_avoiding", json!({ "asset_id": "ev-a", "request": preview(plan(100, 201, "step_free")) }), "step_free_blocked_by_outage"),
            ("route.reroute_avoiding", json!({ "asset_id": "ev-b", "request": preview(wide.clone()) }), "no_route"),
        ];
        for (method, request, outcome) in refusals {
            let refused = call(&mut session, method, request);
            assert_eq!(refused["outcome"], outcome, "{method}: {refused}");
            assert!(refused.get("guidance").is_none(), "{method}");
            // The map's ribbon: the same route, at the same progress, and no revision to redraw for.
            assert!(Arc::ptr_eq(&route, bridge.read().route.as_ref().unwrap_or_else(|| panic!("{method} → {outcome}: the route is gone"))));
            assert_eq!((bridge.revision(), bridge.read().route_progress_m), (revision, walked as f32), "{method} → {outcome}");
            // The guidance: still tracked from where the traveller got to, still there to detour from.
            let tracked = call(&mut session, "track.update", json!({ "x": mid[0], "y": mid[1] }));
            assert_eq!(tracked["progress_m"].as_f64(), Some(walked), "{method} → {outcome}");
        }

        // Asked for real, either refusal ends the trip: there is nothing safe to follow.
        assert_eq!(call(&mut session, "route.plan", wide)["outcome"], "no_route");
        assert!(bridge.read().route.is_none());
        assert_eq!(session.call("track.update", b"{\"x\":0,\"y\":0}").unwrap_err().code, "no_active_route");
    }

    #[test]
    fn a_failed_call_still_leaves_the_bridge_consistent() {
        let package = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap();
        let mut session = Session::new(&package);
        let bridge = session.bridge();
        assert_eq!(call(&mut session, "route.plan", plan(100, 201, "shortest"))["outcome"], "route");
        let revision = bridge.revision();
        assert!(session.call("route.plan", b"{").is_err());
        assert!(session.call("no.such.method", b"").is_err());
        assert_eq!(bridge.revision(), revision);
        assert!(bridge.read().route.is_some());
    }
}
