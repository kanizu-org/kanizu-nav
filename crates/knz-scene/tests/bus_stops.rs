//! Bus-stop artwork belongs to its floor and must survive progressive loading and GPU reuploads.
use knz_core::{LoadedPackage, OpenOptions};
use knz_scene::testkit::{synthetic_station, StationOptions};
use knz_scene::{SceneAssets, SceneOptions};
use serde_json::json;
use std::ops::ControlFlow;

const STREET: usize = 1;

fn station(bus: bool) -> LoadedPackage {
    let mut f = synthetic_station(&StationOptions::v1_2());
    if bus {
        let p = &mut f.pois["pois"][0];
        p["category"] = json!("bus");
        p["name"] = json!({"ja":"東口バス４番のりば","en":"Bus stop 4"});
    }
    LoadedPackage::from_vec(f.build(), &OpenOptions::default()).unwrap()
}

#[test]
fn signs_belong_only_to_the_matching_3d_floor_in_all_load_paths() {
    let options = SceneOptions::default();
    let before = SceneAssets::from_package(&station(false), &options).unwrap();
    let pkg = station(true);
    let assets = SceneAssets::from_package(&pkg, &options).unwrap();
    let f = &assets.floors[STREET];
    assert!(f.meshes.len() > before.floors[STREET].meshes.len());
    for (i, other) in assets.floors.iter().enumerate() {
        if i != STREET {
            assert_eq!(other.meshes.len(), before.floors[i].meshes.len());
        }
        assert_eq!(other.slab_bounds, before.floors[i].slab_bounds);
    }
    assert_eq!(assets.bounds, before.bounds);
    let marker = &assets.meshes[f.meshes.end as usize - 1];
    assert!(marker.triangle_count() > 0);
    let staged = SceneAssets::decode_floor_3d(&pkg, STREET, f.group, &Default::default(), &options.palette, true).unwrap().unwrap();
    assert_eq!(staged.chunks.len(), f.meshes.len());
    assert_eq!(staged.bounds, f.slab_bounds);
    assert_eq!(staged.chunks.last().unwrap().indices, marker.indices);
    let mut replayed = false;
    assets
        .decode_geometry(&pkg, false, |start, chunks| {
            if start == f.meshes.start {
                assert_eq!(chunks.last().unwrap().indices, marker.indices);
                replayed = true;
            }
            ControlFlow::Continue(())
        })
        .unwrap();
    assert!(replayed);
}

#[test]
fn fallback_plan_does_not_draw_3d_signs_flat() {
    let mut fixture = synthetic_station(&StationOptions::legacy());
    let p = &mut fixture.pois["pois"][0];
    p["category"] = json!("bus_stop");
    let pkg = LoadedPackage::from_vec(fixture.build(), &OpenOptions::default()).unwrap();
    let assets = SceneAssets::from_package(&pkg, &SceneOptions::default()).unwrap();
    let post = assets.floors[STREET].meshes.end - 1;
    let mut scene = knz_scene::Scene::new(assets.into(), 800, 600);
    scene.set_active_floor(STREET);
    scene.set_mode(knz_scene::ViewMode::Oblique3d);
    scene.frame_station();
    scene.settle();
    assert!(scene.snapshot().opaque.iter().any(|draw| draw.mesh == post));
    scene.set_mode(knz_scene::ViewMode::Plan2d);
    scene.settle();
    assert!(!scene.snapshot().opaque.iter().any(|draw| draw.mesh == post));
}

#[test]
fn one_post_per_position_and_only_a_unique_bay_on_the_same_level_gets_paint() {
    use knz_core::testkit::Geo;
    let fixture = synthetic_station(&StationOptions::v1_2());
    let geo = Geo::default();
    // Outline starts one metre beyond the authored stop. It can serve only that floor.
    let coords = [(-49., -37.), (-49., -34.), (-37., -34.), (-37., -37.), (-49., -37.)].map(|(x, y)| geo.lon_lat(x, y));
    let detail = |level| {
        json!({"type":"Feature","id":"outline","properties":{"level_id":level},
        "geometry":{"type":"LineString","coordinates":coords}})
    };
    let count = |copies, features| {
        let mut f = fixture.clone();
        for i in 0..copies {
            let mut p = f.pois["pois"][0].clone();
            p["poi_id"] = json!(format!("bus-{i}"));
            p["category"] = json!("bus");
            p["name"] = json!({"ja":"バス A2乗り場","en":"Bus stop A2"});
            f.pois["pois"].as_array_mut().unwrap().push(p);
        }
        let data = f.texts.iter_mut().find(|(k, _)| k == "imdf/detail.geojson").unwrap();
        data.1 = serde_json::to_vec(&json!({"type":"FeatureCollection","features":features})).unwrap();
        let pkg = LoadedPackage::from_vec(f.build(), &OpenOptions::default()).unwrap();
        let assets = SceneAssets::from_package(&pkg, &SceneOptions::default()).unwrap();
        assets.floors[STREET].meshes.clone().map(|id| assets.meshes[id as usize].triangle_count()).sum::<usize>()
    };
    let sign = count(1, vec![]);
    assert!(sign > count(0, vec![]));
    assert_eq!(sign, count(2, vec![]));
    assert_eq!(sign, count(1, vec![detail("level-2f")]));
    assert!(count(1, vec![detail("level-1f")]) > sign);
    assert_eq!(sign, count(1, vec![detail("level-1f"), detail("level-1f")]));
}

