//! The 2D IMDF plan, against the synthetic station's IMDF.

use std::sync::Arc;

use knz_core::testkit::Fixture;
use knz_core::LoadedPackage;
use knz_scene::plan::{build_level_plan, ink_table, FloorPlan, Ink, NO_UNIT};
use knz_scene::testkit::{open_station, synthetic_station, StationOptions, LEVEL_1F, LEVEL_1F_ANNEX, LEVEL_2F, UNIT_TICKET_OFFICE};
use knz_scene::{PlanPalette, Scene, SceneAssets, SceneOptions, Theme, ViewMode};
use serde_json::{json, Value};

const F1: usize = 1;

fn edited(edit: impl FnOnce(&mut Fixture)) -> LoadedPackage {
    let mut fixture = synthetic_station(&StationOptions::v1_2());
    edit(&mut fixture);
    LoadedPackage::from_vec(fixture.build(), &knz_core::OpenOptions::default()).expect("edited station opens")
}

fn assets(pkg: &LoadedPackage) -> SceneAssets {
    SceneAssets::from_package(pkg, &SceneOptions::default()).expect("scene assets")
}

/// The inks a unit's fill was drawn with.
fn unit_inks(plan: &FloorPlan, unit: &str) -> Vec<Ink> {
    let index = plan.unit_index(unit).unwrap_or_else(|| panic!("{unit} is on the plan"));
    let mut inks: Vec<Ink> = plan.vertices.iter().filter(|v| v.unit == index).map(|v| Ink::ALL[usize::from(v.ink)]).collect();
    inks.dedup();
    inks
}

fn geojson<'a>(fixture: &'a mut Fixture, name: &str) -> &'a mut Vec<u8> {
    &mut fixture.texts.iter_mut().find(|(n, _)| n == name).unwrap_or_else(|| panic!("{name} is packed")).1
}

#[test]
fn one_level_is_built_alone_and_the_others_are_skipped() {
    let pkg = open_station(&StationOptions::v1_2());
    let plan = build_level_plan(&pkg, LEVEL_1F.0).expect("plan");
    // 1F's units, and none of the annex's or another storey's.
    let mut units: Vec<&str> = plan.units.iter().map(|u| &**u).collect();
    units.sort_unstable();
    let mut expected = vec![
        "unit-1f-concourse",
        "unit-1f-paid-concourse",
        UNIT_TICKET_OFFICE,
        "unit-1f-restroom",
        "unit-1f-lockers",
        "unit-1f-stairs-c",
        "unit-1f-esc-d",
        "unit-1f-ev-a",
        "unit-1f-ev-b",
    ];
    expected.extend((1..=6).map(|i| format!("unit-1f-shop-{i}")).map(|s| &*Box::leak(s.into_boxed_str())));
    expected.sort_unstable();
    assert_eq!(units, expected);
    assert!(plan.triangle_count() > 0 && !plan.segments.is_empty());
    assert!(plan.vertices.iter().all(|v| v.position.iter().all(|c| c.is_finite())));
    // Every fill is a level, a unit or a fixture of 1F: inside the level's outline.
    let [x0, z0] = [plan.bounds.min.x, plan.bounds.min.z];
    let [x1, z1] = [plan.bounds.max.x, plan.bounds.max.z];
    assert!(x0 >= -80.5 && x1 <= 60.5 && z0 >= -40.5 && z1 <= 40.5, "1F spans {x0}..{x1} × {z0}..{z1}");

    let annex = build_level_plan(&pkg, LEVEL_1F_ANNEX.0).expect("plan");
    assert_eq!(annex.units.iter().map(|u| &**u).collect::<Vec<_>>(), ["unit-1f-annex"]);
    assert!(build_level_plan(&pkg, "no-such-level").expect("plan").is_empty());
}

