//! Building name labels (`entries.context_labels`), against the synthetic
//! station and its neighbour buildings.

use std::sync::Arc;

use knz_scene::labels::{LabelKind, LabelOptions, LabelScratch, LabelSource, VisibleLabel, TIER_CONTEXT, TIER_CONTEXT_OVER_STATION};
use knz_scene::testkit::{open_station, StationOptions};
use knz_scene::{Scene, SceneAssets, SceneOptions, ViewMode};

const F1: usize = 1;

fn labelled() -> StationOptions {
    StationOptions { ground: true, labels: true, ..StationOptions::v1_2() }
}

fn scene(options: &StationOptions) -> Scene {
    let pkg = open_station(options);
    let assets = Arc::new(SceneAssets::from_package(&pkg, &SceneOptions::default()).expect("scene assets"));
    let mut scene = Scene::new(assets, 390, 844);
    assert!(scene.set_active_floor(F1));
    scene.frame_station();
    scene.settle();
    scene
}

/// Looks at `(east, north)` with `span` metres across the view's height.
fn look(scene: &mut Scene, east: f32, north: f32, span: f32) {
    scene.camera_mut().fly_to(Some(east), Some(north), None, Some(span), None, None);
    scene.settle();
}

fn frame(scene: &Scene) -> Vec<VisibleLabel> {
    let (mut scratch, mut labels) = (LabelScratch::default(), Vec::new());
    scene.visible_labels(&LabelOptions::default(), &mut scratch, &mut labels);
    labels
}

fn buildings(scene: &Scene) -> Vec<(u32, LabelSource)> {
    scene.assets().labels.iter().filter_map(|s| if let LabelKind::Building(i) = s.kind { Some((i, *s)) } else { None }).collect()
}

/// The building indices on show this frame.
fn shown(scene: &Scene) -> Vec<u32> {
    let mut shown: Vec<u32> =
        frame(scene).iter().filter_map(|l| if let LabelKind::Building(i) = scene.assets().labels[l.source as usize].kind { Some(i) } else { None }).collect();
    shown.sort_unstable();
    shown
}

#[test]
fn a_package_without_labels_has_no_building_label() {
    assert!(buildings(&scene(&StationOptions { ground: true, ..StationOptions::v1_2() })).is_empty());
}

#[test]
fn each_label_stands_on_its_roof_after_every_poi_and_floor_tag() {
    let scene = scene(&labelled());
    let all = buildings(&scene);
    assert_eq!(all.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [0, 1, 2, 3, 4], "one source per label, highest priority first");
    let first = scene.assets().labels.iter().position(|s| matches!(s.kind, LabelKind::Building(_))).expect("a building label");
    assert!(scene.assets().labels[first..].iter().all(|s| matches!(s.kind, LabelKind::Building(_))), "buildings come last");
    assert_eq!(scene.assets().label_em_widths.len(), scene.assets().labels.len());
    let (_, station) = all[0];
    assert_eq!(station.tier, TIER_CONTEXT_OVER_STATION, "the station's own name stands over its storeys");
    assert!(all[1..].iter().all(|(_, s)| s.tier == TIER_CONTEXT), "{all:?}");
    // On the exact extruded roof (`base_z_m + height_m`) when height is known, on the ground when not.
    let (_, tower) = all[1];
    assert!((tower.position.y - 37.5).abs() < 1e-3 && (tower.position.x - 155.0).abs() < 0.5 && (tower.position.z - 115.0).abs() < 0.5, "{tower:?}");
    let (_, hall) = all[2];
    assert!((hall.position.y - 24.0).abs() < 1e-3, "{hall:?}");
    assert_eq!(all[4].1.position.y, 0.0);
    // East Tower carries a logo while West Hall does not (both have 4-cell JA / ~5-cell EN names):
    // the logo adds extra collision width so adjacent labels do not overlap the logo.
    let tower_em = scene.assets().label_em_widths[first + 1];
    let hall_em = scene.assets().label_em_widths[first + 2];
    assert!(tower_em > hall_em + 1.5, "logo widens collision budget: tower={tower_em}, hall={hall_em}");
}

#[test]
fn zoomed_out_the_higher_priority_name_wins_a_collision() {
    let mut scene = scene(&labelled());
    // 800 m across 844 pt: about 0.95 m/pt, past both context bands, and wide enough for every neighbour.
    look(&mut scene, 0.0, -40.0, 800.0);
    assert!(scene.camera().snapshot(1.0).metres_per_point() > LabelOptions::default().tier1_max_mpp);
    // The tower, the hall and the annex; the low annex 3 m from the tower gives way to it,
    // and the station's own name gives way to the landmarks drawn over its plan.
    assert_eq!(shown(&scene), [1, 2, 3]);
}