#[test]
fn authored_stop_mesh_takes_precedence_over_generated_signs_and_road_paint() {
    use knz_scene::testkit::glb_container;
    let mut fixture = synthetic_station(&StationOptions { ground: true, ..StationOptions::v1_2() });
    let (_, glb) = fixture.blobs.iter_mut().find(|(p, _)| p == "3d/floors/1f.glb").unwrap();
    let end = 20 + u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let mut doc: serde_json::Value = serde_json::from_slice(&glb[20..end]).unwrap();
    let node = doc["nodes"].as_array_mut().unwrap().iter_mut().find(|n| n["mesh"].is_number()).unwrap();
    node["extras"]["staNaviBus"] = json!({"stops":["poi-entrance-sw"]});
    *glb = glb_container(&doc, &glb[end + 8..]);
    let geo = knz_core::testkit::Geo::default();
    let coords = [(-49., -37.), (-49., -34.), (-37., -34.), (-37., -37.), (-49., -37.)].map(|(x, y)| geo.lon_lat(x, y));
    let (_, details) = fixture.texts.iter_mut().find(|(p, _)| p == "imdf/detail.geojson").unwrap();
    *details=serde_json::to_vec(&json!({"type":"FeatureCollection","features":[{"type":"Feature","id":"outline","properties":{"level_id":"level-1f"},"geometry":{"type":"LineString","coordinates":coords}}]})).unwrap();
    let load = |bytes| {
        let pkg = LoadedPackage::from_vec(bytes, &OpenOptions::default()).unwrap();
        SceneAssets::from_package(&pkg, &SceneOptions::default()).unwrap()
    };
    let before = load(fixture.build());
    fixture.pois["pois"][0]["category"] = json!("bus_stop");
    fixture.pois["pois"][0]["name"] = json!({"ja":"バス 4番のりば","en":"Bus stop 4"});
    let after = load(fixture.build());
    assert_eq!(before.floors[STREET].meshes, after.floors[STREET].meshes);
    assert_eq!(before.ground_meshes, after.ground_meshes);
    // Same input without the authored tag exercises both the ground and floor jobs.
    let (_, glb) = fixture.blobs.iter_mut().find(|(p, _)| p == "3d/floors/1f.glb").unwrap();
    let start = glb.windows(10).position(|w| w == b"staNaviBus").unwrap();
    glb[start] = b'x';
    let automatic = load(fixture.build());
    assert!(automatic.floors[STREET].meshes.len() > before.floors[STREET].meshes.len());
    assert!(automatic.ground_meshes.len() > before.ground_meshes.len());
}

mod recognition {
    use knz_core::testkit::{Fixture, Geo};
    use knz_core::{LoadedPackage, OpenOptions};
    use knz_scene::testkit::{glb_container, synthetic_station, StationOptions};
    use knz_scene::{SceneAssets, SceneOptions};
    use serde_json::{json, Value};

    use super::STREET;

    /// Triangles on the street floor and in the ground paint.
    fn drawn(f: &Fixture) -> (usize, usize) {
        let pkg = LoadedPackage::from_vec(f.build(), &OpenOptions::default()).unwrap();
        let a = SceneAssets::from_package(&pkg, &SceneOptions::default()).unwrap();
        let count = |r: std::ops::Range<u32>| r.map(|id| a.meshes[id as usize].triangle_count()).sum::<usize>();
        (count(a.floors[STREET].meshes.clone()), count(a.ground_meshes.clone()))
    }

    fn stop(f: &mut Fixture, category: &str, ja: &str, en: &str) {
        let p = &mut f.pois["pois"][0];
        p["category"] = json!(category);
        p["name"] = json!({"ja":ja,"en":en});
    }

