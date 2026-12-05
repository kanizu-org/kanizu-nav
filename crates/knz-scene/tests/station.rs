//! Package → assets → scene, against the synthetic four-storey station.

use std::sync::Arc;
use std::time::Instant;

use knz_scene::assets::CirculationSource;
use knz_scene::labels::{LabelKind, LabelOptions};
use knz_scene::math::Vec3;
use knz_scene::mesh::snorm_position;
use knz_scene::props::CatalogId;
use knz_scene::route::PinKind;
use knz_scene::scene::{FloorState, NO_HIGHLIGHT};
use knz_scene::testkit::{nodes, open_station, plan_route, synthetic_station, GlbAuthor, GlbEncoding, StationOptions, UNIT_TICKET_OFFICE};
use knz_scene::{CutawayMode, DrawItem, FrameSnapshot, Scene, SceneAssets, SceneOptions, ViewMode};

const B1: usize = 0;
const F1: usize = 1;
const F2: usize = 2;
const F3: usize = 3;

fn assets(options: &StationOptions) -> Arc<SceneAssets> {
    Arc::new(SceneAssets::from_package(&open_station(options), &SceneOptions::default()).expect("scene assets"))
}

fn scene_3d(options: &StationOptions, active: usize) -> Scene {
    let mut scene = Scene::new(assets(options), 1280, 800);
    scene.set_mode(ViewMode::Oblique3d);
    assert!(scene.set_active_floor(active));
    scene.frame_station();
    scene.settle();
    scene
}

/// World position (as drawn) and feature id of every vertex a draw item references.
fn drawn<'a>(assets: &'a SceneAssets, item: &'a DrawItem) -> impl Iterator<Item = (Vec3, u16)> + 'a {
    let chunk = &assets.meshes[item.mesh as usize];
    chunk.indices[item.first_index as usize..(item.first_index + item.index_count) as usize].iter().map(move |&i| {
        let v = &chunk.vertices[usize::from(i)];
        (item.model.transform_point(snorm_position(v.position)), v.feature[0])
    })
}

fn floor_of_mesh(assets: &SceneAssets, mesh: u32) -> Option<usize> {
    assets.floors.iter().position(|f| f.meshes.contains(&mesh) || f.context.contains(&mesh))
}

#[test]
fn v1_2_station_dedups_shared_meshes_and_attaches_context_per_floor() {
    let pkg = open_station(&StationOptions::v1_2());
    let assets = SceneAssets::from_package(&pkg, &SceneOptions::default()).unwrap();
    assert!(assets.warnings.is_empty(), "{:?}", assets.warnings);
    // Five manifest floors, four meshes: the annex level rides on the 1F mesh.
    assert_eq!(pkg.levels().len(), 5);
    assert_eq!(
        assets.floors.iter().map(|f| (f.short_name.as_str(), f.ordinal, f.y)).collect::<Vec<_>>(),
        [("B1F", -1, -6.0), ("1F", 0, 0.0), ("2F", 1, 6.0), ("3F", 2, 11.0)]
    );
    assert_eq!(assets.floors[F1].levels.len(), 2);
    let annex = pkg.levels().index_of("level-1f-annex").unwrap();
    assert_eq!(assets.floor_of_level(annex), Some(F1));

    // Tracks attach to the floor named by `extras.kanizu.floor`, not to a global layer.
    assert!(!assets.floors[B1].context.is_empty() && !assets.floors[F3].context.is_empty());
    assert!(assets.floors[F1].context.is_empty() && assets.floors[F2].context.is_empty());
    let track = &assets.meshes[assets.floors[F3].context[0] as usize];
    assert!(track.bounds.max.y < 11.0 && track.bounds.min.y > 8.5, "{:?}", track.bounds);

    assert_eq!(assets.circulation_source, CirculationSource::ParametricSpec);
    for id in ["stairs-a", "stairs-b", "stairs-c", "esc-a", "esc-b", "esc-c", "esc-d", "ramp-a", "ev-a", "ev-b"] {
        assert!(assets.circulation_features.find(id).is_some(), "{id} missing");
    }
    assert!(!assets.circulation.is_empty());

    // Instanced props: one batch per catalog id, whatever the instance count.
    let catalog = assets.prop_catalog.as_ref().expect("v1.2 packages get the bundled prop catalog");
    assert_eq!(catalog.meshes.len(), 15);
    assert_eq!(assets.props.asset_catalog_version, "stanavi-props-v1");
    let ids: Vec<CatalogId> = assets.props.batches.iter().map(|b| b.catalog).collect();
    let mut unique = ids.clone();
    unique.dedup();
    assert_eq!(ids, unique);
    assert!(ids.len() >= 12 && assets.props.instance_count() > 100, "{} batches, {} instances", ids.len(), assets.props.instance_count());

    assert!(assets.pick.triangle_count() > 100);
    assert_eq!(assets.find_unit(UNIT_TICKET_OFFICE).map(|(floor, _)| floor), Some(F1));
    let stats = assets.mesh_stats();
    assert!(stats.triangles > 5_000 && stats.vertex_bytes == stats.vertices * 20, "{stats:?}");
}

