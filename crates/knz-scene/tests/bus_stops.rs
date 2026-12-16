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

/// Exit codes, route numbers, joined bays, aliases across levels, group-node artwork and the flat 2D fallback.
mod labels_levels_and_fallback {
    use knz_core::testkit::{Fixture, Geo};
    use knz_core::{LoadedPackage, OpenOptions};
    use knz_scene::mesh::MeshChunk;
    use knz_scene::testkit::{glb_container, synthetic_station, StationOptions};
    use knz_scene::{Scene, SceneAssets, SceneOptions, ViewMode};
    use serde_json::{json, Value};

    use super::STREET;

    fn street() -> Fixture {
        synthetic_station(&StationOptions { ground: true, ..StationOptions::v1_2() })
    }

    fn assets(f: &Fixture) -> SceneAssets {
        let pkg = LoadedPackage::from_vec(f.build(), &OpenOptions::default()).unwrap();
        SceneAssets::from_package(&pkg, &SceneOptions::default()).unwrap()
    }

    /// Triangles on the street floor and in the ground paint.
    fn drawn(f: &Fixture) -> (usize, usize) {
        let a = assets(f);
        let count = |r: std::ops::Range<u32>| r.map(|id| a.meshes[id as usize].triangle_count()).sum::<usize>();
        (count(a.floors[STREET].meshes.clone()), count(a.ground_meshes.clone()))
    }

    /// The generated post and the generated street paint: the last floor and ground meshes.
    fn post_and_paint(f: &Fixture) -> (MeshChunk, MeshChunk) {
        let a = assets(f);
        (a.meshes[a.floors[STREET].meshes.end as usize - 1].clone(), a.meshes[a.ground_meshes.end as usize - 1].clone())
    }

    fn same(a: &(MeshChunk, MeshChunk), b: &(MeshChunk, MeshChunk)) -> bool {
        let eq = |x: &MeshChunk, y: &MeshChunk| x.vertices == y.vertices && x.indices == y.indices && x.model == y.model;
        eq(&a.0, &b.0) && eq(&a.1, &b.1)
    }

    fn stop(f: &mut Fixture, category: &str, ja: &str, en: &str) {
        let p = &mut f.pois["pois"][0];
        p["category"] = json!(category);
        p["name"] = json!({"ja":ja,"en":en});
    }

    fn outline(f: &mut Fixture, corners: [(f64, f64); 5]) {
        let coords = corners.map(|(x, y)| Geo::default().lon_lat(x, y));
        let (_, d) = f.texts.iter_mut().find(|(k, _)| k == "imdf/detail.geojson").unwrap();
        let outline = json!({"type":"Feature","id":"outline","properties":{"level_id":"level-1f"},"geometry":{"type":"LineString","coordinates":coords}});
        *d = serde_json::to_vec(&json!({"type":"FeatureCollection","features":[outline]})).unwrap();
    }

    /// A bay outline beside the first stop.
    fn bay(f: &mut Fixture) {
        outline(f, [(-49., -37.), (-49., -34.), (-37., -34.), (-37., -37.), (-49., -37.)]);
    }

    fn glb_doc(f: &mut Fixture) -> (&mut Vec<u8>, Value, usize) {
        let (_, glb) = f.blobs.iter_mut().find(|(p, _)| p == "3d/floors/1f.glb").unwrap();
        let end = 20 + u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let doc = serde_json::from_slice(&glb[20..end]).unwrap();
        (glb, doc, end)
    }

    #[test]
    fn an_exit_code_does_not_replace_the_bay_number() {
        let mut f = street();
        bay(&mut f);
        stop(&mut f, "bus", "A3出口 バス4番のりば", "Exit A3 Bus stop 4");
        let named = post_and_paint(&f);
        f.pois["pois"][0]["signage_code"] = json!("A3");
        assert!(same(&post_and_paint(&f), &named));
        f.pois["pois"][0]["signage_code"] = Value::Null;
        stop(&mut f, "bus", "バスA3番のりば", "Bus stop A3");
        assert!(!same(&post_and_paint(&f), &named));
    }

    #[test]
    fn route_numbers_and_joined_bays_get_a_blank_post_and_no_paint() {
        for (category, ja, en) in [
            ("bus_stop", "路線205バス停", "Route 205 Bus Stop"),
            ("bus", "バス4、5番のりば", "Bus stops 4 and 5"),
            ("bus", "バス４・５番のりば", "Bus stops 4 and 5"),
        ] {
            let mut f = street();
            stop(&mut f, category, "バス停", "Bus stop");
            let blank = drawn(&f);
            stop(&mut f, category, ja, en);
            assert_eq!(drawn(&f), blank, "{ja}");
            bay(&mut f);
            assert_eq!(drawn(&f), blank, "{ja} with an outline");
        }
    }

    #[test]
    fn a_waiting_room_beside_a_stop_gets_no_sign_or_paint() {
        let mut f = street();
        let empty = drawn(&f);
        stop(&mut f, "bus", "バス4番のりば前 待合室", "Waiting room near Bus stop 4");
        bay(&mut f);
        assert_eq!(drawn(&f), empty);
    }

    #[test]
    fn a_facility_named_after_a_numbered_stop_gets_no_sign_or_paint() {
        let mut f = street();
        let empty = drawn(&f);
        bay(&mut f);
        for (ja, en) in [("", "Bus stop 4 waiting room"), ("バス4番のりば", "Bus stop 4 waiting room"), ("バス4番のりば(待合室)", "Bus stop 4")]
        {
            stop(&mut f, "bus", ja, en);
            assert_eq!(drawn(&f), empty, "{ja} / {en}");
        }
        stop(&mut f, "bus_stop", "待合室", "Waiting room");
        assert_eq!(drawn(&f), empty, "explicit type");
        stop(&mut f, "bus", "バス4番のりば", "Bus stop 4");
        let reference = post_and_paint(&f);
        stop(&mut f, "bus", "バス4番のりば", "Bus stop 4 Airport Limousine");
        assert!(same(&post_and_paint(&f), &reference), "a service name still numbers the stop");
    }

    #[test]
    fn an_english_number_completes_a_generic_japanese_name() {
        let mut f = street();
        bay(&mut f);
        stop(&mut f, "bus", "東口", "Bus stop 4");
        let reference = post_and_paint(&f);
        stop(&mut f, "bus", "バス停", "Bus stop 4");
        assert!(same(&post_and_paint(&f), &reference));
    }

