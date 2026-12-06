//! Host markers and route legs, against the synthetic four-storey station.

use std::sync::Arc;

use knz_core::routing::graph::ConnectorKind;
use knz_scene::camera::Obstacles;
use knz_scene::labels::{LabelKind, LabelOptions, LabelScratch, Marker, MarkerClass, VisibleLabel, VisibleMarker, MAX_MARKERS, MAX_RESULT_PINS};
use knz_scene::testkit::{nodes, open_station, plan_route, StationOptions};
use knz_scene::{MarkerError, Scene, SceneAssets, SceneOptions, ViewMode, Viewport};

const F1: usize = 1;
const F2: usize = 2;
const F3: usize = 3;

fn plan_scene() -> Scene {
    let pkg = open_station(&StationOptions::v1_2());
    let assets = Arc::new(SceneAssets::from_package(&pkg, &SceneOptions::default()).expect("scene assets"));
    let mut scene = Scene::new(assets, 390, 844);
    assert!(scene.set_active_floor(F1));
    scene.frame_station();
    scene.settle();
    scene
}

fn marker(scene: &Scene, id: u32, class: MarkerClass, floor: usize, east: f32, north: f32) -> Marker {
    Marker { id, class, floor, position: scene.marker_position(floor, east, north).expect("a storey"), priority: class.default_priority() }
}

fn frame(scene: &Scene) -> (Vec<VisibleLabel>, Vec<VisibleMarker>) {
    let (mut scratch, mut labels) = (LabelScratch::default(), Vec::new());
    scene.visible_labels(&LabelOptions::default(), &mut scratch, &mut labels);
    (labels, scratch.visible_markers().to_vec())
}

/// The centre of the station's footprint, in `(east, north)` metres.
fn centre(scene: &Scene) -> (f32, f32) {
    let b = scene.assets().bounds;
    ((b.min.x + b.max.x) * 0.5, -(b.min.z + b.max.z) * 0.5)
}

#[test]
fn a_marker_claims_its_room_before_any_label() {
    let mut scene = plan_scene();
    let (labels, markers) = frame(&scene);
    assert!(markers.is_empty());
    // A POI label on show in plan, and a pin dropped right under it.
    let label = labels.iter().find(|l| matches!(scene.assets().labels[l.source as usize].kind, LabelKind::Poi(_))).copied().expect("a POI label on show");
    let source = scene.assets().labels[label.source as usize];
    let pin = marker(&scene, 7, MarkerClass::DesignatedPoint, source.floor, source.position.x, -source.position.z);
    scene.set_markers(vec![pin]).expect("one marker");
    let (labels, markers) = frame(&scene);
    assert_eq!(markers.len(), 1, "{markers:?}");
    let m = markers[0];
    assert_eq!((m.id, m.class), (7, MarkerClass::DesignatedPoint));
    assert!((m.x - label.x).abs() < 1.0 && (m.y - label.y).abs() < 1.0, "the pin stands where the label was: {m:?} {label:?}");
    assert!(labels.iter().all(|l| l.source != label.source), "the label under the pin gives way");
    // Cleared, the label comes back.
    scene.set_markers(Vec::new()).expect("cleared");
    let (labels, markers) = frame(&scene);
    assert!(markers.is_empty() && labels.iter().any(|l| l.source == label.source));
}

#[test]
fn a_marker_under_a_floating_control_or_the_chrome_is_not_shown() {
    let mut scene = plan_scene();
    let (east, north) = centre(&scene);
    scene.set_markers(vec![marker(&scene, 1, MarkerClass::DesignatedPoint, F1, east, north)]).expect("one marker");
    let (_, shown) = frame(&scene);
    let m = *shown.first().expect("the pin is on show");
    // A floor rail over the pin's box.
    let rail = [m.x - 10.0, m.y - 20.0, m.x + 10.0, m.y + 20.0];
    assert!(scene.camera_mut().set_obstacles(Obstacles::new(&[rail]).expect("one rect")));
    assert!(frame(&scene).1.is_empty(), "under a control");
    // A control well clear of it hides nothing.
    scene.camera_mut().set_obstacles(Obstacles::new(&[[0.0, 0.0, 10.0, 10.0]]).expect("one rect"));
    assert_eq!(frame(&scene).1.len(), 1);
    // A sheet over the bottom half: a pin projecting under it is not shown, one just above it is.
    scene.set_viewport(Viewport::new(390, 844).with_padding_pt(0.0, 0.0, 422.0, 0.0));
    scene.settle();
    let camera = scene.camera().snapshot(scene.explode());
    let y_of = |north: f32| camera.project(scene.marker_position(F1, east, north).expect("1F")).y;
    let under = (0..400).map(|i| north - i as f32 * 0.5).find(|&n| y_of(n) > 422.0 + 20.0).expect("a spot under the sheet");
    let above = (0..400).map(|i| north - i as f32 * 0.5).find(|&n| y_of(n) > 400.0).expect("a spot above the sheet");
    assert!(y_of(above) <= 422.0);
    scene
        .set_markers(vec![marker(&scene, 1, MarkerClass::DesignatedPoint, F1, east, under), marker(&scene, 2, MarkerClass::SavedSpot, F1, east, above)])
        .expect("two");
    assert_eq!(frame(&scene).1.iter().map(|m| m.id).collect::<Vec<_>>(), [2], "the pin under the sheet is left out");
}