#[test]
fn every_storey_with_imdf_gets_a_plan_and_a_shared_shell() {
    let pkg = open_station(&StationOptions::v1_2());
    let assets = assets(&pkg);
    assert!(assets.warnings.is_empty(), "{:?}", assets.warnings);
    let plans = &assets.plans;
    assert_eq!(plans.floors.len(), assets.floors.len());
    assert!((0..assets.floors.len()).all(|f| plans.floor(f).is_some()));
    // 1F carries the annex too: both levels share its mesh.
    let f1 = plans.floor(F1).expect("1F");
    assert!(f1.unit_index("unit-1f-annex").is_some() && f1.unit_index("unit-1f-concourse").is_some());
    // The venue is drawn once, under whichever storey is shown.
    assert!(!plans.shell.is_empty() && plans.shell.units.is_empty());
    // Built alone, a level comes out as it does inside its storey.
    let alone = build_level_plan(&pkg, LEVEL_2F.0).expect("plan");
    assert_eq!(alone.geometry_hash(), plans.floor(2).expect("2F").geometry_hash());
}

/// Pins the plans' geometry: a change to scanning, projection, triangulation
/// or outlines shows up here first. Update the numbers only for a change
/// meant to move the geometry.
#[test]
fn the_synthetic_plans_are_pinned() {
    let pkg = open_station(&StationOptions::v1_2());
    let plans = assets(&pkg).plans;
    let pins: Vec<(usize, usize, usize, u64)> =
        plans.floors.iter().chain([&plans.shell]).map(|p| (p.vertices.len(), p.indices.len() / 3, p.segments.len(), p.geometry_hash())).collect();
    assert_eq!(pins, PINS, "{pins:#?}");
}

/// `(fill vertices, fill triangles, outline segments, hash)` of B1F, 1F (with
/// the annex), 2F, 3F and the shell.
const PINS: [(usize, usize, usize, u64); 5] = [
    (24, 12, 28, 4347842034997130694),
    (136, 104, 152, 1534482620735101831),
    (82, 74, 91, 1496528292333275772),
    (48, 48, 51, 665532399665282527),
    (4, 2, 4, 2309153961970706791),
];

#[test]
fn inks_resolve_per_theme_without_a_rebuild() {
    let pkg = open_station(&StationOptions::v1_2());
    let mut scene = Scene::new(Arc::new(assets(&pkg)), 1280, 800);
    scene.set_mode(ViewMode::Plan2d);
    scene.set_active_floor(F1);
    scene.settle();
    let light = scene.snapshot().plan.expect("plan").inks;
    assert_eq!(light, ink_table(&PlanPalette::LIGHT));
    scene.set_theme(Theme::STA_NAVI_DARK);
    let dark = scene.snapshot().plan.expect("plan").inks;
    assert_eq!(dark, ink_table(&PlanPalette::DARK));
    assert_ne!(light[Ink::Free as usize], dark[Ink::Free as usize]);
}

#[test]
fn plan_view_draws_the_plan_instead_of_massing_circulation_and_props() {
    let pkg = open_station(&StationOptions::v1_2());
    let mut scene = Scene::new(Arc::new(assets(&pkg)), 1280, 800);
    scene.set_mode(ViewMode::Plan2d);
    scene.set_active_floor(F1);
    scene.settle();
    assert!(scene.select_unit(Some(UNIT_TICKET_OFFICE)));
    let frame = scene.snapshot();
    let plan = frame.plan.as_ref().expect("plan");
    assert_eq!(plan.floors.iter().map(|d| d.floor).collect::<Vec<_>>(), [F1]);
    let f1 = scene.assets().plans.floor(F1).expect("1F");
    assert_eq!(plan.floors[0].highlight_unit, f1.unit_index(UNIT_TICKET_OFFICE).expect("on the plan"));
    assert!(frame.opaque.is_empty() && frame.glass.is_empty() && frame.ghost.is_empty() && frame.props.is_empty());
    assert_eq!(plan.shell_y, scene.assets().floors[F1].y);

    // Nothing selected: no unit is tinted.
    scene.select_unit(None);
    assert_eq!(scene.snapshot().plan.expect("plan").floors[0].highlight_unit, NO_UNIT);

    // 3D is drawn from the meshes, as before.
    scene.set_mode(ViewMode::Oblique3d);
    scene.settle();
    let frame = scene.snapshot();
    assert!(frame.plan.is_none() && !frame.opaque.is_empty());
}