/// v1.2 Layer C: every GLB of the default station ships its vertex and index
/// views meshopt-compressed, and decodes to exactly the uncompressed meshes.
#[test]
fn meshopt_compressed_station_decodes_to_the_same_scene_as_the_plain_one() {
    let packed_options = StationOptions::v1_2();
    let plain_options = StationOptions { meshopt: false, ..packed_options };
    let (packed_pkg, plain_pkg) = (open_station(&packed_options), open_station(&plain_options));
    let mut glbs = 0;
    for group in packed_pkg.levels().groups().iter().filter(|g| !g.glb_path.is_empty()) {
        let (packed, plain) = (packed_pkg.glb(&group.glb_path).unwrap(), plain_pkg.glb(&group.glb_path).unwrap());
        let json_len = u32::from_le_bytes(packed.bytes[12..16].try_into().unwrap()) as usize;
        let gltf: serde_json::Value = serde_json::from_slice(&packed.bytes[20..20 + json_len]).unwrap();
        assert!(gltf["extensionsRequired"].as_array().unwrap().iter().any(|e| e == "EXT_meshopt_compression"), "{}", group.glb_path);
        assert!(packed.declared_len < plain.declared_len, "{}: {} vs {} bytes", group.glb_path, packed.declared_len, plain.declared_len);
        glbs += 1;
    }
    assert_eq!(glbs, 4, "one mesh per storey");

    let (packed, plain) = (assets(&packed_options), assets(&plain_options));
    assert!(packed.warnings.is_empty(), "{:?}", packed.warnings);
    assert_eq!(packed.meshes.len(), plain.meshes.len());
    for (a, b) in packed.meshes.iter().zip(&plain.meshes) {
        assert_eq!((&a.vertices, &a.indices, &a.groups, a.model, a.bounds), (&b.vertices, &b.indices, &b.groups, b.model, b.bounds));
    }
    assert_eq!(packed.mesh_stats().triangles, plain.mesh_stats().triangles);
    for (a, b) in packed.floors.iter().zip(&plain.floors) {
        assert_eq!((&a.meshes, &a.context, &a.slab), (&b.meshes, &b.context, &b.slab));
    }
}

#[test]
fn legacy_station_reads_the_baked_circulation() {
    let assets = assets(&StationOptions::legacy());
    assert!(assets.warnings.is_empty(), "{:?}", assets.warnings);
    assert_eq!(assets.circulation_source, CirculationSource::LegacyGlb);
    assert!(assets.prop_catalog.is_none() && assets.props.batches.is_empty());
    assert_eq!(assets.floors.len(), 4);
    let bands: Vec<(f32, f32)> = assets.meshes[assets.circulation.start as usize].groups.iter().filter_map(|g| g.band).map(|b| (b.lo_y, b.hi_y)).collect();
    assert!(bands.contains(&(-6.0, 0.0)) && bands.contains(&(6.0, 11.0)) && bands.contains(&(11.0, 11.0)), "{bands:?}");
}

/// The v1.2 station with its manifest and members edited before it is packed.
fn open_edited(edit: impl FnOnce(&mut knz_core::testkit::Fixture)) -> Result<knz_core::LoadedPackage, knz_core::PackageError> {
    let mut fixture = synthetic_station(&StationOptions::v1_2());
    edit(&mut fixture);
    knz_core::LoadedPackage::from_vec(fixture.build(), &knz_core::OpenOptions::default())
}

fn edited_station(edit: impl FnOnce(&mut knz_core::testkit::Fixture)) -> Result<SceneAssets, knz_scene::SceneError> {
    let pkg = open_edited(edit).expect("edited station opens");
    SceneAssets::from_package(&pkg, &SceneOptions::default())
}