    /// One post at a building boundary, listed under the main building's level
    /// and the annex's. The street paint must not depend on which row comes first.
    #[test]
    fn a_post_listed_on_two_levels_is_painted_in_any_order() {
        let mut f = street();
        stop(&mut f, "bus", "バス4番のりば", "Bus stop 4");
        let (lon, lat) = Geo::default().lon_lat(60., 8.);
        let p = &mut f.pois["pois"][0];
        p["lon"] = json!(lon);
        p["lat"] = json!(lat);
        p["nearest_node_id"] = json!(106);
        outline(&mut f, [(47., 9.), (47., 12.), (59., 12.), (59., 9.), (47., 9.)]);
        let main_only = drawn(&f);
        let mut alias = f.pois["pois"][0].clone();
        alias["poi_id"] = json!("annex-alias");
        alias["nearest_node_id"] = json!(151);
        alias["level_id"] = json!("level-1f-annex");
        let rows = f.pois["pois"].as_array_mut().unwrap();
        rows.push(alias);
        let annex = rows.len() - 1;
        let main_first = drawn(&f);
        f.pois["pois"].as_array_mut().unwrap().swap(0, annex);
        assert_eq!(main_first, drawn(&f));
        assert_eq!(main_first, main_only);
    }

    #[test]
    fn two_numbered_posts_tied_beside_one_outline_leave_it_unpainted() {
        let mut f = street();
        stop(&mut f, "bus", "バス4番のりば", "Bus stop 4");
        let mut p = f.pois["pois"][0].clone();
        p["poi_id"] = json!("bus-neighbour");
        p["name"] = json!({"ja":"バス5番のりば","en":"Bus stop 5"});
        let (lon, lat) = Geo::default().lon_lat(-42., -38.);
        p["lon"] = json!(lon);
        p["lat"] = json!(lat);
        f.pois["pois"].as_array_mut().unwrap().push(p);
        let posts = drawn(&f);
        bay(&mut f);
        assert_eq!(drawn(&f), posts);
    }

    /// Artwork tags on a group node in the scene cover the meshes below it, and only the stops it lists.
    #[test]
    fn a_tag_on_a_parent_node_covers_its_meshes() {
        let mut f = street();
        stop(&mut f, "bus", "バス4番のりば", "Bus stop 4");
        bay(&mut f);
        let generated = drawn(&f);
        let (glb, mut doc, end) = glb_doc(&mut f);
        let child = doc["nodes"][0]["children"][0].as_u64().unwrap();
        assert!(doc["nodes"][child as usize]["mesh"].is_number());
        let parent = doc["nodes"].as_array().unwrap().len();
        doc["nodes"].as_array_mut().unwrap().push(json!({"children":[child],"extras":{"staNaviBus":{"stops":["poi-entrance-sw"]}}}));
        doc["nodes"][0]["children"][0] = json!(parent);
        *glb = glb_container(&doc, &glb[end + 8..]);
        let authored = drawn(&f);
        assert!(authored.0 < generated.0 && authored.1 < generated.1);
        // An unrelated stop on the same level still gets its post.
        let mut other = f.pois["pois"][0].clone();
        other["poi_id"] = json!("other");
        other["name"] = json!({"ja":"バス5番のりば","en":"Bus stop 5"});
        let (lon, lat) = Geo::default().lon_lat(5., -38.);
        other["lon"] = json!(lon);
        other["lat"] = json!(lat);
        f.pois["pois"].as_array_mut().unwrap().push(other);
        assert!(drawn(&f).0 > authored.0);
    }