#[test]
fn a_marker_on_a_storey_that_is_not_on_show_is_not_shown() {
    let mut scene = plan_scene();
    let (east, north) = centre(&scene);
    scene
        .set_markers(vec![
            marker(&scene, 1, MarkerClass::TransitionNext, F2, east, north),
            marker(&scene, 2, MarkerClass::TransitionBack, F1, east + 30.0, north),
        ])
        .expect("two markers");
    // The plan shows 1F: only the 1F bubble.
    assert_eq!(frame(&scene).1.iter().map(|m| m.id).collect::<Vec<_>>(), [2]);
    // Paging to 2F swaps them.
    scene.set_active_floor(F2);
    scene.settle();
    assert_eq!(frame(&scene).1.iter().map(|m| m.id).collect::<Vec<_>>(), [1]);
    // 3D on 1F cuts 2F away.
    scene.set_mode(ViewMode::Oblique3d);
    scene.set_active_floor(F1);
    scene.frame_station();
    scene.settle();
    assert!(frame(&scene).1.iter().all(|m| m.id != 1));
}

#[test]
fn markers_that_meet_go_by_priority() {
    let mut scene = plan_scene();
    let (east, north) = centre(&scene);
    let mut low = marker(&scene, 1, MarkerClass::ResultPin, F1, east, north);
    let high = marker(&scene, 2, MarkerClass::DesignatedPoint, F1, east, north);
    scene.set_markers(vec![low, high]).expect("two markers");
    assert_eq!(frame(&scene).1.iter().map(|m| m.id).collect::<Vec<_>>(), [2]);
    low.priority = 1_000.0;
    scene.set_markers(vec![low, high]).expect("two markers");
    assert_eq!(frame(&scene).1.iter().map(|m| m.id).collect::<Vec<_>>(), [1]);
}

#[test]
fn markers_are_capped_and_a_refused_set_changes_nothing() {
    let mut scene = plan_scene();
    let (east, north) = centre(&scene);
    let one = marker(&scene, 0, MarkerClass::SavedSpot, F1, east, north);
    let set = |n: usize| (0..n as u32).map(|id| Marker { id, ..one }).collect::<Vec<_>>();
    assert_eq!(MAX_MARKERS, 64);
    scene.set_markers(set(MAX_MARKERS)).expect("64 markers");
    assert_eq!(scene.markers().len(), 64);
    // However many fit on screen, no more than 64 are ever reported.
    assert!(frame(&scene).1.len() <= MAX_MARKERS);
    assert_eq!(scene.set_markers(set(MAX_MARKERS + 1)), Err(MarkerError::TooMany(65)));
    assert_eq!(scene.markers().len(), 64, "the last set stands");
    let mut twice = set(2);
    twice[1].id = 0;
    assert_eq!(scene.set_markers(twice), Err(MarkerError::DuplicateId(0)));
    let mut nowhere = set(1);
    nowhere[0].floor = 9;
    assert_eq!(scene.set_markers(nowhere), Err(MarkerError::UnknownFloor(0)));
    let mut nan = set(1);
    nan[0].position.x = f32::NAN;
    assert_eq!(scene.set_markers(nan), Err(MarkerError::NotFinite(0)));
    assert!(scene.marker_position(9, 0.0, 0.0).is_none());
    assert_eq!(scene.markers().len(), 64);
}