#[test]
fn without_imdf_the_plan_falls_back_to_the_floor_meshes() {
    let pkg = open_station(&StationOptions::legacy());
    let assets = assets(&pkg);
    assert!(assets.plans.is_empty() && assets.warnings.is_empty(), "{:?}", assets.warnings);
    let mut scene = Scene::new(Arc::new(assets), 1280, 800);
    scene.set_mode(ViewMode::Plan2d);
    scene.set_active_floor(F1);
    scene.settle();
    let frame = scene.snapshot();
    assert!(frame.plan.is_none() && !frame.opaque.is_empty());

    // Plans can be turned off: the same fallback.
    let pkg = open_station(&StationOptions::v1_2());
    let off = SceneAssets::from_package(&pkg, &SceneOptions { plans: false, ..SceneOptions::default() }).expect("assets");
    assert!(off.plans.is_empty());
}

#[test]
fn unzoned_units_take_their_category_colour() {
    let pkg = open_station(&StationOptions::v1_2());
    let f1 = build_level_plan(&pkg, LEVEL_1F.0).expect("plan");
    assert_eq!(unit_inks(&f1, "unit-1f-concourse"), [Ink::Free]);
    assert_eq!(unit_inks(&f1, "unit-1f-paid-concourse"), [Ink::Paid]);
    assert_eq!(unit_inks(&f1, UNIT_TICKET_OFFICE), [Ink::Facilities]);
    assert_eq!(unit_inks(&f1, "unit-1f-lockers"), [Ink::Restricted]);
    assert_eq!(unit_inks(&f1, "unit-1f-esc-d"), [Ink::StairsEscalators]);
}

#[test]
fn fare_zones_on_the_graph_tint_the_concourses_they_cover() {
    // The paid side of the main gate is an express fare zone, and part of the
    // free concourse is put inside a paid one: their nodes name their units.
    let pkg = edited(|fixture| {
        let units = [
            (105, "unit-1f-paid-concourse"),
            (106, "unit-1f-paid-concourse"),
            (101, "unit-1f-concourse"),
            (102, "unit-1f-concourse"),
            (107, "unit-1f-concourse"),
        ];
        for node in fixture.graph["nodes"].as_array_mut().expect("nodes") {
            if let Some((_, unit)) = units.iter().find(|(id, _)| node["id"] == json!(id)) {
                node["unit_id"] = json!(unit);
            }
        }
        for edge in fixture.graph["edges"].as_array_mut().expect("edges") {
            let ends = (edge["from"].as_u64(), edge["to"].as_u64());
            let zone = match ends {
                (Some(105), Some(106)) => "Express-East",
                (Some(101), Some(102)) | (Some(102), Some(107)) => "zone-a",
                _ => continue,
            };
            edge["fare_zone_id"] = json!(zone);
            edge["paid_zone"] = json!(true);
        }
    });
    let f1 = build_level_plan(&pkg, LEVEL_1F.0).expect("plan");
    assert_eq!(unit_inks(&f1, "unit-1f-paid-concourse"), [Ink::ExpressPaid]);
    assert_eq!(unit_inks(&f1, "unit-1f-concourse"), [Ink::Paid]);
    // A room keeps its category's colour whatever zone its node is in.
    assert_eq!(unit_inks(&f1, UNIT_TICKET_OFFICE), [Ink::Facilities]);
    // And the storey's plan inside the scene assets agrees.
    let assets = assets(&pkg);
    assert_eq!(unit_inks(assets.plans.floor(F1).expect("1F"), "unit-1f-concourse"), [Ink::Paid]);
}

