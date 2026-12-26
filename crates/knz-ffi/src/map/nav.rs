//! What a map draws of the trip in progress (`PR-G4`): the camera director's
//! cue, the ribbon's maneuver arrowhead, the accuracy halo, the gliding dot
//! and the landmarks pinned for the label layout. Everything here reads the
//! session's lock-free [`NavView`] from the bridge; nothing takes the session
//! lock, and nothing here allocates per frame.

use knz_core::routing::graph::{ConnectorKind, Graph, NO_ASSET};
use knz_nav::types::{nav_stage, nav_view_flag};
use knz_nav::NavView;
use knz_position::Tier;
use knz_scene::labels::{LabelKind, PinnedSet, MAX_PINNED};
use knz_scene::mesh::LEVEL_EPS;
use knz_scene::nav_camera::{halo_alpha, NavCue};
use knz_scene::route::RoutePath;
use knz_scene::{OffRouteTether, PositionHalo, SceneAssets};

use crate::bridge::BridgeEstimate;

/// `NavView::mode` of a demo walk.
const MODE_DEMO: u8 = 2;
/// A landmark this close to a point the trip leans on, metres, is pinned for it.
const PIN_RADIUS_M: f32 = 12.0;
/// The connector or destination POI nearest its route point, within this many metres.
const END_RADIUS_M: f32 = 8.0;
/// Age in seconds after which a sensor/radio estimate without a fresh fix is stale.
pub(super) const STALE_AGE_S: f32 = 10.0;
/// Horizontal uncertainty (metres) at or above which a sensor/radio fix is degraded/stale.
pub(super) const STALE_ACCURACY_M: f32 = 50.0;
/// Distance off the matched route point at which the dashed off-route tether appears.
pub(super) const TETHER_SHOW_M: f32 = 2.0;
/// Distance below which an active off-route tether hides cleanly (hysteresis).
pub(super) const TETHER_HIDE_M: f32 = 1.5;

/// The director's cue from the trip in progress.
pub(super) fn cue(nav: Option<&NavView>) -> NavCue {
    let Some(nav) = nav.filter(|n| n.active) else { return NavCue::default() };
    NavCue { active: true, orient: nav.stage == nav_stage::ORIENT, exit_axis_deg: nav.exit_axis_deg.filter(|d| d.is_finite()) }
}

/// Walked metres of the next maneuver while walking towards it, in the
/// ribbon's measure (`route_progress_m` is the ribbon's progress).
pub(super) fn maneuver_along(nav: Option<&NavView>, route_progress_m: f32) -> Option<f32> {
    let nav = nav.filter(|n| n.active)?;
    let walking = matches!(nav.stage, nav_stage::CRUISE | nav_stage::PREPARE | nav_stage::IMMINENT | nav_stage::APPROACH);
    let ahead = nav.to_maneuver_m;
    (walking && ahead.is_finite() && ahead > 0.0 && route_progress_m.is_finite()).then_some(route_progress_m.max(0.0) + ahead)
}

/// A fix whose position is known exactly — a pin, a scrub of the demo walk,
/// a sign anchor — or any fix of a demo walk is drawn where it is, unglided.
pub(super) fn is_exact(estimate: &BridgeEstimate, nav: Option<&NavView>) -> bool {
    matches!(estimate.tier, Tier::Manual | Tier::Anchor) || nav.is_some_and(|n| n.active && n.mode == MODE_DEMO)
}

/// Where the dot is drawn: on the route when the trip has snapped the fix to
/// it, else the estimate itself.
pub(super) fn dot_enu(estimate: &BridgeEstimate, nav: Option<&NavView>) -> [f32; 3] {
    match nav {
        Some(n) if n.active && n.flags & nav_view_flag::SNAPPED != 0 && !is_exact(estimate, nav) && n.matched_xyz.iter().all(|v| v.is_finite()) => {
            n.matched_xyz
        }
        _ => estimate.xyz,
    }
}

/// True when an estimate can age into `KNZ_POSITION_STALE` without new fixes
/// (i.e. live `Sensor` or `Radio` fixes outside Demo Walk).
pub(super) fn can_age_stale(estimate: &BridgeEstimate, nav: Option<&NavView>) -> bool {
    !nav.is_some_and(|n| n.active && n.mode == MODE_DEMO) && !matches!(estimate.tier, Tier::Manual | Tier::Anchor)
}