    /// Street-floor triangles from a staged decode, the same after a reload, and ground triangles.
    fn staged(f: &Fixture) -> (usize, usize) {
        static RUN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("knz-scene-bus-staged-{}-{n}.knznav", std::process::id()));
        std::fs::write(&path, f.build()).unwrap();
        let pkg = LoadedPackage::open_mmap(&path, &OpenOptions::default()).unwrap();
        let options = SceneOptions::default();
        let (mut a, _, active) = SceneAssets::stage0_from_package(&pkg, Some(STREET), &options).unwrap();
        let context = SceneAssets::decode_context_3d(&pkg, &a.floors, &options.palette).unwrap().unwrap();
        a.apply_context_3d(context);
        let mut floor = Vec::new();
        for _ in 0..2 {
            let d = SceneAssets::decode_floor_3d(&pkg, active, a.floors[active].group, &a.floors[active].features, &options.palette, true).unwrap().unwrap();
            floor.push(d.chunks.iter().map(MeshChunk::triangle_count).sum::<usize>());
            a.apply_floor_3d(d, &pkg);
            a.floors[active].meshes = 0..0;
        }
        drop(pkg);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(floor[0], floor[1], "reload");
        (floor[0], a.ground_meshes.clone().map(|id| a.meshes[id as usize].triangle_count()).sum())
    }

    /// A label for two stops gets a blank post and no paint. A facility after a colon gets
    /// nothing. Eager and staged loads agree, on terrain and on the street floor.
    #[test]
    fn a_shared_label_or_a_facility_after_a_colon_is_not_a_numbered_stop() {
        for ground in [true, false] {
            let mut f = synthetic_station(&StationOptions { ground, ..StationOptions::v1_2() });
            bay(&mut f);
            let marks = |f: &Fixture| [drawn(f), staged(f)];
            let none = marks(&f);
            stop(&mut f, "bus", "バス停", "Bus stop");
            let blank = marks(&f);
            stop(&mut f, "bus", "バス4番のりば", "Bus stop 4");
            let four = marks(&f);
            assert!(none != blank && blank != four);
            for (ja, en, want) in [
                ("バス4番のりば／バス5番のりば", "Bus stop 4 / Bus stop 5", blank),
                ("バス4番のりば／バス5番のりば", "", blank),
                ("バス停", "Bus stop 4 and Bus stop 5", blank),
                ("バス4番のりば：待合室", "Bus stop 4: Waiting room", none),
                ("バス4番のりば：待合室", "", none),
                ("", "Bus stop 4: Waiting room", none),
                ("バス4番のりば：空港行き", "Bus stop 4: for Airport Lounge", four),
            ] {
                stop(&mut f, "bus", ja, en);
                assert_eq!(marks(&f), want, "ground={ground} {ja} / {en}");
            }
        }
    }

    /// `[post in 3D, paint in 3D, post in 2D, paint in 2D, ordinary terrain in 2D]`.
    fn modes(a: SceneAssets, staged: bool) -> [bool; 5] {
        let post = a.floors[STREET].meshes.end - 1;
        let paint = a.ground_meshes.end - 1;
        let terrain = a.ground_meshes.start;
        assert!(terrain < paint);
        let mut scene = Scene::new(a.into(), 800, 600);
        scene.set_active_floor(STREET);
        if staged {
            scene.mark_floor_3d_ready(STREET);
        }
        let mut look = |mode| {
            scene.set_mode(mode);
            scene.frame_station();
            scene.settle();
            let snap = scene.snapshot();
            let draws = |mesh| {
                snap.opaque
                    .iter()
                    .chain(&snap.ghost)
                    .chain(&snap.opaque_clipped)
                    .chain(&snap.landing_ghost)
                    .chain(&snap.landing_active)
                    .chain(&snap.glass)
                    .any(|d| d.mesh == mesh)
            };
            [draws(post), draws(paint), draws(terrain)]
        };
        let [post_3d, paint_3d, _] = look(ViewMode::Oblique3d);
        let [post_2d, paint_2d, terrain_2d] = look(ViewMode::Plan2d);
        [post_3d, paint_3d, post_2d, paint_2d, terrain_2d]
    }

    /// A package with ground and detail linework, but no unit plan to draw in 2D.
    fn flat_fallback() -> Fixture {
        let mut f = street();
        stop(&mut f, "bus", "バス4番のりば", "Bus stop 4");
        bay(&mut f);
        f.texts.retain(|(p, _)| !p.starts_with("imdf/") || p == "imdf/detail.geojson" || p == "imdf/manifest.json");
        f
    }

    #[test]
    fn street_paint_stays_off_the_flat_fallback_plan_when_loaded_eagerly() {
        let a = assets(&flat_fallback());
        assert!(a.plans.is_empty());
        assert_eq!(modes(a, false), [true, true, false, false, true]);
    }

    #[test]
    fn street_paint_stays_off_the_flat_fallback_plan_when_loaded_progressively() {
        let path = std::env::temp_dir().join(format!("knz-scene-bus-fallback-{}.knznav", std::process::id()));
        std::fs::write(&path, flat_fallback().build()).unwrap();
        let pkg = LoadedPackage::open_mmap(&path, &OpenOptions::default()).unwrap();
        let options = SceneOptions::default();
        let (mut a, _, active) = SceneAssets::stage0_from_package(&pkg, Some(STREET), &options).unwrap();
        assert_eq!(active, STREET);
        assert!(a.plans.is_empty());
        let floor = SceneAssets::decode_floor_3d(&pkg, active, a.floors[active].group, &a.floors[active].features, &options.palette, true).unwrap().unwrap();
        let context = SceneAssets::decode_context_3d(&pkg, &a.floors, &options.palette).unwrap().unwrap();
        a.apply_floor_3d(floor, &pkg);
        a.apply_context_3d(context);
        drop(pkg);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(modes(a, true), [true, true, false, false, true]);
    }

    /// Scene-geometry regression checks for R1–R4 and R6: facilities with trailing qualifiers
    /// and alighting-only stops emit no post/paint, while combined boarding+alighting stops,
    /// destination names containing "Drop", and Japanese-only POIs with ASCII words keep theirs.
    #[test]
    fn bilingual_facilities_alighting_and_authored_language_match_scene_geometry() {
        let mut f = street();
        bay(&mut f);
        let marks = |f: &Fixture| [drawn(f), staged(f)];
        let none = marks(&f);
        stop(&mut f, "bus", "バス停", "Bus stop");
        let blank = marks(&f);
        stop(&mut f, "bus", "バス4番のりば", "Bus stop 4");
        let four = marks(&f);
        assert!(none != blank && blank != four);

        for (ja, en, want) in [
            // R1 & R2: nearby facilities (including with trailing qualifiers) must emit nothing.
            ("", "Bus stop ticket booth", none),
            ("", "Bus stop information center", none),
            ("", "Bus stop waiting room north", none),
            ("", "Bus stop 4: Waiting room (North)", none),
            ("バス4番のりば：待合室（北）", "", none),
            // R3: combined boarding+alighting and "for Lemon Drop Mall" must emit bay 4.
            ("バス4番乗車・降車場", "Bus stop 4 (Boarding & Alighting)", four),
            ("バス4番のりば(乗降可)", "Bus stop 4 (Pick-up & Drop-off)", four),
            ("バス4番のりば", "Bus stop 4 for Lemon Drop Mall", four),
            // R4: alighting-only stops must emit nothing.
            ("バス4番のりば(下車専用)", "Bus stop 4 (Disembark only)", none),
            ("バス4番のりば", "Bus stop 4 (Dropoff only)", none),
            ("バス4番のりば", "Bus stop 4 (Alight only)", none),
            // Neutral English qualifier stays a valid stop.
            ("バス4番のりば", "Bus Stop North", four),
            ("丸の内バスのりば", "Bus Stop Marunouchi", blank),
        ] {
            stop(&mut f, "bus", ja, en);
            assert_eq!(marks(&f), want, "{ja} / {en}");
        }

        // R6: JA-only POI (no `en` key authored in package JSON) must not be vetoed by English rules.
        let p = &mut f.pois["pois"][0];
        p["category"] = json!("bus_stop");
        p["name"] = json!({ "ja": "東口 Area" });
        assert_eq!(marks(&f), blank, "JA-only bus_stop with trailing ASCII 'Area' must not be vetoed by English rules");

        let p = &mut f.pois["pois"][0];
        p["category"] = json!("bus");
        p["name"] = json!({ "ja": "Drop商店街 バス4番のりば" });
        assert_eq!(marks(&f), four, "JA-only stop with ASCII 'Drop' must not be vetoed by English rules");

        // EN-only POI (no `ja` key authored) must still be recognised as English.
        let p = &mut f.pois["pois"][0];
        p["category"] = json!("bus");
        p["name"] = json!({ "en": "Bus stop 4" });
        assert_eq!(marks(&f), four, "EN-only stop must still work");
    }

    #[test]
    fn explicit_alighting_only_stops_emit_no_floor_sign_or_terrain_paint() {
        for ground in [true, false] {
            let mut f = synthetic_station(&StationOptions { ground, ..StationOptions::v1_2() });
            bay(&mut f);
            let marks = |f: &Fixture| [drawn(f), staged(f)];
            let neutral_chunks = ground.then(|| post_and_paint(&f));
            let none = marks(&f);
            stop(&mut f, "bus", "バス停", "Bus stop");
            let blank = marks(&f);
            stop(&mut f, "bus", "バス4番のりば", "Bus stop 4");
            let four = marks(&f);
            assert!(none != blank && blank != four);

            for (cat, name, want) in [
                ("bus", json!({ "en": "Bus stop 4 for alighting only" }), none),
                ("bus", json!({ "en": "Bus stop 4 for drop-off only" }), none),
                ("bus_stop", json!({ "ja": "バス4番のりば", "en": "Bus stop 4 (For drop-off only)" }), none),
                ("bus", json!({ "en": "Bus stop 4 (Drop-off only, no pick-up)" }), none),
                ("bus", json!({ "en": "Bus stop 4 (Drop-off only / No boarding)" }), none),
                ("bus", json!({ "en": "Bus stop 4 (No pickup, drop-off only)" }), none),
                ("bus", json!({ "en": "Bus stop 4 (No boarding, alighting only)" }), none),
                ("bus", json!({ "ja": "バス4番のりば（降車のみ・乗車不可）" }), none),
                ("bus", json!({ "ja": "バス4番のりば(乗車不可・降車のみ)" }), none),
                // Facility-as-stop errors remain suppressed.
                ("bus", json!({ "en": "Bus stop entrance" }), none),
                ("bus", json!({ "en": "Bus stop exit" }), none),
                // Controls: destinations, genuine combined service (including Embark & Disembark),
                // parenthesized exit/entrance location qualifiers, and colon/parenthesis conflict withholding.
                ("bus", json!({ "en": "Bus stop 4 for Lemon Drop Mall" }), four),
                ("bus", json!({ "en": "Bus stop 4 for Airport Lounge" }), four),
                ("bus", json!({ "en": "Bus stop 4 (Pick-up and drop-off only)" }), four),
                ("bus", json!({ "en": "Bus stop 4 (Embark & Disembark)" }), four),
                ("bus", json!({ "ja": "バス4番乗車・降車場", "en": "Bus stop 4 (Boarding & Alighting)" }), four),
                ("bus", json!({ "ja": "バス4番のりば(乗降可)", "en": "Bus stop 4 (Pick-up & Drop-off)" }), four),
                ("bus", json!({ "ja": "バス4番のりば（北口）", "en": "Bus stop 4 (North Exit)" }), four),
                ("bus", json!({ "ja": "バス4番のりば（東口）", "en": "Bus stop 4 (East Entrance)" }), four),
                ("bus", json!({ "ja": "バス4番のりば（丸の内北口）", "en": "Bus stop 4 (Marunouchi North Exit)" }), four),
                ("bus", json!({ "ja": "バス4番のりば(5番のりば)", "en": "Bus stop 4 (Bus stop 5)" }), blank),
                ("bus", json!({ "ja": "バス4番のりば：5番のりば", "en": "Bus stop 4: Bus stop 5" }), blank),
                ("bus", json!({ "ja": "バス4番のりば：5番のりば" }), blank),
                ("bus", json!({ "en": "Bus stop 4: Bus stop 5" }), blank),
            ] {
                let p = &mut f.pois["pois"][0];
                p["category"] = json!(cat);
                p["name"] = name.clone();
                assert_eq!(marks(&f), want, "ground={ground} {cat} {name}");
                if want == none {
                    if let Some(neutral) = &neutral_chunks {
                        assert!(same(neutral, &post_and_paint(&f)), "ground={ground} {cat} {name} must not emit sign or paint");
                    }
                }
            }
        }
    }

    #[test]
    fn context_decode_skips_street_glb_read_when_no_paintable_bus_stops() {
        use knz_core::package::ArchiveSource;
        use std::sync::{Arc, Mutex};

        type Reads = Arc<Mutex<Vec<(u64, usize)>>>;
        struct CountingSource(Vec<u8>, Reads);
        impl ArchiveSource for CountingSource {
            fn size(&self) -> u64 {
                self.0.len() as u64
            }
            fn read(&self, off: u64, len: usize) -> std::io::Result<Vec<u8>> {
                self.1.lock().unwrap().push((off, len));
                Ok(self.0[off as usize..off as usize + len].to_vec())
            }
        }

        let measure_street_reads = |f: &Fixture| {
            let reads: Reads = Arc::new(Mutex::new(Vec::new()));
            let pkg = LoadedPackage::from_source(CountingSource(f.build(), reads.clone()), &OpenOptions::default()).unwrap();
            let entry = pkg.archive().get("3d/floors/1f.glb").unwrap();
            let street = (entry.data_offset, entry.compressed_size as usize);
            let opts = SceneOptions { parallel: false, ..Default::default() };
            let (shell, _, _) = SceneAssets::stage0_from_package(&pkg, Some(STREET), &opts).unwrap();
            reads.lock().unwrap().clear();
            let _ctx = SceneAssets::decode_context_3d(&pkg, &shell.floors, &opts.palette).unwrap().unwrap();
            let ctx_reads = reads.lock().unwrap().iter().filter(|r| **r == street).count();
            reads.lock().unwrap().clear();
            let _all = SceneAssets::from_package(&pkg, &opts).unwrap();
            let eager_reads = reads.lock().unwrap().iter().filter(|r| **r == street).count();
            (ctx_reads, eager_reads)
        };

        // Station with zero bus POIs: context decode must not read the street GLB; eager reads it only once.
        let mut f = street();
        bay(&mut f);
        assert_eq!(measure_street_reads(&f), (0, 1), "zero bus POIs must skip context street GLB read");

        // Station with only an unnumbered bus stop: still cannot receive bay paint, so context decode skips street GLB.
        stop(&mut f, "bus", "バス停", "Bus stop");
        assert_eq!(measure_street_reads(&f), (0, 1), "unnumbered bus stop only must skip context street GLB read");

        // Station with a numbered bus stop: context decode reads the street GLB to honor authored bay suppression.
        stop(&mut f, "bus", "バス4番のりば", "Bus stop 4");
        assert_eq!(measure_street_reads(&f), (1, 2), "numbered bus stop must check authored street GLB");
    }

    #[test]
    fn boarding_prohibitions_and_named_exit_locations_match_eager_and_staged_geometry() {
        let check_all_orders = |f: &Fixture| -> (usize, usize) {
            let eager = assets(f);
            let count = |r: std::ops::Range<u32>, meshes: &[MeshChunk]| r.map(|id| meshes[id as usize].triangle_count()).sum::<usize>();
            let want = (count(eager.floors[STREET].meshes.clone(), &eager.meshes), count(eager.ground_meshes.clone(), &eager.meshes));
            let path = std::env::temp_dir().join(format!("knz-scene-bus-orders-{}.knznav", std::process::id()));
            std::fs::write(&path, f.build()).unwrap();
            let pkg = LoadedPackage::open_mmap(&path, &OpenOptions::default()).unwrap();
            let opts = SceneOptions { parallel: false, ..Default::default() };
            for floor_first in [true, false] {
                let (mut a, _, active) = SceneAssets::stage0_from_package(&pkg, Some(STREET), &opts).unwrap();
                assert_eq!(active, STREET);
                let mut floor_tris = 0;
                let mut ground_tris = 0;
                for is_floor in [floor_first, !floor_first] {
                    if is_floor {
                        let d = SceneAssets::decode_floor_3d(&pkg, active, a.floors[active].group, &a.floors[active].features, &opts.palette, true)
                            .unwrap()
                            .unwrap();
                        floor_tris = d.chunks.iter().map(MeshChunk::triangle_count).sum();
                        a.apply_floor_3d(d, &pkg);
                    } else if let Some(d) = SceneAssets::decode_context_3d(&pkg, &a.floors, &opts.palette).unwrap() {
                        ground_tris = d.ground.iter().map(MeshChunk::triangle_count).sum();
                        a.apply_context_3d(d);
                    }
                }
                assert_eq!((floor_tris, ground_tris), want, "floor_first={floor_first}");
            }
            drop(pkg);
            std::fs::remove_file(&path).unwrap();
            want
        };

        for ground in [true, false] {
            let mut f = synthetic_station(&StationOptions { ground, ..StationOptions::v1_2() });
            bay(&mut f);
            let neutral_chunks = ground.then(|| post_and_paint(&f));
            let none = check_all_orders(&f);
            stop(&mut f, "bus", "バス停", "Bus stop");
            let blank = check_all_orders(&f);
            stop(&mut f, "bus", "バス4番のりば", "Bus stop 4");
            let four = check_all_orders(&f);
            assert!(none != blank && blank != four);

            for (cat, name, want) in [
                // Post-subject boarding prohibitions with linking verbs/adverbs/coordination must emit neither sign nor paint.
                ("bus", json!({ "en": "Bus stop 4 (Drop-off only, boarding is prohibited)" }), none),
                ("bus", json!({ "en": "Bus stop 4 (Alighting only, boarding is not allowed)" }), none),
                ("bus_stop", json!({ "ja": "バス4番のりば", "en": "Bus stop 4 (Alighting only, boarding is prohibited)" }), none),
                ("bus", json!({ "en": "Bus stop 4 (Drop-off only, boarding and pick-up are not allowed)" }), none),
                ("bus", json!({ "ja": "バス4番のりば（降車のみ・乗車は不可）" }), none),
                // Standalone boarding prohibitions with no companion alighting phrase must emit neither sign nor paint.
                ("bus", json!({ "en": "Bus stop 4 (No boarding)" }), none),
                ("bus_stop", json!({ "ja": "バス4番のりば", "en": "Bus stop 4 (No boarding)" }), none),
                ("bus", json!({ "en": "Bus stop 4 (Boarding is prohibited)" }), none),
                ("bus", json!({ "en": "Bus stop 4 (Not for boarding)" }), none),
                ("bus", json!({ "ja": "バス4番のりば（乗車不可）" }), none),
                ("bus_stop", json!({ "ja": "バス4番のりば（乗車禁止）", "en": "Bus stop 4" }), none),
                // Numbered stops located at named exits/entrances must keep sign 4 and bay paint.
                ("bus_stop", json!({ "ja": "バス4番のりば（北口）", "en": "Bus stop 4 at North Exit" }), four),
                ("bus_stop", json!({ "ja": "バス4番のりば（東口）", "en": "Bus stop 4 at East Entrance" }), four),
                ("bus_stop", json!({ "ja": "バス4番のりば（北口）", "en": "Bus stop 4 (at North Exit)" }), four),
                ("bus_stop", json!({ "ja": "バス4番のりば（東口）", "en": "Bus stop 4 (at East Entrance)" }), four),
                ("bus_stop", json!({ "ja": "バス4番のりば", "en": "Bus stop 4 at City Center" }), four),
                // Controls: unnumbered stop at named exit, exit code withholding, facilities, and combined service.
                ("bus", json!({ "en": "Bus stop at North Exit" }), blank),
                ("bus", json!({ "en": "Bus stop 4 at Exit A3" }), blank),
                ("bus", json!({ "en": "Bus stop entrance" }), none),
                ("bus", json!({ "en": "Bus stop 4 at Entrance" }), none),
                ("bus", json!({ "en": "Bus stop 4 at Waiting Room" }), none),
                ("bus", json!({ "en": "Bus stop 4 (Pick-up and drop-off only)" }), four),
                ("bus", json!({ "ja": "バス4番のりば(乗降可)", "en": "Bus stop 4 (Embark & Disembark)" }), four),
            ] {
                let p = &mut f.pois["pois"][0];
                p["category"] = json!(cat);
                p["name"] = name.clone();
                assert_eq!(check_all_orders(&f), want, "ground={ground} {cat} {name}");
                if want == none {
                    if let Some(neutral) = &neutral_chunks {
                        assert!(same(neutral, &post_and_paint(&f)), "ground={ground} {cat} {name} must not emit sign or paint");
                    }
                }
            }
        }
    }

    #[test]
    fn pickup_only_and_complementary_action_negations_match_eager_and_staged_geometry() {
        let check_all_orders = |f: &Fixture| -> (usize, usize) {
            let eager = assets(f);
            let count = |r: std::ops::Range<u32>, meshes: &[MeshChunk]| r.map(|id| meshes[id as usize].triangle_count()).sum::<usize>();
            let want = (count(eager.floors[STREET].meshes.clone(), &eager.meshes), count(eager.ground_meshes.clone(), &eager.meshes));
            let path = std::env::temp_dir().join(format!("knz-scene-bus-pickup-{}.knznav", std::process::id()));
            std::fs::write(&path, f.build()).unwrap();
            let pkg = LoadedPackage::open_mmap(&path, &OpenOptions::default()).unwrap();
            let opts = SceneOptions { parallel: false, ..Default::default() };
            for floor_first in [true, false] {
                let (mut a, _, active) = SceneAssets::stage0_from_package(&pkg, Some(STREET), &opts).unwrap();
                assert_eq!(active, STREET);
                let mut floor_tris = 0;
                let mut ground_tris = 0;
                for is_floor in [floor_first, !floor_first] {
                    if is_floor {
                        let d = SceneAssets::decode_floor_3d(&pkg, active, a.floors[active].group, &a.floors[active].features, &opts.palette, true)
                            .unwrap()
                            .unwrap();
                        floor_tris = d.chunks.iter().map(MeshChunk::triangle_count).sum();
                        a.apply_floor_3d(d, &pkg);
                    } else if let Some(d) = SceneAssets::decode_context_3d(&pkg, &a.floors, &opts.palette).unwrap() {
                        ground_tris = d.ground.iter().map(MeshChunk::triangle_count).sum();
                        a.apply_context_3d(d);
                    }
                }
                assert_eq!((floor_tris, ground_tris), want, "floor_first={floor_first}");
            }
            drop(pkg);
            std::fs::remove_file(&path).unwrap();
            want
        };

        for ground in [true, false] {
            let mut f = synthetic_station(&StationOptions { ground, ..StationOptions::v1_2() });
            bay(&mut f);
            let neutral_chunks = ground.then(|| post_and_paint(&f));
            let none = check_all_orders(&f);
            stop(&mut f, "bus", "バス4番のりば", "Bus stop 4");
            let four_chunks = ground.then(|| post_and_paint(&f));
            let four = check_all_orders(&f);
            assert_ne!(none, four);

            for (cat, signage, name, want) in [
                // Five regressions: valid pick-up / boarding stops with trailing "no ..." drop-off/reservation clauses.
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Pick-up, no drop-off)" }), four),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Boarding / No alighting)" }), four),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Boarding, no reservation required)" }), four),
                ("bus_stop", json!("4"), json!({ "ja": "バス4番のりば（乗車専用）", "en": "Bus stop 4 (Boarding, no alighting)" }), four),
                ("bus_stop", json!("4"), json!({ "ja": "バス4番のりば（乗車専用）", "en": "Bus stop 4 (Pick-up, no drop-off)" }), four),
                // Complementary word orders, suffix drop-off bans, and standalone drop-off bans keep number 4.
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (No drop-off, pick-up)" }), four),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Pick-up, drop-off is not allowed)" }), four),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (No drop-off)" }), four),
                ("bus", Value::Null, json!({ "ja": "バス4番のりば（降車不可）" }), four),
                // Reversed boarding prohibitions and standalone no-boarding controls stay suppressed.
                ("bus_stop", Value::Null, json!({ "ja": "バス4番のりば（降車専用）", "en": "Bus stop 4 (Drop-off, no pick-up)" }), none),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Alighting / No boarding)" }), none),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (No boarding)" }), none),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (No pick-up)" }), none),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Passengers may not board)" }), none),
                ("bus", Value::Null, json!({ "ja": "バス4番のりば（ご乗車いただけません）" }), none),
            ] {
                let p = &mut f.pois["pois"][0];
                p["category"] = json!(cat);
                p["signage_code"] = signage.clone();
                p["name"] = name.clone();
                assert_eq!(check_all_orders(&f), want, "ground={ground} {cat} {signage} {name}");
                if want == none {
                    if let Some(neutral) = &neutral_chunks {
                        assert!(same(neutral, &post_and_paint(&f)), "ground={ground} {cat} {name} must not emit sign or paint");
                    }
                } else if want == four {
                    if let Some(expected) = &four_chunks {
                        assert!(same(expected, &post_and_paint(&f)), "ground={ground} {cat} {name} must emit number 4 sign and paint");
                    }
                }
            }
        }
    }

    #[test]
    fn explicit_restrictions_and_destinations_match_eager_and_staged_geometry() {
        let check_all_orders = |f: &Fixture| -> (usize, usize) {
            let eager = assets(f);
            let count = |r: std::ops::Range<u32>, meshes: &[MeshChunk]| r.map(|id| meshes[id as usize].triangle_count()).sum::<usize>();
            let want = (count(eager.floors[STREET].meshes.clone(), &eager.meshes), count(eager.ground_meshes.clone(), &eager.meshes));
            let path = std::env::temp_dir().join(format!("knz-scene-bus-scope-{}.knznav", std::process::id()));
            std::fs::write(&path, f.build()).unwrap();
            let pkg = LoadedPackage::open_mmap(&path, &OpenOptions::default()).unwrap();
            let opts = SceneOptions { parallel: false, ..Default::default() };
            for floor_first in [true, false] {
                let (mut a, _, active) = SceneAssets::stage0_from_package(&pkg, Some(STREET), &opts).unwrap();
                assert_eq!(active, STREET);
                let mut floor_tris = 0;
                let mut ground_tris = 0;
                for is_floor in [floor_first, !floor_first] {
                    if is_floor {
                        let d = SceneAssets::decode_floor_3d(&pkg, active, a.floors[active].group, &a.floors[active].features, &opts.palette, true)
                            .unwrap()
                            .unwrap();
                        floor_tris = d.chunks.iter().map(MeshChunk::triangle_count).sum();
                        a.apply_floor_3d(d, &pkg);
                    } else if let Some(d) = SceneAssets::decode_context_3d(&pkg, &a.floors, &opts.palette).unwrap() {
                        ground_tris = d.ground.iter().map(MeshChunk::triangle_count).sum();
                        a.apply_context_3d(d);
                    }
                }
                assert_eq!((floor_tris, ground_tris), want, "floor_first={floor_first}");
            }
            drop(pkg);
            std::fs::remove_file(&path).unwrap();
            want
        };

        for ground in [true, false] {
            let mut f = synthetic_station(&StationOptions { ground, ..StationOptions::v1_2() });
            bay(&mut f);
            let neutral_chunks = ground.then(|| post_and_paint(&f));
            let none = check_all_orders(&f);
            stop(&mut f, "bus", "バス4番のりば", "Bus stop 4");
            let four_chunks = ground.then(|| post_and_paint(&f));
            let four = check_all_orders(&f);
            assert_ne!(none, four);

            for (cat, signage, name, want) in [
                // All eight review regressions must suppress sign and bay paint.
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Boarding is no longer allowed)" }), none),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Drop-off only, pick-up is no longer permitted)" }), none),
                ("bus_stop", json!("4"), json!({ "ja": "バス4番のりば", "en": "Bus stop 4 (Alighting only, boarding is no longer allowed)" }), none),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Drop-off only for Airport Departures)" }), none),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Drop-off only for the Departures level)" }), none),
                ("bus_stop", json!("4"), json!({ "ja": "バス4番のりば", "en": "Bus stop 4 (No boarding for Airport Departures)" }), none),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (No boarding, use the next stop for pick-up)" }), none),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Drop-off only, use the next stop for pick-up)" }), none),
                // Shared coordination and reversed restrictions stay suppressed.
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (No drop-off or pick-up)" }), none),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Boarding and alighting are prohibited)" }), none),
                // Matched positive controls keep number 4 sign and bay paint.
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Boarding, no longer any need to reserve)" }), four),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Boarding pass no longer required)" }), four),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Pick-up only, drop-off is no longer permitted)" }), four),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Pick-up and drop-off for Airport Departures)" }), four),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Pick-up for Airport, drop-off for Central Station)" }), four),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Pick-up no drop-off)" }), four),
            ] {
                let p = &mut f.pois["pois"][0];
                p["category"] = json!(cat);
                p["signage_code"] = signage.clone();
                p["name"] = name.clone();
                assert_eq!(check_all_orders(&f), want, "ground={ground} {cat} {signage} {name}");
                if want == none {
                    if let Some(neutral) = &neutral_chunks {
                        assert!(same(neutral, &post_and_paint(&f)), "ground={ground} {cat} {name} must not emit sign or paint");
                    }
                } else if want == four {
                    if let Some(expected) = &four_chunks {
                        assert!(same(expected, &post_and_paint(&f)), "ground={ground} {cat} {name} must emit number 4 sign and paint");
                    }
                }
            }
        }
    }

    #[test]
    fn qualifier_permutations_and_slash_combined_services_match_eager_and_staged_geometry() {
        let check_all_orders = |f: &Fixture| -> (usize, usize) {
            let eager = assets(f);
            let count = |r: std::ops::Range<u32>, meshes: &[MeshChunk]| r.map(|id| meshes[id as usize].triangle_count()).sum::<usize>();
            let want = (count(eager.floors[STREET].meshes.clone(), &eager.meshes), count(eager.ground_meshes.clone(), &eager.meshes));
            let path = std::env::temp_dir().join(format!("knz-scene-bus-qualifiers-{}.knznav", std::process::id()));
            std::fs::write(&path, f.build()).unwrap();
            let pkg = LoadedPackage::open_mmap(&path, &OpenOptions::default()).unwrap();
            let opts = SceneOptions { parallel: false, ..Default::default() };
            for floor_first in [true, false] {
                let (mut a, _, active) = SceneAssets::stage0_from_package(&pkg, Some(STREET), &opts).unwrap();
                assert_eq!(active, STREET);
                let mut floor_tris = 0;
                let mut ground_tris = 0;
                for is_floor in [floor_first, !floor_first] {
                    if is_floor {
                        let d = SceneAssets::decode_floor_3d(&pkg, active, a.floors[active].group, &a.floors[active].features, &opts.palette, true)
                            .unwrap()
                            .unwrap();
                        floor_tris = d.chunks.iter().map(MeshChunk::triangle_count).sum();
                        a.apply_floor_3d(d, &pkg);
                    } else if let Some(d) = SceneAssets::decode_context_3d(&pkg, &a.floors, &opts.palette).unwrap() {
                        ground_tris = d.ground.iter().map(MeshChunk::triangle_count).sum();
                        a.apply_context_3d(d);
                    }
                }
                assert_eq!((floor_tris, ground_tris), want, "floor_first={floor_first}");
            }
            drop(pkg);
            std::fs::remove_file(&path).unwrap();
            want
        };

        for ground in [true, false] {
            let mut f = synthetic_station(&StationOptions { ground, ..StationOptions::v1_2() });
            bay(&mut f);
            let neutral_chunks = ground.then(|| post_and_paint(&f));
            let none = check_all_orders(&f);
            stop(&mut f, "bus", "バス停", "Bus stop");
            let blank = check_all_orders(&f);
            stop(&mut f, "bus", "バス4番のりば", "Bus stop 4");
            let four_chunks = ground.then(|| post_and_paint(&f));
            let four = check_all_orders(&f);
            assert_ne!(none, blank);
            assert_ne!(blank, four);

            for (cat, signage, name, want) in [
                // All four destination/location permutations must yield none.
                ("bus_stop", json!("4"), json!({ "ja": "バス4番のりば", "en": "Bus stop 4 at North Exit for Airport (No boarding)" }), none),
                ("bus_stop", json!("4"), json!({ "ja": "バス4番のりば", "en": "Bus stop 4 for Airport (No boarding) at North Exit" }), none),
                ("bus_stop", json!("4"), json!({ "ja": "バス4番のりば", "en": "Bus stop 4 for Airport (North Exit) (Drop-off only)" }), none),
                ("bus_stop", json!("4"), json!({ "ja": "バス4番のりば", "en": "Bus stop 4 for Airport (Drop-off only) (North Exit)" }), none),
                ("bus_stop", json!("4"), json!({ "ja": "バス4番のりば", "en": "Bus stop 4 for Airport (No boarding) (North Exit)" }), none),
                // All three bilingual combined-service variants plus slash variants must yield 4.
                ("bus_stop", json!("4"), json!({ "ja": "バス4番のりば（乗降可）", "en": "Bus stop 4 (Pick-up and drop-off only)" }), four),
                ("bus_stop", json!("4"), json!({ "ja": "バス4番のりば（乗降可）", "en": "Bus stop 4 (Pick-up/drop-off only)" }), four),
                ("bus_stop", json!("4"), json!({ "ja": "バス4番のりば（乗降可）", "en": "Bus stop 4 (Drop-off/pick-up only)" }), four),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Boarding/alighting only)" }), four),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Pick-up/drop-off only for Airport Departures)" }), four),
                ("bus_stop", json!("4"), json!({ "ja": "バス4番のりば", "en": "Bus stop 4 for Airport (Pick-up/drop-off only) (North Exit)" }), four),
                // Redirects, denials, and destination-slash controls stay suppressed; number conflicts stay blank.
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Drop-off only / pick-up at stop 5)" }), none),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (No boarding / drop-off only)" }), none),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Use next stop for pick-up / drop-off only)" }), none),
                ("bus_stop", json!("5"), json!({ "ja": "バス4番のりば", "en": "Bus stop 4 at East Entrance (Pick-up, no drop-off)" }), blank),
            ] {
                let p = &mut f.pois["pois"][0];
                p["category"] = json!(cat);
                p["signage_code"] = signage.clone();
                p["name"] = name.clone();
                assert_eq!(check_all_orders(&f), want, "ground={ground} {cat} {signage} {name}");
                if want == none {
                    if let Some(neutral) = &neutral_chunks {
                        assert!(same(neutral, &post_and_paint(&f)), "ground={ground} {cat} {name} must not emit sign or paint");
                    }
                } else if want == four {
                    if let Some(expected) = &four_chunks {
                        assert!(same(expected, &post_and_paint(&f)), "ground={ground} {cat} {name} must emit number 4 sign and paint");
                    }
                }
            }
        }
    }

    #[test]
    fn restriction_boundaries_match_eager_and_staged_meshes() {
        let match_chunks = |left: &[MeshChunk], right: &[MeshChunk]| -> bool {
            left.len() == right.len()
                && left.iter().zip(right).all(|(x, y)| x.vertices == y.vertices && x.indices == y.indices && x.model == y.model && x.groups == y.groups)
        };
        let geometry = |f: &Fixture| -> [Vec<MeshChunk>; 2] {
            let eager = assets(f);
            let chunks = |range: std::ops::Range<u32>| range.map(|n| eager.meshes[n as usize].clone()).collect::<Vec<_>>();
            let floor = chunks(eager.floors[STREET].meshes.clone());
            let terrain = chunks(eager.ground_meshes.clone());
            let path = std::env::temp_dir().join(format!("knz-scene-bus-restrictions-{}.knznav", std::process::id()));
            std::fs::write(&path, f.build()).unwrap();
            let pkg = LoadedPackage::open_mmap(&path, &OpenOptions::default()).unwrap();
            let opt = SceneOptions { parallel: false, ..Default::default() };
            let normalize_features = |src: &[MeshChunk], ft: &knz_scene::glb::FeatureTable| {
                let mut copies = src.to_vec();
                for v in copies.iter_mut().flat_map(|m| &mut m.vertices) {
                    if v.feature[0] != u16::MAX {
                        let id = ft.id(v.feature[0] as u32).unwrap();
                        v.feature[0] = eager.floors[STREET].features.find(id).unwrap() as u16;
                    }
                }
                copies
            };
            for floor_first in [true, false] {
                let (mut scene, _, active) = SceneAssets::stage0_from_package(&pkg, Some(STREET), &opt).unwrap();
                assert_eq!(active, STREET);
                for is_floor in [floor_first, !floor_first] {
                    if is_floor {
                        let d = SceneAssets::decode_floor_3d(&pkg, active, scene.floors[active].group, &scene.floors[active].features, &opt.palette, true)
                            .unwrap()
                            .unwrap();
                        let normalized = normalize_features(&d.chunks, &d.features);
                        assert!(match_chunks(&floor, &normalized), "floor_first={floor_first} floor mesh mismatch");
                        scene.apply_floor_3d(d, &pkg);
                    } else {
                        match SceneAssets::decode_context_3d(&pkg, &scene.floors, &opt.palette).unwrap() {
                            Some(d) => {
                                assert!(match_chunks(&terrain, &d.ground), "floor_first={floor_first} ground mesh mismatch");
                                scene.apply_context_3d(d);
                            }
                            None => {
                                let entries = &pkg.manifest().entries;
                                assert!(
                                    entries.context_glb.is_none() && entries.context_ground_glb.is_none() && terrain.is_empty(),
                                    "floor_first={floor_first} unexpectedly skipped ground comparison with missing decoded context"
                                );
                            }
                        }
                    }
                }
            }
            drop(pkg);
            std::fs::remove_file(&path).unwrap();
            [floor, terrain]
        };

        for ground in [true, false] {
            let mut f = synthetic_station(&StationOptions { ground, ..StationOptions::v1_2() });
            bay(&mut f);
            let none = geometry(&f);
            stop(&mut f, "bus", "バス停", "Bus stop");
            let blank = geometry(&f);
            stop(&mut f, "bus", "バス4番のりば", "Bus stop 4");
            let four = geometry(&f);
            let same_pair = |a: &[Vec<MeshChunk>; 2], b: &[Vec<MeshChunk>; 2]| match_chunks(&a[0], &b[0]) && match_chunks(&a[1], &b[1]);
            assert!(!same_pair(&none, &blank) && !same_pair(&blank, &four) && !same_pair(&none, &four));

            for (cat, signage, name, want) in [
                // Seven remaining frozen passenger-facing false stop signs must suppress sign and bay paint.
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (For bus passenger drop-off only)" }), &none),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (For passengers to alight only)" }), &none),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (To alight only)" }), &none),
                ("bus_stop", json!("4"), json!({ "ja": "バス4番のりば", "en": "Bus stop 4 for passengers to alight only" }), &none),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 for Airport - No boarding" }), &none),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 for Airport - Drop-off only" }), &none),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Drop-off only at Airport Departures)" }), &none),
                // Positive controls and intra-word hyphen / bare identifier / facility protections.
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (For passengers to board only)" }), &four),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 at Airport Departures" }), &four),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 for Lemon Drop Mall" }), &four),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 for Airport - Pick-up/drop-off only" }), &four),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Pick-up/drop-off only at Airport Departures)" }), &four),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (No-drop-off)" }), &four),
                ("bus", Value::Null, json!("Bus stop 4"), &four),
                ("bus", Value::Null, json!({ "en": "Bus stop 4-5" }), &blank),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 (Drop-off only / pick-up at stop 5)" }), &none),
                ("bus", Value::Null, json!({ "en": "Bus stop 4 near Ticket Booth (Pick-up, no drop-off)" }), &none),
            ] {
                let p = &mut f.pois["pois"][0];
                p["category"] = json!(cat);
                p["signage_code"] = signage.clone();
                p["name"] = name.clone();
                let got = geometry(&f);
                assert!(same_pair(&got, want), "ground={ground} {cat} {signage} {name}");
            }
        }
    }
}