#[test]
fn degenerate_and_pinched_polygons_neither_panic_nor_poison_the_plan() {
    let geo = knz_core::testkit::Geo::default();
    let ring = |points: &[[f64; 2]]| -> Vec<[f64; 2]> {
        let mut ring: Vec<[f64; 2]> = points.iter().map(|&[e, n]| geo.lon_lat(e, n).into()).collect();
        ring.push(ring[0]);
        ring
    };
    let unit = |id: &str, geometry: Value| json!({ "type": "Feature", "id": id, "feature_type": "unit", "geometry": geometry, "properties": { "category": "walkway", "level_id": LEVEL_1F.0 } });
    let odd = [
        // Two squares touching at one corner (a pinch), as one ring.
        unit(
            "odd-pinch",
            json!({ "type": "Polygon", "coordinates": [ring(&[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [8.0, 4.0], [8.0, 8.0], [4.0, 8.0], [4.0, 4.0], [0.0, 4.0]])] }),
        ),
        // No area at all.
        unit("odd-flat", json!({ "type": "Polygon", "coordinates": [ring(&[[0.0, 0.0], [5.0, 0.0], [10.0, 0.0]])] })),
        // A ring of one repeated point, and one too short to close.
        unit("odd-point", json!({ "type": "Polygon", "coordinates": [ring(&[[1.0, 1.0], [1.0, 1.0], [1.0, 1.0]])] })),
        unit("odd-short", json!({ "type": "Polygon", "coordinates": [[[139.0, 35.0]]] })),
        // A hole larger than its outline, and a self-crossing bow tie.
        unit(
            "odd-hole",
            json!({ "type": "Polygon", "coordinates": [ring(&[[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]]), ring(&[[-1.0, -1.0], [3.0, -1.0], [3.0, 3.0], [-1.0, 3.0]])] }),
        ),
        unit("odd-bowtie", json!({ "type": "Polygon", "coordinates": [ring(&[[0.0, 0.0], [6.0, 6.0], [6.0, 0.0], [0.0, 6.0]])] })),
        // Empty and missing geometries, and a multipolygon with an empty part.
        unit("odd-empty", json!({ "type": "Polygon", "coordinates": [] })),
        unit("odd-null", Value::Null),
        unit("odd-multi", json!({ "type": "MultiPolygon", "coordinates": [[], [ring(&[[10.0, 10.0], [12.0, 10.0], [12.0, 12.0]])]] })),
    ];
    let pkg = edited(|fixture| {
        let file = geojson(fixture, "imdf/unit.geojson");
        let mut collection: Value = serde_json::from_slice(file).expect("geojson");
        collection["features"].as_array_mut().expect("features").extend(odd);
        *file = serde_json::to_vec(&collection).expect("geojson");
    });
    let plan = build_level_plan(&pkg, LEVEL_1F.0).expect("odd shapes are drawn as well as they can be");
    assert!(plan.vertices.iter().all(|v| v.position.iter().all(|c| c.is_finite())));
    assert!(plan.segments.iter().all(|s| s.a.iter().chain(&s.b).all(|c| c.is_finite())));
    assert!(plan.indices.iter().all(|&i| (i as usize) < plan.vertices.len()));
    assert!(plan.unit_index("odd-pinch").is_some() && plan.unit_index("unit-1f-concourse").is_some());
    // The pinch is still two squares' worth of fill.
    assert_eq!(unit_inks(&plan, "odd-pinch"), [Ink::Free]);
}

#[test]
fn malformed_imdf_falls_back_to_slabs_with_a_warning() {
    let pkg = edited(|fixture| *geojson(fixture, "imdf/unit.geojson") = b"{\"type\": \"FeatureCollection\", \"features\": [{".to_vec());
    assert!(build_level_plan(&pkg, LEVEL_1F.0).is_err());
    let assets = assets(&pkg);
    assert!(assets.plans.is_empty());
    assert!(assets.warnings.iter().any(|w| w.contains("no 2D plan")), "{:?}", assets.warnings);
}