/// True when the estimate should be presented as stale/degraded (`KNZ_POSITION_STALE`).
/// Fresh `Manual` / `Anchor` pins and synthetic Demo Walks are never marked stale.
pub(super) fn is_stale(estimate: &BridgeEstimate, nav: Option<&NavView>, estimate_age_s: f32) -> bool {
    if !can_age_stale(estimate, nav) {
        return false;
    }
    if !estimate.accuracy_m.is_finite() || estimate.accuracy_m >= STALE_ACCURACY_M {
        return true;
    }
    if estimate_age_s > STALE_AGE_S {
        return true;
    }
    nav.is_some_and(|n| n.active && ((n.flags & nav_view_flag::STALE) != 0 || n.confidence == 0))
}

/// The halo of the raw estimate in both active navigation and Explore mode,
/// except for exact manual pins (`accuracy_m <= 1.0`).
pub(super) fn halo(estimate: Option<&BridgeEstimate>, nav: Option<&NavView>, stale: bool) -> Option<PositionHalo> {
    let estimate = estimate?;
    if !estimate.accuracy_m.is_finite() || estimate.accuracy_m <= 0.0 {
        return None;
    }
    let accuracy_m = estimate.accuracy_m;
    let active_nav = nav.filter(|n| n.active);
    if active_nav.is_none() && estimate.tier == Tier::Manual && accuracy_m <= 1.0 {
        return None;
    }
    let confidence = match active_nav {
        Some(n) => n.confidence,
        None => match estimate.tier {
            Tier::Manual | Tier::Anchor => 3,
            Tier::Sensor | Tier::Radio if accuracy_m <= 2.5 => 3,
            Tier::Sensor | Tier::Radio if accuracy_m <= 8.0 => 2,
            Tier::Sensor | Tier::Radio => 1,
        },
    };
    let level = estimate.level.or_else(|| active_nav.and_then(|n| n.level));
    Some(PositionHalo { enu: estimate.xyz, level, radius_m: accuracy_m, alpha: halo_alpha(accuracy_m, confidence), stale })
}

/// Subtle dashed off-route tether connecting raw estimate to matched route point when
/// off the route by `>= 2.0 m` (with `< 1.5 m` hide hysteresis). Hidden on different
/// storeys and in Exact (`Manual` / `Anchor` / Demo Walk) mode.
pub(super) fn tether(estimate: Option<&BridgeEstimate>, nav: Option<&NavView>, was_shown: bool) -> Option<OffRouteTether> {
    let (estimate, nav) = (estimate?, nav.filter(|n| n.active)?);
    if is_exact(estimate, Some(nav)) || nav.stage == nav_stage::WRONG_FLOOR {
        return None;
    }
    if !estimate.xyz.iter().all(|v| v.is_finite()) || !nav.matched_xyz.iter().all(|v| v.is_finite()) {
        return None;
    }
    if (estimate.xyz[2] - nav.matched_xyz[2]).abs() > LEVEL_EPS {
        return None;
    }
    let dist = (estimate.xyz[0] - nav.matched_xyz[0]).hypot(estimate.xyz[1] - nav.matched_xyz[1]);
    let show = dist >= TETHER_SHOW_M || (nav.stage == nav_stage::OFF_ROUTE && dist >= 0.5) || (was_shown && dist >= TETHER_HIDE_M);
    show.then_some(OffRouteTether { raw_enu: estimate.xyz, matched_enu: nav.matched_xyz, level: estimate.level.or(nav.level) })
}

/// True while the trip is actively transitioning through an elevator shaft.
pub(super) fn is_riding_elevator(nav: Option<&NavView>, graph: &Graph) -> bool {
    let Some(nav) = nav.filter(|n| n.active) else { return false };
    if !matches!(nav.stage, nav_stage::BOARD | nav_stage::WAITING | nav_stage::RIDING | nav_stage::WRONG_STOP | nav_stage::ALIGHT) {
        return false;
    }
    if nav.transition_asset == NO_ASSET {
        return false;
    }
    graph.assets().get(nav.transition_asset as usize).is_some_and(|a| a.connector == Some(ConnectorKind::Elevator))
}

/// What decides the pinned landmarks — step, transition, anchors, stage and
/// level of the trip — so they are picked again only when it changes.
pub(super) type PinsKey = Option<(u32, u32, [u32; 2], u8, Option<u16>)>;

pub(super) fn pins_key(nav: Option<&NavView>) -> PinsKey {
    nav.filter(|n| n.active).map(|n| (n.step_index, n.transition_index, n.anchors, n.stage, n.level))
}