#[test]
fn a_route_has_a_leg_per_storey_walked_with_its_landings() {
    let pkg = open_station(&StationOptions::v1_2());
    let levels = pkg.levels();
    let level = |id: &str| levels.index_of(id).expect("a level");
    let route = plan_route(&pkg, nodes::ENTRANCE, nodes::PLATFORM_3F);
    let walked: Vec<_> = route.legs.iter().map(|l| l.level).collect();
    assert_eq!(walked, [level("level-1f"), level("level-2f"), level("level-3f")]);
    for (i, leg) in route.legs.iter().enumerate() {
        assert!(!leg.points.is_empty());
        // The landings are the leg's own first and last points, on its level.
        if let Some(entry) = leg.entry {
            assert_eq!(entry.enu, route.points[leg.points.start].enu);
            assert_eq!(entry.other_level, route.legs[i - 1].level);
        }
        if let Some(exit) = leg.exit {
            assert_eq!(exit.enu, route.points[leg.points.end - 1].enu);
            assert_eq!(exit.other_level, route.legs[i + 1].level);
            assert_eq!(exit.connector, route.legs[i + 1].entry.expect("an entry").connector);
        }
    }
    assert!(route.legs[0].entry.is_none() && route.legs[2].exit.is_none());
    assert_eq!(route.legs[0].exit.expect("an exit").connector, Some(ConnectorKind::Escalator));
    let up = route.legs[1].entry.expect("an entry");
    assert!((up.enu[2] - 6.0).abs() < 0.01, "the 2F landing is on 2F: {up:?}");

    // A lift from 1F straight to 3F: the storey between is no leg.
    let ride = plan_route(&pkg, nodes::PLATFORM_B1, nodes::PLATFORM_3F);
    let walked: Vec<_> = ride.legs.iter().map(|l| l.level).collect();
    assert_eq!(walked, [level("level-b1f"), level("level-1f"), level("level-3f")]);
    assert_eq!(ride.legs[1].exit.expect("an exit").connector, Some(ConnectorKind::Elevator));
    assert_eq!(ride.legs[2].entry.expect("an entry").other_level, level("level-1f"));
}

#[test]
fn showing_a_route_leg_pages_the_plan_to_its_storey_and_frames_it() {
    let pkg = open_station(&StationOptions::v1_2());
    let assets = Arc::new(SceneAssets::from_package(&pkg, &SceneOptions::default()).expect("scene assets"));
    let mut scene = Scene::new(assets, 390, 844);
    // A sheet over the bottom third and a rail on the right.
    scene.set_viewport(Viewport::new(390, 844).with_padding_pt(60.0, 0.0, 300.0, 0.0));
    scene.camera_mut().set_obstacles(Obstacles::new(&[[340.0, 200.0, 390.0, 420.0]]).expect("a rail"));
    assert!(!scene.show_route_leg(0), "no route, no leg");
    let route = plan_route(&pkg, nodes::ENTRANCE, nodes::PLATFORM_3F);
    scene.set_route(Some(route.clone()));
    assert!(!scene.show_route_leg(3), "a leg it does not have");
    assert_eq!(scene.active_floor(), F1);

    // The whole trip, for scale: a leg framed on its own is closer in than this.
    scene.frame_route();
    scene.settle();
    let whole = scene.camera().goal().span;

    for (leg, floor) in [(1, F2), (2, F3), (0, F1)] {
        assert!(scene.show_route_leg(leg));
        scene.settle();
        assert_eq!(scene.active_floor(), floor);
        let span = scene.camera().goal().span;
        assert!(span < whole * 0.5, "leg {leg} is framed on its own, not with the whole trip: span {span} vs {whole}");
        let camera = scene.camera().snapshot(scene.explode());
        let [x0, y0, x1, y1] = camera.free_area();
        let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        for p in route.leg_points(leg) {
            let s = camera.project(p);
            assert!(s.x >= x0 - 0.5 && s.x <= x1 + 0.5 && s.y >= y0 - 0.5 && s.y <= y1 + 0.5, "leg {leg}: {s:?} outside {:?}", [x0, y0, x1, y1]);
            assert!(!(s.x > 340.5 && s.y > 200.5 && s.y < 419.5), "leg {leg}: {s:?} under the rail");
            (lo, hi) = ([lo[0].min(s.x), lo[1].min(s.y)], [hi[0].max(s.x), hi[1].max(s.y)]);
        }
        // Fitted: the leg fills the clear part of the free area across one axis or the other.
        let fill = ((hi[0] - lo[0]) / (340.0 - x0)).max((hi[1] - lo[1]) / (y1 - y0));
        assert!(fill > 0.5, "leg {leg} fills {fill} of the clear area");
    }

    // In 3D the storey changes and the whole route stays framed.
    scene.set_mode(ViewMode::Oblique3d);
    scene.frame_route();
    scene.settle();
    let overview = scene.camera().goal();
    assert!(scene.show_route_leg(1));
    scene.settle();
    assert_eq!(scene.active_floor(), F2);
    let rig = scene.camera().goal();
    assert!((rig.span - overview.span).abs() < 1e-3 && (rig.azimuth - overview.azimuth).abs() < 1e-5, "{rig:?} vs {overview:?}");
}