#[test]
fn stage0_opens_zero_glb_picks_units_and_preserves_feature_ids_on_stage2() {
    use knz_scene::glb::FeatureTable;

    let pkg = open_station(&StationOptions::v1_2());
    let (assets0, mut plan_store, active) = SceneAssets::stage0_from_package(&pkg, None, &SceneOptions::default()).expect("stage0");
    assert_eq!(active, F1);
    assert!(assets0.meshes.is_empty(), "Stage 0 reads zero GLBs");
    assert!(assets0.circulation_spec.is_some(), "Stage 0 parses circulation_spec.json");
    // CPU geometry lives in per-map PlanStore, NOT retained in SceneAssets.
    assert!(!assets0.plans.floors[F1].has_geometry());
    assert!(!assets0.plans.floors[F1].is_empty());
    let active_plan = plan_store.take_floor(F1).expect("active plan in store");
    assert!(active_plan.has_geometry());
    assert!(active_plan.detail_segment_start > 0 && (active_plan.detail_segment_start as usize) < active_plan.segments.len());
    assert!(plan_store.take_shell().is_some());

    // release_geometry drops CPU vecs while keeping metadata counts intact.
    let tris_before = active_plan.triangle_count();
    let bytes_before = active_plan.gpu_bytes();
    let mut released = active_plan.clone();
    released.release_geometry();
    assert!(!released.has_geometry());
    assert!(released.vertices.is_empty() && released.indices.is_empty() && released.segments.is_empty());
    assert_eq!(released.triangle_count(), tris_before);
    assert_eq!(released.gpu_bytes(), bytes_before);

    // Stage 0 2D picking resolves units & POIs without any 3D GLBs loaded.
    let mut scene = Scene::new(Arc::new(assets0), 1280, 800);
    scene.settle();
    let prefix_before: FeatureTable = scene.assets().floors[F1].features.clone();
    assert!(!prefix_before.is_empty());
    let ticket_feat_before = prefix_before.find(UNIT_TICKET_OFFICE).expect("ticket office seeded in Stage 0");
    assert!(scene.select_unit(Some(UNIT_TICKET_OFFICE)));
    assert_eq!(scene.selection(), Some((F1, ticket_feat_before)));

    // Project a point inside UNIT_TICKET_OFFICE and verify PlanPick2d hits it.
    let ticket_poi = pkg.pois().all().iter().find(|p| p.unit_id.as_deref() == Some(UNIT_TICKET_OFFICE)).expect("ticket office POI");
    let cam = scene.camera().snapshot(1.0);
    let projected = cam.project(knz_scene::math::Vec3::from_enu(ticket_poi.xyz));
    let hit = scene.pick_among(projected.x, projected.y, &knz_scene::PickOptions::default(), &[]).expect("PlanPick2d hits ticket office");
    assert_eq!(hit.floor, F1);
    assert_eq!(hit.unit_id.as_deref(), Some(UNIT_TICKET_OFFICE));
    assert_eq!(hit.feature, Some(ticket_feat_before));

    // Stage 2 3D floor decode preserves every prefix feature index 0..prefix_before.len()!
    let group = scene.assets().floors[F1].group;
    let palette = scene.assets().palette;
    let decoded = SceneAssets::decode_floor_3d(&pkg, F1, group, &prefix_before, &palette, true).expect("decode").expect("floor 3d");
    for (idx, id) in prefix_before.ids.iter().enumerate() {
        assert_eq!(decoded.features.id(idx as u32), Some(&**id), "prefix index {idx} drifted after Stage 2");
    }
    scene.assets_mut().apply_floor_3d(decoded, &pkg);
    scene.mark_floor_3d_ready(F1);
    assert_eq!(scene.assets().floors[F1].features.find(UNIT_TICKET_OFFICE), Some(ticket_feat_before));
}