#[test]
fn fallback_glb_features_survive_next_to_the_parametric_spec() {
    use knz_scene::glb::FeatureKind;
    use knz_scene::math::vec3;
    use knz_scene::mesh::{MaterialClass, TriSoup, NO_FEATURE};

    let spec_only = assets(&StationOptions::v1_2());
    let spec_features = spec_only.circulation_features.len();
    assert!(spec_features >= 9);

    // An irregular stair the spec cannot describe, baked far east of everything else.
    let mut author = GlbAuthor::new(GlbEncoding::Quantized);
    let mut soup = TriSoup::new();
    soup.feature = author.feature("stairs-odd", "flight");
    soup.aabb(vec3(300.0, 0.0, -4.0), vec3(306.0, 3.0, 0.0), [200, 40, 30, 255], [200, 40, 30, 255], MaterialClass::Matte);
    soup.feature = author.feature("ev-odd", "shaft");
    soup.aabb(vec3(320.0, 0.0, -4.0), vec3(324.0, 3.0, 0.0), [200, 40, 30, 255], [200, 40, 30, 255], MaterialClass::Matte);
    // A stray vertex colour-only piece with no feature keeps "no feature".
    soup.feature = NO_FEATURE;
    soup.aabb(vec3(340.0, 0.0, -4.0), vec3(344.0, 3.0, 0.0), [200, 40, 30, 255], [200, 40, 30, 255], MaterialClass::Matte);
    author.node(serde_json::Value::Null, soup);
    let fallback = author.build();

    let assets = edited_station(|fixture| {
        fixture.manifest["entries"]["circulation_fallback_glb"] = "3d/circulation_fallback.glb".into();
        fixture.blobs.push(("3d/circulation_fallback.glb".to_owned(), fallback));
    })
    .expect("scene assets");
    assert!(assets.warnings.is_empty(), "{:?}", assets.warnings);
    assert_eq!(assets.circulation_source, CirculationSource::ParametricSpec);

    // The spec's ids keep their slots; the fallback's follow them.
    let features = &assets.circulation_features;
    assert_eq!(features.len(), spec_features + 2);
    for f in 0..spec_features as u32 {
        assert_eq!((features.id(f), features.kind(f)), (spec_only.circulation_features.id(f), spec_only.circulation_features.kind(f)));
    }
    let (odd, shaft) = (features.find("stairs-odd").unwrap(), features.find("ev-odd").unwrap());
    assert_eq!((odd as usize, shaft as usize), (spec_features, spec_features + 1));
    assert_eq!((features.kind(odd), features.kind(shaft)), (FeatureKind::Flight, FeatureKind::Shaft));

    // Every circulation vertex still names its own asset.
    let mut seen = [0usize; 3];
    for chunk in &assets.meshes[assets.circulation.start as usize..assets.circulation.end as usize] {
        for (i, v) in chunk.vertices.iter().enumerate() {
            let x = chunk.world_position(i).x;
            let expected = [(299.0..307.0, odd as u16), (319.0..325.0, shaft as u16), (339.0..345.0, NO_FEATURE)]
                .into_iter()
                .enumerate()
                .find(|(_, (span, _))| span.contains(&x));
            match expected {
                Some((k, (_, feature))) => {
                    assert_eq!(v.feature[0], feature, "fallback vertex at x = {x}");
                    seen[k] += 1;
                }
                None => assert!(usize::from(v.feature[0]) < spec_features, "spec vertex at x = {x} has feature {}", v.feature[0]),
            }
        }
    }
    assert!(seen.iter().all(|&n| n >= 8), "{seen:?}");
}

#[test]
fn prop_instances_need_the_supported_catalog_named_by_the_manifest() {
    use knz_scene::SceneError;
    let instances = |fixture: &mut knz_core::testkit::Fixture, version: &str| {
        let (_, bytes) = fixture.texts.iter_mut().find(|(path, _)| path == "3d/instances.json").expect("instances member");
        let mut json: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        json["asset_catalog_version"] = version.into();
        *bytes = serde_json::to_vec(&json).unwrap();
    };
    assert!(edited_station(|_| {}).is_ok());

    // `entries.prop_instances` without the top-level catalog version: the
    // package itself is refused, before any scene is built.
    match open_edited(|f| drop(f.manifest.as_object_mut().unwrap().remove("asset_catalog_version"))) {
        Err(knz_core::PackageError::Schema { entry, message }) => {
            assert!(entry == "manifest.json" && message.contains("asset_catalog_version"), "{entry}: {message}")
        }
        other => panic!("a missing manifest catalog version must be a schema error, got {:?}", other.map(|_| ())),
    }
    // A catalog this build does not bundle, even when manifest and instances agree on it.
    let v2 = edited_station(|f| {
        f.manifest["asset_catalog_version"] = "stanavi-props-v2".into();
        instances(f, "stanavi-props-v2");
    });
    match v2 {
        Err(SceneError::UnsupportedCatalog { entry, version }) => assert_eq!((entry.as_str(), version.as_str()), ("manifest.json", "stanavi-props-v2")),
        other => panic!("an unknown catalog must be refused, got {:?}", other.map(|_| ())),
    }
    // The manifest names the supported catalog but the placements come from another.
    match edited_station(|f| instances(f, "stanavi-props-v2")) {
        Err(SceneError::Schema { entry, message }) => assert!(entry == "3d/instances.json" && message.contains("differs"), "{entry}: {message}"),
        other => panic!("a catalog mismatch must be a schema error, got {:?}", other.map(|_| ())),
    }
    // Malformed v1.2 fields are reported, not read as "this package has no v1.2 content".
    for edit in [(|f| f.manifest["asset_catalog_version"] = 7.into()) as fn(&mut knz_core::testkit::Fixture), |f| {
        f.manifest["entries"]["circulation_spec"] = serde_json::json!(["3d/circulation_spec.json"])
    }] {
        match open_edited(edit) {
            Err(knz_core::PackageError::Schema { entry, .. }) => assert_eq!(entry, "manifest.json"),
            other => panic!("a malformed manifest field must be a schema error, got {:?}", other.map(|_| ())),
        }
    }
}

