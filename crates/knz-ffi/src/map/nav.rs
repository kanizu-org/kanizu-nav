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
use knz_scene::nav_camera::{halo_alpha, NavCue};
use knz_scene::route::RoutePath;
use knz_scene::{PositionHalo, SceneAssets};

use crate::bridge::BridgeEstimate;

/// `NavView::mode` of a demo walk.
const MODE_DEMO: u8 = 2;
/// A landmark this close to a point the trip leans on, metres, is pinned for it.
const PIN_RADIUS_M: f32 = 12.0;
/// The connector or destination POI nearest its route point, within this many metres.
const END_RADIUS_M: f32 = 8.0;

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

/// The halo of the raw estimate while a trip is under way, which may sit off
/// the snapped dot; none otherwise.
pub(super) fn halo(estimate: Option<&BridgeEstimate>, nav: Option<&NavView>) -> Option<PositionHalo> {
    let (estimate, nav) = (estimate?, nav.filter(|n| n.active)?);
    let accuracy_m = if estimate.accuracy_m.is_finite() { estimate.accuracy_m.max(0.0) } else { return None };
    Some(PositionHalo { enu: estimate.xyz, level: estimate.level.or(nav.level), radius_m: accuracy_m, alpha: halo_alpha(accuracy_m, nav.confidence) })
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

/// The `N` POI labels nearest `enu` on its storey, within `radius_m`, nearest first.
fn nearest_pois<const N: usize>(assets: &SceneAssets, enu: [f32; 3], radius_m: f32) -> [Option<u32>; N] {
    let mut best: [Option<(f32, u32)>; N] = [None; N];
    let Some(floor) = assets.floor_at(enu[2]) else { return [None; N] };
    for source in &assets.labels {
        let LabelKind::Poi(poi) = source.kind else { continue };
        if source.floor != floor {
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
        let h = halo(Some(&estimate), Some(&snapped)).expect("a trip draws a halo");
        assert_eq!((h.enu, h.radius_m, h.alpha), ([1.0, 2.0, 0.0], 3.0, halo_alpha(3.0, snapped.confidence)));
        assert!(halo(Some(&estimate), None).is_none() && halo(None, Some(&snapped)).is_none());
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