/// The landmarks active navigation leans on, most important first: the
/// anchors the banner names, the connector of the next floor change, the
/// destination, then the landmarks nearest the next maneuver; at most
/// [`MAX_PINNED`].
pub(super) fn pins(assets: &SceneAssets, route: Option<&RoutePath>, nav: Option<&NavView>, route_progress_m: f32) -> PinnedSet {
    let mut set = PinnedSet::EMPTY;
    let Some(nav) = nav.filter(|n| n.active) else { return set };
    for &anchor in &nav.anchors {
        if anchor != u32::MAX && assets.labels.iter().any(|s| s.kind == LabelKind::Poi(anchor)) {
            set.push(anchor);
        }
    }
    let Some(route) = route else { return set };
    let leg = nav.level.and_then(|level| route.legs.iter().position(|leg| leg.level == level));
    if let Some(exit) = leg.and_then(|i| route.legs[i].exit) {
        if let Some(poi) = nearest_pois::<1>(assets, exit.enu, END_RADIUS_M)[0] {
            set.push(poi);
        }
    }
    if let Some(last) = route.points.last() {
        if let Some(poi) = nearest_pois::<1>(assets, last.enu, END_RADIUS_M)[0] {
            set.push(poi);
        }
    }
    if let Some(along) = maneuver_along(Some(nav), route_progress_m) {
        if let Some(point) = route.points.iter().find(|p| p.dist_m >= along) {
            for poi in nearest_pois::<MAX_PINNED>(assets, point.enu, PIN_RADIUS_M).into_iter().flatten() {
                set.push(poi);
            }
        }
    }
    set
}