#[test]
fn cutaway_removes_upper_floors_and_rising_connectors_but_keeps_shafts_below() {
    for options in [StationOptions::v1_2(), StationOptions::legacy()] {
        let mut scene = scene_3d(&options, F1);
        let frame = scene.snapshot();
        let assets = scene.assets().clone();
        assert_eq!(frame.floors.iter().map(|f| f.state).collect::<Vec<_>>(), [FloorState::Opaque, FloorState::Opaque, FloorState::Hidden, FloorState::Hidden]);
        assert!(frame.ghost.is_empty());

        // Nothing of 2F or 3F (floor meshes or their tracks) is drawn or casts a shadow.
        for item in frame.opaque.iter().chain(&frame.glass).chain(&frame.shadow_casters) {
            if let Some(floor) = floor_of_mesh(&assets, item.mesh) {
                assert!(floor <= F1, "floor {floor} is above the cut");
            }
        }
        assert!(frame.opaque.iter().any(|i| floor_of_mesh(&assets, i.mesh) == Some(B1)));
        assert!(frame.opaque.iter().any(|i| floor_of_mesh(&assets, i.mesh) == Some(F1)));

        // Circulation: flights rising above 1F hide as a whole; elevators keep
        // the storeys at and below it.
        let feature = |id: &str| assets.circulation_features.find(id).unwrap() as u16;
        let circulation: Vec<(Vec3, u16)> = frame.opaque.iter().filter(|i| assets.circulation.contains(&i.mesh)).flat_map(|i| drawn(&assets, i)).collect();
        let has = |id: &str| circulation.iter().any(|(_, f)| *f == feature(id));
        for id in ["stairs-a", "esc-a", "esc-b", "stairs-b", "esc-c"] {
            assert!(!has(id), "{id} rises above the active floor and must be hidden");
        }
        for id in ["stairs-c", "esc-d", "ev-a", "ev-b"] {
            assert!(has(id), "{id} is at or below the active floor and must stay");
        }
        let shaft: Vec<f32> = circulation.iter().filter(|(_, f)| *f == feature("ev-a")).map(|(p, _)| p.y).collect();
        let (lo, hi) = shaft.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &y| (lo.min(y), hi.max(y)));
        // B1F and 1F storeys of the four-stop shaft: cut exactly at the 2F slab.
        assert!((lo + 6.0).abs() < 0.05 && hi > 5.9 && hi < 6.2, "ev-a spans {lo} .. {hi}");

        // Props follow their floor.
        for draw in &frame.props {
            let batch = &assets.props.batches[draw.batch];
            assert!(batch.instances[draw.instances.start as usize..draw.instances.end as usize].iter().all(|i| i.floor_y <= 0.01));
        }

        // Stepping up a floor brings 2F and its connectors back.
        scene.set_active_floor(F2);
        scene.settle();
        let frame = scene.snapshot();
        assert_eq!(frame.floors[F2].state, FloorState::Opaque);
        assert_eq!(frame.floors[F3].state, FloorState::Hidden);
        let has =
            |id: &str| frame.opaque.iter().filter(|i| assets.circulation.contains(&i.mesh)).flat_map(|i| drawn(&assets, i)).any(|(_, f)| f == feature(id));
        assert!(has("stairs-a") && has("esc-a") && !has("stairs-b"));
    }
}

#[test]
fn ghost_mode_keeps_upper_floors_as_one_translucent_layer() {
    let mut scene = scene_3d(&StationOptions::v1_2(), F1);
    scene.set_cutaway_mode(CutawayMode::Ghost);
    scene.settle();
    let frame = scene.snapshot();
    let assets = scene.assets().clone();
    let alpha = assets.palette.ghost_alpha;
    assert_eq!(frame.floors.iter().map(|f| f.state).collect::<Vec<_>>(), [FloorState::Opaque, FloorState::Opaque, FloorState::Ghost, FloorState::Ghost]);
    assert!(frame.floors[F2].opacity == alpha && frame.floors[F3].opacity == alpha);
    let ghost_floors: Vec<usize> = frame.ghost.iter().filter_map(|i| floor_of_mesh(&assets, i.mesh)).collect();
    assert!(ghost_floors.contains(&F2) && ghost_floors.contains(&F3) && ghost_floors.iter().all(|f| *f >= F2));
    assert!(frame.ghost.iter().all(|i| i.opacity == alpha));
    // Ghosts neither occlude as opaque geometry, nor cast shadows, nor stack glass.
    for item in frame.opaque.iter().chain(&frame.shadow_casters).chain(&frame.glass) {
        assert!(floor_of_mesh(&assets, item.mesh).is_none_or(|f| f <= F1));
    }
    // Ghosted floors are not interactive.
    assert!(!scene.is_floor_shown(F2) && scene.is_floor_shown(F1));
}