#[test]
fn building_names_leave_the_close_up_floor_plan_to_its_pois() {
    let mut scene = scene(&labelled());
    let options = LabelOptions::default();
    // Between the bands, a name beside the station shows.
    look(&mut scene, 130.0, -60.0, 330.0);
    let mpp = scene.camera().snapshot(1.0).metres_per_point();
    assert!(mpp > options.tier2_max_mpp && mpp < options.tier1_max_mpp, "{mpp}");
    assert_eq!(shown(&scene), [1, 3]);
    // Close up on the tower, where tenants would be named, no building name is drawn at all.
    look(&mut scene, 155.0, -115.0, 150.0);
    assert!(scene.camera().snapshot(1.0).metres_per_point() < options.tier2_max_mpp);
    assert!(shown(&scene).is_empty());
}

#[test]
fn a_poi_label_keeps_its_room_against_any_building_name() {
    let mut scene = scene(&labelled());
    look(&mut scene, 0.0, -40.0, 600.0);
    let labels = frame(&scene);
    let pois: Vec<_> = labels.iter().filter(|l| matches!(scene.assets().labels[l.source as usize].kind, LabelKind::Poi(_))).collect();
    let names: Vec<_> = labels.iter().filter(|l| matches!(scene.assets().labels[l.source as usize].kind, LabelKind::Building(_))).collect();
    assert!(!names.is_empty());
    // Claim order: every POI label is placed before the first building name.
    let first_name = labels.iter().position(|l| matches!(scene.assets().labels[l.source as usize].kind, LabelKind::Building(_))).expect("a name");
    assert!(labels[first_name..].iter().all(|l| matches!(scene.assets().labels[l.source as usize].kind, LabelKind::Building(_))), "{pois:?} {names:?}");
}

#[test]
fn in_three_d_a_name_floats_over_its_roof_whatever_storeys_are_on_show() {
    let mut scene = scene(&labelled());
    scene.set_mode(ViewMode::Oblique3d);
    look(&mut scene, 0.0, -40.0, 800.0);
    let labels = frame(&scene);
    let tower = scene.assets().labels.iter().position(|s| s.kind == LabelKind::Building(1)).expect("the tower");
    let drawn = labels.iter().find(|l| l.source as usize == tower).expect("the tower's name is on show in 3D");
    let camera = scene.camera().snapshot(scene.explode());
    let source = scene.assets().labels[tower];
    let roof = camera.project(source.position + knz_scene::math::vec3(0.0, LabelOptions::default().lift_m, 0.0));
    let ground = camera.project(knz_scene::math::vec3(source.position.x, 0.0, source.position.z));
    assert!((drawn.x - roof.x).abs() < 0.5 && (drawn.y - roof.y).abs() < 0.5, "{drawn:?} {roof:?}");
    assert!(roof.y < ground.y - 5.0, "lifted above its footprint on screen: {roof:?} {ground:?}");
}

#[test]
fn tapping_a_building_label_passes_through_to_station_content_underneath() {
    use knz_scene::PickOptions;
    let mut scene = scene(&labelled());
    look(&mut scene, 0.0, 0.0, 700.0);
    // Pick a visible unit on the active floor, then fabricate a visible building label right on top of it:
    // `pick_with_labels` must pass through the building label instead of swallowing the tap as a floor tag.
    let floor = &scene.assets().floors[F1];
    let center = floor.slab_bounds().center();
    let pt = scene.camera().snapshot(scene.explode()).project(knz_scene::math::vec3(center.x, floor.y, center.z));
    let baseline = scene.pick_with(pt.x, pt.y, &PickOptions { hit_radius_pt: 0.0, ..PickOptions::default() }).expect("unit under center");
    let building_src = scene.assets().labels.iter().position(|s| matches!(s.kind, LabelKind::Building(_))).expect("building label source") as u32;
    let fake_drawn = [VisibleLabel {
        source: building_src,
        x: pt.x,
        y: pt.y,
        depth: pt.depth,
        tier: TIER_CONTEXT_OVER_STATION,
        degrade: knz_scene::labels::DegradeLevel::Full,
        side: knz_scene::labels::LabelSide::Right,
        leaving: false,
    }];
    let through = scene
        .pick_among(pt.x, pt.y, &PickOptions { hit_radius_pt: 24.0, ..PickOptions::default() }, &fake_drawn)
        .expect("tap must pass through building label to underlying unit");
    assert_eq!(through.unit_id, baseline.unit_id);
}