#[test]
fn result_set_emits_result_pins_quiets_other_labels_and_clears_cleanly() {
    let mut scene = plan_scene();
    let (baseline_labels, baseline_markers) = frame(&scene);
    assert!(baseline_labels.len() > 2, "normal map shows multiple POI labels");
    assert!(baseline_markers.is_empty());

    // Pick two POIs on 1F to put into the active result set.
    let f1_pois: Vec<u32> = scene
        .assets()
        .labels
        .iter()
        .filter_map(|s| match s.kind {
            LabelKind::Poi(poi) if s.floor == F1 => Some(poi),
            _ => None,
        })
        .take(2)
        .collect();
    assert_eq!(f1_pois.len(), 2);

    assert_eq!(scene.set_result_set(&f1_pois), 2);
    let (quiet_labels, result_markers) = frame(&scene);
    assert!(quiet_labels.is_empty(), "non-matching regular POI labels go quiet: {quiet_labels:?}");
    assert!(!result_markers.is_empty());
    assert!(result_markers.iter().all(|m| m.class == MarkerClass::ResultPin));
    for m in &result_markers {
        let src = scene.assets().labels[m.id as usize];
        assert!(matches!(src.kind, LabelKind::Poi(p) if f1_pois.contains(&p)));
    }

    // Clearing restores regular POI labels immediately.
    assert_eq!(scene.set_result_set(&[]), 0);
    let (restored_labels, restored_markers) = frame(&scene);
    assert!(restored_markers.is_empty());
    assert_eq!(restored_labels.len(), baseline_labels.len());
}

#[test]
fn dense_500_pin_result_set_stays_bounded_and_within_frame_budget() {
    use knz_scene::labels::LabelSource;
    use knz_scene::math::vec3;

    let pkg = open_station(&StationOptions::v1_2());
    let mut assets = SceneAssets::from_package(&pkg, &SceneOptions::default()).expect("scene assets");
    let base_poi_count = assets.poi_ids.len() as u32;
    let mut result_pois = Vec::with_capacity(500);
    for i in 0..500u32 {
        let poi_idx = base_poi_count + i;
        let col = (i % 25) as f32;
        let row = (i / 25) as f32;
        assets.poi_ids.push(format!("poi-dense-{i}"));
        assets.poi_units.push(None);
        assets.labels.push(LabelSource {
            kind: LabelKind::Poi(poi_idx),
            position: vec3(-60.0 + col * 5.0, 0.0, -35.0 + row * 3.5),
            floor: F1,
            tier: 1,
            priority: 3.0,
        });
        result_pois.push(poi_idx);
    }

    let mut scene = Scene::new(Arc::new(assets), 390, 844);
    assert!(scene.set_active_floor(F1));
    scene.frame_station();
    scene.settle();

    assert_eq!(scene.set_result_set(&result_pois), 500);

    let mut scratch = LabelScratch::default();
    let mut visible = Vec::new();
    let options = LabelOptions::default();
    // Warm up scratch buffers.
    scene.visible_labels(&options, &mut scratch, &mut visible);
    assert!(scratch.visible_markers().len() <= MAX_RESULT_PINS, "capped at {MAX_RESULT_PINS}");
    assert!(!scratch.visible_markers().is_empty(), "visible pins emitted");
    assert!(visible.is_empty(), "regular POI labels stay quiet");

    let start = std::time::Instant::now();
    for _ in 0..120 {
        scene.visible_labels(&options, &mut scratch, &mut visible);
    }
    let avg_ms = start.elapsed().as_secs_f64() * 1000.0 / 120.0;
    assert!(avg_ms < 5.0, "500-pin result set label pass took {avg_ms:.3} ms/frame (budget < 5 ms debug)");
}