#[test]
fn floors_fade_instead_of_popping() {
    let mut scene = scene_3d(&StationOptions::v1_2(), F3);
    scene.set_active_floor(F1);
    assert!(scene.tick(1.0 / 60.0));
    let frame = scene.snapshot();
    let fading = frame.floors[F3].opacity;
    assert!(fading > 0.5 && fading < 1.0 && frame.floors[F3].state == FloorState::Ghost, "{fading}");
    // Picking and the route already follow the goal state.
    assert!(!scene.is_floor_shown(F3));
    let mut frames = 0;
    while scene.tick(1.0 / 60.0) {
        frames += 1;
        assert!(frames < 600, "the fade must settle");
    }
    assert_eq!(scene.snapshot().floors[F3].state, FloorState::Hidden);
}

#[test]
fn plan_view_shows_exactly_the_active_storey() {
    let mut scene = Scene::new(assets(&StationOptions::v1_2()), 1280, 800);
    assert_eq!(scene.mode(), ViewMode::Plan2d);
    assert_eq!(scene.active_floor(), F1, "a station opens on its ground floor");
    let frame = scene.snapshot();
    let assets = scene.assets().clone();
    assert_eq!(frame.floors.iter().map(|f| f.state).collect::<Vec<_>>(), [FloorState::Hidden, FloorState::Opaque, FloorState::Hidden, FloorState::Hidden]);
    assert!(frame.opaque.iter().filter_map(|i| floor_of_mesh(&assets, i.mesh)).all(|f| f == F1));
    // True orthographic top-down: the projection has no perspective term.
    assert_eq!(frame.camera.rig.tilt, 0.0);
    assert_eq!(frame.camera.proj.0[11], 0.0);
    // A plan keeps both ends of the connectors that touch the floor.
    let feature = |id: &str| assets.circulation_features.find(id).unwrap() as u16;
    let has = |id: &str| frame.opaque.iter().filter(|i| assets.circulation.contains(&i.mesh)).flat_map(|i| drawn(&assets, i)).any(|(_, f)| f == feature(id));
    assert!(has("stairs-a") && has("stairs-c") && has("ev-a") && !has("stairs-b"));
}

#[test]
fn explode_lifts_floors_and_stretches_circulation() {
    let mut scene = scene_3d(&StationOptions::v1_2(), F3);
    let before = scene.snapshot();
    scene.set_explode(2.0);
    assert!(scene.tick(1.0 / 60.0), "the spread animates");
    scene.settle();
    let frame = scene.snapshot();
    let assets = scene.assets().clone();
    assert_eq!(frame.explode, 2.0);
    // Each floor rises by its own elevation: gaps double, slabs keep their thickness.
    assert_eq!(frame.floors.iter().map(|f| f.y_offset).collect::<Vec<_>>(), [-6.0, 0.0, 6.0, 11.0]);
    let top_of = |frame: &FrameSnapshot, floor: usize| {
        frame
            .opaque
            .iter()
            .filter(|i| assets.floors[floor].meshes.contains(&i.mesh))
            .flat_map(|i| drawn(&assets, i))
            .map(|(p, _)| p.y)
            .fold(f32::NEG_INFINITY, f32::max)
    };
    assert!((top_of(&frame, F3) - top_of(&before, F3) - 11.0).abs() < 0.02);
    assert!((top_of(&frame, F1) - top_of(&before, F1)).abs() < 0.02);
    // Circulation stretches so every flight still lands on its floors.
    let stairs = assets.circulation_features.find("stairs-b").unwrap() as u16;
    let ys: Vec<f32> = frame
        .opaque
        .iter()
        .filter(|i| assets.circulation.contains(&i.mesh))
        .flat_map(|i| drawn(&assets, i))
        .filter(|(_, f)| *f == stairs)
        .map(|(p, _)| p.y)
        .collect();
    let (lo, hi) = ys.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &y| (lo.min(y), hi.max(y)));
    assert!(lo > 11.0 && lo < 12.6 && hi > 21.9 && hi < 24.5, "stairs-b spans {lo} .. {hi}");
    assert!(frame.props.iter().all(|p| !p.instances.is_empty()));
}