    /// A second stop two metres along the outline from the first.
    fn neighbour(f: &mut Fixture, ja: &str) {
        let mut p = f.pois["pois"][0].clone();
        p["poi_id"] = json!("bus-neighbour");
        p["name"] = json!({"ja":ja,"en":"Bus stop"});
        let (lon, lat) = Geo::default().lon_lat(-42., -38.);
        p["lon"] = json!(lon);
        p["lat"] = json!(lat);
        f.pois["pois"].as_array_mut().unwrap().push(p);
    }

    /// A bay outline on the street level beside both stops.
    fn outline(f: &mut Fixture) {
        let coords = [(-49., -37.), (-49., -34.), (-37., -34.), (-37., -37.), (-49., -37.)].map(|(x, y)| Geo::default().lon_lat(x, y));
        let (_, d) = f.texts.iter_mut().find(|(k, _)| k == "imdf/detail.geojson").unwrap();
        let outline = json!({"type":"Feature","id":"outline","properties":{"level_id":"level-1f"},"geometry":{"type":"LineString","coordinates":coords}});
        *d = serde_json::to_vec(&json!({"type":"FeatureCollection","features":[outline]})).unwrap();
    }

    /// Tags a street-floor mesh node as authored artwork for the first stop. A detached copy is not in the scene.
    fn bake_first_stop(f: &mut Fixture, in_scene: bool) {
        let (_, glb) = f.blobs.iter_mut().find(|(p, _)| p == "3d/floors/1f.glb").unwrap();
        let end = 20 + u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let mut doc: Value = serde_json::from_slice(&glb[20..end]).unwrap();
        let nodes = doc["nodes"].as_array_mut().unwrap();
        let idx = nodes.iter().position(|n| n["mesh"].is_number()).unwrap();
        let mut node = nodes[idx].clone();
        node["extras"]["staNaviBus"] = json!({"stops":["poi-entrance-sw"]});
        if in_scene {
            nodes[idx] = node;
        } else {
            nodes.push(node);
        }
        *glb = glb_container(&doc, &glb[end + 8..]);
    }

    #[test]
    fn a_route_number_is_not_a_bay_number() {
        let mut f = synthetic_station(&StationOptions::v1_2());
        stop(&mut f, "bus_stop", "空港行き", "Airport shuttle route 205");
        let post = drawn(&f);
        outline(&mut f);
        assert_eq!(post, drawn(&f));
    }

    #[test]
    fn a_signage_code_alone_does_not_make_a_waiting_area_a_stop() {
        let mut f = synthetic_station(&StationOptions::v1_2());
        let before = drawn(&f);
        stop(&mut f, "bus", "A3出口 バス待合スペース", "Bus waiting area by Exit A3");
        f.pois["pois"][0]["signage_code"] = json!("A3");
        assert_eq!(before, drawn(&f));
    }

    #[test]
    fn a_qualified_stop_category_still_gets_a_post() {
        let mut f = synthetic_station(&StationOptions::v1_2());
        let before = drawn(&f);
        stop(&mut f, "bus_stop.wheelchair", "東口", "East Gate");
        assert_ne!(before, drawn(&f));
    }

    #[test]
    fn an_unnumbered_neighbour_makes_the_bay_ambiguous() {
        let mut f = synthetic_station(&StationOptions::v1_2());
        stop(&mut f, "bus", "バス 4番のりば", "Bus stop 4");
        let one = drawn(&f);
        neighbour(&mut f, "バス停");
        let posts = drawn(&f);
        assert!(posts.0 > one.0);
        outline(&mut f);
        assert_eq!(posts, drawn(&f));
    }

    #[test]
    fn artwork_for_one_stop_leaves_the_others_their_posts() {
        let mut f = synthetic_station(&StationOptions::v1_2());
        stop(&mut f, "bus", "バス 4番のりば", "Bus stop 4");
        let generated = drawn(&f);
        bake_first_stop(&mut f, true);
        let baked = drawn(&f);
        assert!(baked.0 < generated.0, "the authored stop gets no generated post");
        neighbour(&mut f, "バス 5番のりば");
        assert!(drawn(&f).0 > baked.0, "the other stop still gets one");
    }

    #[test]
    fn a_tagged_node_outside_the_scene_does_not_suppress_paint() {
        let mut f = synthetic_station(&StationOptions { ground: true, ..StationOptions::v1_2() });
        stop(&mut f, "bus", "バス 4番のりば", "Bus stop 4");
        outline(&mut f);
        let visible = drawn(&f);
        bake_first_stop(&mut f, false);
        assert_eq!(visible, drawn(&f));
    }
}