/// The `N` POI labels nearest `enu` on the floors at its height, in any wing, within `radius_m`, nearest first.
fn nearest_pois<const N: usize>(assets: &SceneAssets, enu: [f32; 3], radius_m: f32) -> [Option<u32>; N] {
    let mut best: [Option<(f32, u32)>; N] = [None; N];
    for source in &assets.labels {
        let LabelKind::Poi(poi) = source.kind else { continue };
        if !assets.floors.get(source.floor).is_some_and(|f| (f.y - enu[2]).abs() <= LEVEL_EPS) {
            continue;
        }
        let d = (source.position.x - enu[0]).hypot(-source.position.z - enu[1]);
        if d.is_nan() || d > radius_m {
            continue;
        }
        // Insertion into the fixed list, nearest first.
        let mut item = (d, poi);
        for slot in best.iter_mut() {
            match slot {
                Some(held) if held.0 <= item.0 => {}
                Some(held) => std::mem::swap(held, &mut item),
                None => {
                    *slot = Some(item);
                    break;
                }
            }
        }
    }
    best.map(|b| b.map(|(_, poi)| poi))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nav() -> NavView {
        NavView { active: true, stage: nav_stage::CRUISE, to_maneuver_m: 14.0, ..NavView::default() }
    }

    #[test]
    fn the_arrowhead_marks_the_next_maneuver_only_while_walking_to_it() {
        assert_eq!(maneuver_along(Some(&nav()), 10.0), Some(24.0));
        assert_eq!(maneuver_along(None, 10.0), None);
        for stage in [nav_stage::RIDING, nav_stage::ORIENT, nav_stage::ARRIVED, nav_stage::OFF_ROUTE, nav_stage::PAUSED] {
            assert_eq!(maneuver_along(Some(&NavView { stage, ..nav() }), 10.0), None, "stage {stage}");
        }
        assert_eq!(maneuver_along(Some(&NavView { to_maneuver_m: f32::NAN, ..nav() }), 10.0), None);
        assert_eq!(maneuver_along(Some(&NavView { active: false, ..nav() }), 10.0), None);
    }

    #[test]
    fn landmarks_are_picked_from_every_wing_at_the_height_of_the_route() {
        use knz_scene::assets::FloorAsset;
        use knz_scene::labels::{LabelSource, SlabHull, SlabMask};
        use knz_scene::math::{vec3, Aabb};

        let floor = |i: u16, building: &str, y: f32| FloorAsset {
            group: i,
            level: i,
            levels: vec![i],
            short_name: "1F".to_owned(),
            buildings: vec![building.to_owned()],
            ordinal: 0,
            y,
            meshes: 0..0,
            context: Vec::new(),
            features: Default::default(),
            bounds: Aabb::EMPTY,
            slab_bounds: Aabb::EMPTY,
            slab: SlabMask::default(),
            slab_hull: SlabHull::EMPTY,
        };
        let poi = |i: u32, floor: usize, east: f32| LabelSource { kind: LabelKind::Poi(i), position: vec3(east, 0.0, 0.0), floor, tier: 0, priority: 0.0 };
        let assets = SceneAssets {
            floors: vec![floor(0, "A", 0.0), floor(1, "B", 0.0), floor(2, "A", 5.0)],
            // The nearest stands in wing B, the next in wing A, and one a storey up is nearer than both.
            labels: vec![poi(10, 0, 4.0), poi(11, 1, 2.0), poi(12, 2, 0.0), poi(13, 1, 6.0), poi(14, 1, 30.0)],
            ..SceneAssets::default()
        };
        assert_eq!(nearest_pois::<1>(&assets, [0.0; 3], END_RADIUS_M), [Some(11)]);
        assert_eq!(nearest_pois::<4>(&assets, [0.0; 3], PIN_RADIUS_M), [Some(11), Some(10), Some(13), None]);
        assert_eq!(nearest_pois::<2>(&assets, [0.0, 0.0, 5.0], PIN_RADIUS_M), [Some(12), None]);
        assert_eq!(nearest_pois::<1>(&assets, [0.0, 0.0, 2.5], PIN_RADIUS_M), [None]);

        // The next turn, beside wing B's place, keeps its label on the map.
        let point = |east: f32| knz_scene::route::RoutePoint { enu: [east, 0.0, 0.0], dist_m: east + 24.0, hop_floor_y: [0.0; 2] };
        let route = RoutePath { points: vec![point(-24.0), point(0.0), point(60.0)], length_m: 84.0, legs: Vec::new() };
        assert!(pins(&assets, Some(&route), Some(&NavView { anchors: [u32::MAX; 2], ..nav() }), 10.0).contains(11));
    }

    #[test]
    fn exact_fixes_and_demo_walks_are_not_glided_and_snapped_fixes_draw_on_the_route() {
        let estimate =
            BridgeEstimate { seq: 1, xyz: [1.0, 2.0, 0.0], level: Some(0), accuracy_m: 3.0, heading_deg: None, tier: Tier::Sensor, floor_locked: true };
        let snapped = NavView { matched_xyz: [1.5, 2.0, 0.0], flags: nav_view_flag::SNAPPED, ..nav() };
        assert!(!is_exact(&estimate, Some(&snapped)));
        assert_eq!(dot_enu(&estimate, Some(&snapped)), [1.5, 2.0, 0.0]);
        assert_eq!(dot_enu(&estimate, Some(&NavView { flags: 0, ..snapped })), [1.0, 2.0, 0.0]);
        for tier in [Tier::Manual, Tier::Anchor] {
            let exact = BridgeEstimate { tier, ..estimate };
            assert!(is_exact(&exact, Some(&snapped)));
            assert_eq!(dot_enu(&exact, Some(&snapped)), [1.0, 2.0, 0.0], "a scrub is drawn exactly where it is");
        }
        assert!(is_exact(&estimate, Some(&NavView { mode: MODE_DEMO, ..snapped })));
        // The halo stays on the raw estimate, off the snapped dot, and fades with confidence.
        let h = halo(Some(&estimate), Some(&snapped), false).expect("a trip draws a halo");
        assert_eq!((h.enu, h.radius_m, h.alpha, h.stale), ([1.0, 2.0, 0.0], 3.0, halo_alpha(3.0, snapped.confidence), false));
        // Explore mode also draws a halo for finite accuracy > 0 (except Manual exact pin <= 1.0 m).
        let explore_h = halo(Some(&estimate), None, false).expect("Explore mode draws a halo for sensor fix");
        assert_eq!((explore_h.enu, explore_h.radius_m, explore_h.alpha, explore_h.stale), ([1.0, 2.0, 0.0], 3.0, halo_alpha(3.0, 2), false));
        let stale_h = halo(Some(&estimate), None, true).expect("stale Explore fix carries stale flag");
        assert!(stale_h.stale);
        let exact_pin = BridgeEstimate { tier: Tier::Manual, accuracy_m: 1.0, ..estimate };
        assert!(halo(Some(&exact_pin), None, false).is_none(), "exact Manual pin <= 1 m hides Explore halo");
        assert!(halo(None, Some(&snapped), false).is_none());
    }

    #[test]
    fn stale_flag_distinguishes_aged_sensor_fixes_from_manual_anchor_and_demo() {
        let sensor =
            BridgeEstimate { seq: 1, xyz: [1.0, 2.0, 0.0], level: Some(0), accuracy_m: 3.0, heading_deg: None, tier: Tier::Sensor, floor_locked: true };
        assert!(!is_stale(&sensor, None, 0.0));
        assert!(!is_stale(&sensor, None, STALE_AGE_S));
        assert!(is_stale(&sensor, None, STALE_AGE_S + 0.1));
        assert!(is_stale(&BridgeEstimate { accuracy_m: STALE_ACCURACY_M, ..sensor }, None, 0.0));
        assert!(is_stale(&sensor, Some(&NavView { flags: nav_view_flag::STALE, confidence: 2, ..nav() }), 0.0));
        assert!(is_stale(&sensor, Some(&NavView { confidence: 0, ..nav() }), 0.0));

        // Demo Walk, Manual, and Anchor fixes are never marked stale.
        assert!(!is_stale(&sensor, Some(&NavView { mode: MODE_DEMO, flags: nav_view_flag::STALE, confidence: 0, ..nav() }), 99.0));
        for tier in [Tier::Manual, Tier::Anchor] {
            let fixed = BridgeEstimate { tier, ..sensor };
            assert!(!is_stale(&fixed, None, 99.0));
        }
    }

    #[test]
    fn off_route_tether_hysteresis_floor_and_exact_guards() {
        let base = BridgeEstimate { seq: 1, xyz: [0.0, 0.0, 0.0], level: Some(0), accuracy_m: 4.0, heading_deg: None, tier: Tier::Sensor, floor_locked: true };
        let at_route = |dx: f32, dz: f32| NavView { matched_xyz: [dx, 0.0, dz], level: Some(0), ..nav() };

        // Below 2.0 m when hidden -> no tether.
        assert!(tether(Some(&base), Some(&at_route(1.8, 0.0)), false).is_none());
        // At/above 2.0 m -> tether shown.
        let shown = tether(Some(&base), Some(&at_route(2.2, 0.0)), false).expect("tether shown >= 2.0 m");
        assert_eq!(shown.raw_enu, [0.0, 0.0, 0.0]);
        assert_eq!(shown.matched_enu, [2.2, 0.0, 0.0]);
        // Hysteresis: stays shown at 1.6 m, hides below 1.5 m.
        assert!(tether(Some(&base), Some(&at_route(1.6, 0.0)), true).is_some());
        assert!(tether(Some(&base), Some(&at_route(1.4, 0.0)), true).is_none());
        // Hidden on different floor, inactive nav, or Exact (Manual / Anchor / Demo).
        assert!(tether(Some(&base), Some(&at_route(3.0, 4.5)), true).is_none());
        assert!(tether(Some(&base), None, true).is_none());
        assert!(tether(Some(&BridgeEstimate { tier: Tier::Manual, ..base }), Some(&at_route(3.0, 0.0)), true).is_none());
        assert!(tether(Some(&base), Some(&NavView { mode: MODE_DEMO, ..at_route(3.0, 0.0) }), true).is_none());
    }

    #[test]
    fn the_director_orients_only_while_orienting() {
        let orienting = NavView { stage: nav_stage::ORIENT, exit_axis_deg: Some(90.0), ..nav() };
        assert_eq!(cue(Some(&orienting)), NavCue { active: true, orient: true, exit_axis_deg: Some(90.0) });
        assert_eq!(cue(Some(&nav())), NavCue { active: true, orient: false, exit_axis_deg: None });
        assert_eq!(cue(None), NavCue::default());
    }

    #[test]
    fn is_riding_elevator_distinguishes_elevator_transitions_from_stairs_and_walking() {
        let pkg = knz_core::package::LoadedPackage::from_bytes(
            knz_core::testkit::demo_station(&knz_core::testkit::DemoOptions::v1_1()).build().into(),
            &knz_core::package::OpenOptions::default(),
        )
        .unwrap();
        let graph = pkg.graph();
        let elev = graph.resolve_asset("ev-a").expect("elevator asset");
        let stairs = graph.resolve_asset("stairs-north").expect("stairs asset");

        assert!(is_riding_elevator(Some(&NavView { stage: nav_stage::RIDING, transition_asset: elev, ..nav() }), graph));
        assert!(is_riding_elevator(Some(&NavView { stage: nav_stage::BOARD, transition_asset: elev, ..nav() }), graph));
        assert!(!is_riding_elevator(Some(&NavView { stage: nav_stage::CRUISE, transition_asset: elev, ..nav() }), graph));
        assert!(!is_riding_elevator(Some(&NavView { stage: nav_stage::RIDING, transition_asset: stairs, ..nav() }), graph));
        assert!(!is_riding_elevator(Some(&NavView { stage: nav_stage::RIDING, transition_asset: NO_ASSET, ..nav() }), graph));
        assert!(!is_riding_elevator(None, graph));
    }
}