#[test]
fn route_ribbon_is_sliced_at_the_cutaway_plane() {
    let options = StationOptions::v1_2();
    let pkg = open_station(&options);
    let route = plan_route(&pkg, nodes::ENTRANCE, nodes::PLATFORM_3F);
    assert!(route.length_m > 100.0 && route.points.last().unwrap().enu[2] == 11.0);

    let mut scene = scene_3d(&options, F3);
    scene.set_route(Some(route));
    let whole = scene.snapshot().route.expect("a route frame");
    assert!(whole.mesh.triangle_count() > 50 && whole.mesh.bounds().max.y > 11.0);
    // Both ends are in view: a green origin pin on 1F, a red destination pin on the 3F platform.
    let pins = |frame: &knz_scene::scene::RouteFrame| frame.mesh.pins.iter().map(|p| (p.kind, p.position.y.floor())).collect::<Vec<_>>();
    assert_eq!(pins(&whole), [(PinKind::Origin, 0.0), (PinKind::Destination, 11.0)]);
    let palette = scene.assets().palette;
    assert_eq!((whole.origin_color, whole.destination_color), (palette.route_origin.linear(), palette.route_destination.linear()));
    let [origin, destination] = [palette.route_origin.rgb8(), palette.route_destination.rgb8()];
    assert!(origin[1] > origin[0] + 60 && origin[1] > origin[2] + 40, "the origin reads green: {origin:?}");
    assert!(destination[0] > destination[1] + 100 && destination[0] > destination[2] + 100, "the destination reads red: {destination:?}");
    assert_eq!(scene.snapshot().route.unwrap().generation, whole.generation, "an unchanged view reuses the ribbon");

    // Cut at 1F: the part that climbs to 2F and beyond is gone, not left floating.
    scene.set_active_floor(F1);
    scene.settle();
    let cut = scene.snapshot().route.unwrap();
    assert!(cut.generation > whole.generation);
    assert!(cut.mesh.bounds().max.y < 1.0, "{:?}", cut.mesh.bounds());
    assert_eq!(pins(&cut), [(PinKind::Origin, 0.0)], "the destination's storey is cut away, and its pin with it");
    assert!(cut.mesh.triangle_count() > 8 && cut.mesh.triangle_count() < whole.mesh.triangle_count());

    // Spread floors: the ribbon follows the exploded elevations.
    scene.set_active_floor(F3);
    scene.set_explode(2.0);
    scene.settle();
    let spread = scene.snapshot().route.unwrap();
    assert!(spread.mesh.bounds().max.y > 22.0);
    assert_eq!(pins(&spread), [(PinKind::Origin, 0.0), (PinKind::Destination, 22.0)]);
    assert_eq!((spread.color, spread.xray_alpha), (scene.assets().palette.route.linear(), scene.assets().palette.route_xray_alpha));

    // Along-route metres are real metres whatever the spread.
    let far = spread.mesh.vertices.iter().map(|v| v.along_m).fold(0.0f32, f32::max);
    assert!((far - spread.mesh.length_m).abs() < 0.5);
}

#[test]
fn picking_resolves_units_skips_cut_floors_and_stays_under_a_millisecond() {
    let mut scene = scene_3d(&StationOptions::v1_2(), F3);
    let assets = scene.assets().clone();

    // Straight at the elevated platform: 3F answers.
    let camera = scene.snapshot().camera;
    let on_platform = camera.project(Vec3::from_enu([0.0, 29.0, 11.0]));
    let hit = scene.pick(on_platform.x, on_platform.y).expect("the platform is under the cursor");
    assert_eq!((hit.floor, hit.unit_id.as_deref()), (F3, Some("unit-3f-platform")));
    assert_eq!(assets.floors[hit.floor].level, hit.level);
    assert!((hit.enu[0]).abs() < 0.05 && (hit.enu[1] - 29.0).abs() < 0.05 && (hit.enu[2] - 11.0).abs() < 0.05, "{:?}", hit.enu);

    // A grid of rays over the whole view: with every storey on show, some land on 2F and 3F.
    let grid: Vec<(f32, f32)> = (0..24 * 15).map(|i| ((i % 24) as f32 * 53.0 + 30.0, (i / 24) as f32 * 53.0 + 30.0)).collect();
    let floors_hit = |scene: &Scene| -> Vec<usize> { grid.iter().filter_map(|&(x, y)| scene.pick(x, y)).map(|hit| hit.floor).collect() };
    assert!(floors_hit(&scene).iter().any(|&floor| floor > F1));

    // The building cut at 1F: rays pass through where 2F and 3F were and only
    // ever land on a floor that is on show.
    scene.set_active_floor(F1);
    scene.settle();
    let below = floors_hit(&scene);
    assert!(below.len() > 20, "only {} rays hit the cut station", below.len());
    assert!(below.iter().all(|&floor| floor <= F1), "a cut-away floor was hit");
    let where_3f_was = scene.snapshot().camera.project(Vec3::from_enu([0.0, 29.0, 11.0]));
    assert!(scene.pick(where_3f_was.x, where_3f_was.y).is_none_or(|hit| hit.floor <= F1));
    // Ghosted floors are not hit either.
    scene.set_cutaway_mode(CutawayMode::Ghost);
    scene.settle();
    assert!(!scene.snapshot().ghost.is_empty());
    assert!(floors_hit(&scene).iter().all(|&floor| floor <= F1), "a ghosted floor was hit");

    // Plan view, a tenant: the stable unit id comes back, with the package-frame position.
    scene.set_mode(ViewMode::Plan2d);
    scene.frame_station();
    scene.settle();
    let camera = scene.snapshot().camera;
    let office = camera.project(Vec3::from_enu([-20.0, -35.0, 0.0]));
    let hit = scene.pick(office.x, office.y).unwrap();
    assert_eq!(hit.unit_id.as_deref(), Some(UNIT_TICKET_OFFICE));
    assert!((hit.enu[0] + 20.0).abs() < 0.1 && (hit.enu[1] + 35.0).abs() < 0.1);
    assert!(scene.select_unit(hit.unit_id.as_deref()));
    assert!(scene.pick(-50.0, -50.0).is_none(), "off-station taps resolve to nothing");

    // Latency over a spread of rays (even unoptimised, a pick is far below the 1 ms gate).
    scene.set_mode(ViewMode::Oblique3d);
    scene.set_cutaway_mode(CutawayMode::Cutaway);
    scene.set_active_floor(F3);
    scene.settle();
    let mut times = Vec::new();
    let mut hits = 0;
    for i in 0..100 {
        let (px, py) = (40.0 + (i % 10) as f32 * 130.0, 60.0 + (i / 10) as f32 * 75.0);
        let start = Instant::now();
        hits += usize::from(scene.pick(px, py).is_some());
        times.push(start.elapsed());
    }
    times.sort();
    assert!(hits > 20, "only {hits} of 100 rays hit the station");
    assert!(times[50].as_micros() < 1_000, "p50 pick took {:?}", times[50]);
}

#[test]
fn selection_tints_one_unit_on_its_floor() {
    let mut scene = scene_3d(&StationOptions::v1_2(), F3);
    assert!(scene.snapshot().highlight.is_none());
    assert!(scene.select_unit(Some(UNIT_TICKET_OFFICE)));
    let frame = scene.snapshot();
    let assets = scene.assets().clone();
    let highlight = frame.highlight.expect("highlight state");
    assert_eq!(highlight.floor, F1);
    assert_eq!(assets.floors[F1].features.id(highlight.feature), Some(UNIT_TICKET_OFFICE));
    for item in &frame.opaque {
        let expected = if assets.floors[F1].meshes.contains(&item.mesh) { highlight.feature } else { NO_HIGHLIGHT };
        assert_eq!(item.highlight_feature, expected);
    }
    assert!(!scene.select_unit(Some("unit-that-does-not-exist")));
    assert!(scene.snapshot().highlight.is_none());
}

#[test]
fn label_anchors_follow_floor_visibility_and_declutter() {
    let options = StationOptions::v1_2();
    let pkg = open_station(&options);
    let mut scene = scene_3d(&options, F1);
    let assets = scene.assets().clone();
    let anchors = scene.labels(&LabelOptions::default());
    assert_eq!(anchors.len(), assets.labels.len());
    let mut shown_pois = 0;
    for (anchor, source) in anchors.iter().zip(&assets.labels) {
        if source.floor > F1 {
            assert!(!anchor.visible, "labels of cut-away floors must hide");
        }
        match anchor.kind {
            LabelKind::Floor(floor) => assert_eq!(anchor.visible, floor <= F1, "floor tag {floor}"),
            LabelKind::Poi(poi) => {
                if anchor.visible {
                    shown_pois += 1;
                    assert!(anchor.x >= 0.0 && anchor.x <= 1280.0 && anchor.y >= 0.0 && anchor.y <= 800.0);
                    assert_eq!(assets.floor_of_level(pkg.pois().get(poi).level), Some(source.floor));
                }
            }
        }
    }
    assert!(shown_pois >= 3, "{shown_pois} POI labels survived");
    // No two visible labels overlap.
    let boxes: Vec<_> = anchors.iter().filter(|a| a.visible).collect();
    let [w, h] = LabelOptions::default().box_px;
    for (i, a) in boxes.iter().enumerate() {
        for b in &boxes[i + 1..] {
            assert!((a.x - b.x).abs() >= w - 0.01 || (a.y - b.y).abs() >= h - 0.01, "{a:?} overlaps {b:?}");
        }
    }
    // Floor tags belong to the stacked 3D view only.
    scene.set_mode(ViewMode::Plan2d);
    scene.settle();
    assert!(scene.labels(&LabelOptions::default()).iter().all(|a| !(matches!(a.kind, LabelKind::Floor(_)) && a.visible)));
}

#[test]
fn labels_under_an_upper_slab_are_occluded_until_the_slab_is_cut_away() {
    let options = LabelOptions { tier1_max_mpp: f32::MAX, tier2_max_mpp: f32::MAX, ..LabelOptions::default() };
    let mut scene = scene_3d(&StationOptions::v1_2(), F3);
    let assets = scene.assets().clone();
    // Every storey has a footprint, and the concourse slabs are far larger than a label.
    for floor in &assets.floors {
        assert!(floor.slab.area_m2() > 400.0, "{}: {} m²", floor.short_name, floor.slab.area_m2());
    }

    // The whole stack on show: POIs under the upper slabs are out of sight.
    let stacked = scene.labels(&options);
    let hidden: Vec<usize> = (0..stacked.len()).filter(|&i| stacked[i].occluded).collect();
    assert!(hidden.len() >= 3, "only {} labels are under a slab", hidden.len());
    for &i in &hidden {
        let (anchor, source) = (&stacked[i], &assets.labels[i]);
        assert!(!anchor.visible && matches!(anchor.kind, LabelKind::Poi(_)), "{anchor:?}");
        assert!(source.floor < F3, "nothing is above the top storey");
        // The verdict is the geometry's: straight above the anchor's crossing point, an upper slab is solid.
        let camera = scene.snapshot().camera;
        let world = source.position + Vec3 { x: 0.0, y: options.lift_m, z: 0.0 };
        let towards = camera.screen_ray(anchor.x, anchor.y).origin - world;
        let covered = assets.floors[source.floor + 1..].iter().any(|upper| {
            let t = (upper.y - world.y) / towards.y;
            t > 0.0 && t < 1.0 && upper.slab.covers(world.x + towards.x * t, world.z + towards.z * t)
        });
        assert!(covered, "{anchor:?} is not under any slab");
    }
    assert!(stacked.iter().zip(&assets.labels).any(|(a, s)| a.visible && s.floor == F3), "the top storey keeps its labels");
    // Floor tags are never hidden: they are how a covered storey is reached.
    assert!(stacked.iter().filter(|a| matches!(a.kind, LabelKind::Floor(_))).all(|a| a.visible && !a.occluded));

    // Cut the building at each hidden label's own storey: nothing is above it any more.
    for &i in &hidden {
        let floor = assets.labels[i].floor;
        scene.set_active_floor(floor);
        scene.settle();
        let anchors = scene.labels(&options);
        assert!(!anchors[i].occluded, "{:?} is still occluded with {} active", anchors[i], assets.floors[floor].short_name);
        // No storey above the cut contributes a label or hides one on the active storey.
        for (anchor, source) in anchors.iter().zip(&assets.labels) {
            assert!(source.floor <= floor || !(anchor.visible || anchor.occluded));
            assert!(source.floor != floor || !anchor.occluded);
        }
        // A hidden label was only ever out of sight, not out of the running.
        let alone = knz_scene::labels::project_labels(&assets.labels[i..=i], &scene.snapshot().camera, |_| Some(0.0), &[], &options);
        assert!(alone[0].visible);
    }

    // Ghosted upper storeys are see-through: they hide no label on the active one.
    scene.set_active_floor(F1);
    scene.set_cutaway_mode(CutawayMode::Ghost);
    scene.settle();
    let ghosted = scene.labels(&options);
    assert!(ghosted.iter().zip(&assets.labels).all(|(a, s)| s.floor != F1 || !a.occluded));
    // The basement under the solid ground floor is another matter.
    assert!(ghosted.iter().zip(&assets.labels).any(|(a, s)| s.floor == B1 && a.occluded));
    // A plan shows one storey: nothing is stacked on it.
    scene.set_mode(ViewMode::Plan2d);
    scene.settle();
    assert!(scene.labels(&options).iter().all(|a| !a.occluded));
}

#[test]
fn frame_snapshots_are_plain_shareable_data() {
    fn plain<T: Send + Sync + Clone + 'static>() {}
    plain::<FrameSnapshot>();
    plain::<SceneAssets>();
    let mut scene = scene_3d(&StationOptions::v1_2(), F3);
    let (a, b) = (scene.snapshot(), scene.snapshot());
    assert_eq!(a, b, "a settled scene produces identical frames");
    assert!(a.draw_item_count() > 4 && a.draw_item_count() < 64, "{} draws", a.draw_item_count());
    assert!(a.triangle_count() > 5_000);
    assert_eq!(a.clear_color, {
        let c = scene.assets().palette.backdrop.linear();
        [c[0], c[1], c[2], 1.0]
    });
}
