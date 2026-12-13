//! Package → assets → scene, against the synthetic four-storey station.

use std::ops::ControlFlow;
use std::sync::Arc;
use std::time::Instant;

use knz_scene::assets::CirculationSource;
use knz_scene::camera::TILT_3D;
use knz_scene::labels::{LabelAnchor, LabelKind, LabelOptions, LabelScratch};
use knz_scene::math::{vec3, Vec3};
use knz_scene::mesh::snorm_position;
use knz_scene::props::CatalogId;
use knz_scene::route::{PinKind, RoutePath};
use knz_scene::scene::{explode_max, recession, FloorState, NO_HIGHLIGHT, NO_SLAB, RECEDE_MAX, STACK_WINDOW};
use knz_scene::testkit::{nodes, open_station, plan_route, synthetic_station, GlbAuthor, GlbEncoding, StationOptions, UNIT_LOCKERS, UNIT_TICKET_OFFICE};
use knz_scene::{CutawayMode, DrawItem, FrameSnapshot, PickOptions, Scene, SceneAssets, SceneOptions, Theme, UserPosition, ViewMode, Viewport};

const B1: usize = 0;
const F1: usize = 1;
const F2: usize = 2;
const F3: usize = 3;

fn assets(options: &StationOptions) -> Arc<SceneAssets> {
    Arc::new(SceneAssets::from_package(&open_station(options), &SceneOptions::default()).expect("scene assets"))
}

/// The stacked ("All floors") view at true scale these tests were written against;
/// a new scene shows a single floor at a 1.4× spread.
fn stacked(scene: &mut Scene) {
    scene.set_cutaway_mode(CutawayMode::Stack);
    scene.set_explode(1.0);
}

fn scene_3d(options: &StationOptions, active: usize) -> Scene {
    let mut scene = Scene::new(assets(options), 1280, 800);
    stacked(&mut scene);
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

/// Locker bays the core reports per POI are exactly the
/// `coin_locker_bay_{s,m,l}` props the scene draws in that POI's unit.
#[test]
fn locker_poi_bay_counts_match_the_drawn_prop_instances() {
    let pkg = open_station(&StationOptions::v1_2());
    let assets = SceneAssets::from_package(&pkg, &SceneOptions::default()).unwrap();
    let in_unit = |catalog: CatalogId, unit: &str| {
        assets.props.batches.iter().filter(|b| b.catalog == catalog).flat_map(|b| &b.instances).filter(|i| i.unit_id.as_deref() == Some(unit)).count() as u32
    };
    let pois = pkg.pois();
    let locker = pois.get(pois.index_of("poi-lockers").expect("locker POI"));
    assert_eq!(locker.unit_id.as_deref(), Some(UNIT_LOCKERS));
    let bays = locker.locker_bays.expect("the locker room has bays");
    let drawn =
        (in_unit(CatalogId::CoinLockerBayS, UNIT_LOCKERS), in_unit(CatalogId::CoinLockerBayM, UNIT_LOCKERS), in_unit(CatalogId::CoinLockerBayL, UNIT_LOCKERS));
    assert_eq!((bays.small, bays.medium, bays.large), drawn);
    assert_eq!(bays.total(), 3);
    // The kiosk shares the unit but is not a bay; every other POI has none.
    assert_eq!(in_unit(CatalogId::CoinLockerKiosk, UNIT_LOCKERS), 1);
    assert!(pois.all().iter().filter(|p| p.id != "poi-lockers").all(|p| p.locker_bays.is_none()));

    // A legacy package ships no placements, so no counts.
    let legacy = open_station(&StationOptions::legacy());
    assert!(legacy.pois().all().iter().all(|p| p.locker_bays.is_none()));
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

        // Nothing of 2F or 3F (floor meshes or their tracks) is drawn.
        for item in frame.opaque.iter().chain(&frame.glass) {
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
        if options.v1_2 {
            // Parametric v1.2 elevators render true-scale 2.55 m cabs (plus 6 cm teal cap) on
            // B1F and 1F, joined by a translucent glass hoistway spanning B1F..1F.
            assert!((lo + 6.0).abs() < 0.05 && hi > 2.5 && hi < 2.7, "ev-a cabs span {lo} .. {hi}");
            let glass_ev: Vec<f32> = frame
                .glass
                .iter()
                .filter(|i| assets.circulation.contains(&i.mesh))
                .flat_map(|i| drawn(&assets, i))
                .filter(|(_, f)| *f == feature("ev-a"))
                .map(|(p, _)| p.y)
                .collect();
            let (glo, ghi) = glass_ev.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &y| (lo.min(y), hi.max(y)));
            assert!((glo + 6.0).abs() < 0.05 && ghi.abs() < 0.05, "ev-a glass hoistway spans {glo} .. {ghi}");
        } else {
            // Legacy baked four-stop monolith: cut exactly at the 2F slab.
            assert!((lo + 6.0).abs() < 0.05 && hi > 5.9 && hi < 6.2, "ev-a spans {lo} .. {hi}");
        }
        // Upward-leaving connectors from 1F route to `opaque_clipped` (`fs_lit_clip` at +1.8 m).
        let clipped_circ: Vec<(Vec3, u16)> =
            frame.opaque_clipped.iter().filter(|i| assets.circulation.contains(&i.mesh)).flat_map(|i| drawn(&assets, i)).collect();
        for id in ["stairs-a", "esc-a", "esc-b"] {
            assert!(clipped_circ.iter().any(|(_, f)| *f == feature(id)), "{id} must route to opaque_clipped at +1.8 m");
        }
        assert!((frame.clip_y - 1.8).abs() < 1e-4, "clip_y = {}", frame.clip_y);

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
    scene.set_cutaway_mode(CutawayMode::StackGhost);
    scene.settle();
    let frame = scene.snapshot();
    let assets = scene.assets().clone();
    let alpha = scene.theme().ghost_alpha;
    assert_eq!(frame.floors.iter().map(|f| f.state).collect::<Vec<_>>(), [FloorState::Opaque, FloorState::Opaque, FloorState::Ghost, FloorState::Ghost]);
    assert!(frame.floors[F2].opacity == alpha && frame.floors[F3].opacity == alpha);
    let ghost_floors: Vec<usize> = frame.ghost.iter().filter_map(|i| floor_of_mesh(&assets, i.mesh)).collect();
    assert!(ghost_floors.contains(&F2) && ghost_floors.contains(&F3) && ghost_floors.iter().all(|f| *f >= F2));
    assert!(frame.ghost.iter().all(|i| i.opacity == alpha));
    // Ghosts neither occlude as opaque geometry nor stack glass.
    for item in frame.opaque.iter().chain(&frame.glass) {
        assert!(floor_of_mesh(&assets, item.mesh).is_none_or(|f| f <= F1));
    }
    // Ghosted floors are not interactive.
    assert!(!scene.is_floor_shown(F2) && scene.is_floor_shown(F1));
}

#[test]
fn a_new_theme_refades_the_ghosted_floors() {
    let mut scene = scene_3d(&StationOptions::v1_2(), F1);
    scene.set_cutaway_mode(CutawayMode::StackGhost);
    scene.settle();
    let fainter = Theme { ghost_alpha: 0.3, ..*scene.theme() };
    scene.set_theme(fainter);
    scene.settle();
    let frame = scene.snapshot();
    assert_eq!((frame.floors[F2].opacity, frame.floors[F3].opacity), (0.3, 0.3));
    assert!(frame.ghost.iter().all(|i| i.opacity == 0.3));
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
    stacked(&mut scene);
    assert_eq!(scene.mode(), ViewMode::Plan2d);
    assert_eq!(scene.active_floor(), F1, "a station opens on its ground floor");
    let frame = scene.snapshot();
    let assets = scene.assets().clone();
    assert_eq!(frame.floors.iter().map(|f| f.state).collect::<Vec<_>>(), [FloorState::Hidden, FloorState::Opaque, FloorState::Hidden, FloorState::Hidden]);
    assert!(frame.opaque.iter().filter_map(|i| floor_of_mesh(&assets, i.mesh)).all(|f| f == F1));
    // True orthographic top-down: the projection has no perspective term.
    assert_eq!(frame.camera.rig.tilt, 0.0);
    assert_eq!(frame.camera.proj.0[11], 0.0);
    // The storey is drawn from its IMDF plan, without its connectors.
    assert_eq!(frame.plan.as_ref().map(|p| p.floors.iter().map(|d| d.floor).collect::<Vec<_>>()), Some(vec![F1]));
    assert!(frame.opaque.iter().all(|i| !assets.circulation.contains(&i.mesh)));

    // Drawn from the meshes instead, a plan keeps both ends of the connectors that touch the floor.
    let options = SceneOptions { plans: false, ..SceneOptions::default() };
    let assets = Arc::new(SceneAssets::from_package(&open_station(&StationOptions::v1_2()), &options).expect("scene assets"));
    let mut scene = Scene::new(assets.clone(), 1280, 800);
    stacked(&mut scene);
    let frame = scene.snapshot();
    assert!(frame.plan.is_none());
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
    // Four storeys on show: the request is kept, the spread clamped to what four allow.
    let k = explode_max(4);
    assert!(k > 1.15 && k < 2.0, "{k}");
    assert_eq!((scene.explode_requested(), frame.explode), (2.0, k));
    // Each floor rises by its own elevation: gaps widen by the spread, slabs keep their thickness.
    let offsets: Vec<f32> = frame.floors.iter().map(|f| f.y_offset).collect();
    for (got, y) in offsets.iter().zip([-6.0f32, 0.0, 6.0, 11.0]) {
        assert!((got - y * (k - 1.0)).abs() < 1e-4, "{offsets:?}");
    }
    let top_of = |frame: &FrameSnapshot, floor: usize| {
        frame
            .opaque
            .iter()
            .filter(|i| assets.floors[floor].meshes.contains(&i.mesh))
            .flat_map(|i| drawn(&assets, i))
            .map(|(p, _)| p.y)
            .fold(f32::NEG_INFINITY, f32::max)
    };
    assert!((top_of(&frame, F3) - top_of(&before, F3) - 11.0 * (k - 1.0)).abs() < 0.02);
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
    assert!(lo > 6.0 * k - 1.0 && lo < 6.0 * k + 0.6 && hi > 11.0 * k - 0.1 && hi < 11.0 * k + 2.5, "stairs-b spans {lo} .. {hi}");
    assert!(frame.props.iter().all(|p| !p.instances.is_empty()));

    // Two storeys allow more of the request; a single floor none of it, and the request survives both.
    scene.set_active_floor(F1);
    scene.settle();
    assert_eq!((scene.explode(), scene.explode_limit()), (explode_max(2), explode_max(2)));
    scene.set_cutaway_mode(CutawayMode::SingleFloor);
    scene.settle();
    assert_eq!((scene.explode(), scene.explode_limit(), scene.explode_requested()), (1.0, 1.0, 2.0));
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
    let theme = *scene.theme();
    assert_eq!((whole.origin_color, whole.destination_color), (theme.route_origin.linear(), theme.route_destination.linear()));
    let [origin, destination] = [theme.route_origin.rgb8(), theme.route_destination.rgb8()];
    assert!(origin[1] > origin[0] + 60 && origin[1] > origin[2] + 40, "the origin reads green: {origin:?}");
    assert!(destination[0] > destination[1] + 100 && destination[0] > destination[2] + 100, "the destination reads red: {destination:?}");
    assert_eq!(scene.snapshot().route.unwrap().generation, whole.generation, "an unchanged view reuses the ribbon");

    // Cut at 1F: the upward-leaving hop is cleanly sliced at head height (+1.8 m)
    // with a cutaway arrowhead tip, instead of floating up to 2F or vanishing abruptly.
    scene.set_active_floor(F1);
    scene.settle();
    let cut = scene.snapshot().route.unwrap();
    assert!(cut.generation > whole.generation);
    assert!(cut.mesh.bounds().max.y > 1.5 && cut.mesh.bounds().max.y <= 2.1, "{:?}", cut.mesh.bounds());
    assert!(cut.upward_cut_along_m >= 0.0, "expected cutaway arrowhead at +1.8 m tip");
    assert_eq!(pins(&cut), [(PinKind::Origin, 0.0)], "the destination's storey is cut away, and its pin with it");
    assert!(cut.mesh.triangle_count() > 8 && cut.mesh.triangle_count() < whole.mesh.triangle_count());

    // Spread floors: the ribbon follows the exploded elevations.
    scene.set_active_floor(F3);
    scene.set_explode(2.0);
    scene.settle();
    let spread = scene.snapshot().route.unwrap();
    let k = scene.explode();
    assert!(k > 1.2 && spread.mesh.bounds().max.y > 11.0 * k);
    assert_eq!(pins(&spread), [(PinKind::Origin, 0.0), (PinKind::Destination, (11.0 * k + 0.65).floor())]);
    assert_eq!((spread.color, spread.xray_alpha), (scene.theme().route.linear(), scene.theme().route_xray_alpha));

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
    scene.set_cutaway_mode(CutawayMode::StackGhost);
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
    scene.set_cutaway_mode(CutawayMode::Stack);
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
            LabelKind::Building(_) => unreachable!("the fixture has no building labels"),
        }
    }
    assert!(shown_pois >= 3, "{shown_pois} POI labels survived");
    // No two visible labels overlap.
    let boxes: Vec<_> = anchors.iter().filter(|a| a.visible).collect();
    let [w, h] = LabelOptions::default().box_pt;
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
    scene.set_cutaway_mode(CutawayMode::StackGhost);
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
        let c = scene.theme().backdrop;
        [c[0], c[1], c[2], 1.0]
    });
}

/// Where a POI's label is drawn, in points.
fn label_point(scene: &Scene, pkg: &knz_core::LoadedPackage, poi_id: &str) -> Option<(f32, f32)> {
    let poi = pkg.pois().index_of(poi_id).unwrap();
    let (mut scratch, mut visible) = (LabelScratch::default(), Vec::new());
    scene.visible_labels(&LabelOptions::default(), &mut scratch, &mut visible);
    visible.iter().find(|v| scene.assets().labels[v.source as usize].kind == LabelKind::Poi(poi)).map(|v| (v.x, v.y))
}

#[test]
fn taps_resolve_point_pois_and_the_poi_that_names_a_unit() {
    let options = StationOptions::v1_2();
    let pkg = open_station(&options);
    let mut scene = Scene::new(assets(&options), 1280, 800);
    stacked(&mut scene);
    scene.frame_station();
    scene.settle();

    // A point POI (a ticket gate has no room of its own): the label is the target.
    let (x, y) = label_point(&scene, &pkg, "poi-gate").expect("the gate is a landmark: always labelled");
    let hit = scene.pick(x + 9.0, y - 7.0).expect("a tap beside the label");
    assert_eq!(hit.poi_id.as_deref(), Some("poi-gate"));
    assert_eq!(hit.floor, F1);
    // Out of reach of every label, on the open concourse: the polygon answers, and no POI names it.
    let hit = scene.pick_with(x + 9.0, y - 7.0, &PickOptions { hit_radius_pt: 2.0, ..PickOptions::default() }).unwrap();
    assert_eq!((hit.poi_id, hit.feature.is_some()), (None, true));

    // A tenant: tapping anywhere in the room resolves to the POI that names the unit.
    let camera = scene.snapshot().camera;
    let corner = camera.project(Vec3::from_enu([-28.0, -38.0, 0.0]));
    let hit = scene.pick_with(corner.x, corner.y, &PickOptions { hit_radius_pt: 4.0, ..PickOptions::default() }).unwrap();
    assert_eq!((hit.unit_id.as_deref(), hit.poi_id.as_deref()), (Some(UNIT_TICKET_OFFICE), Some("poi-ticket-office")));
    assert!((hit.enu[0] + 28.0).abs() < 0.1 && (hit.enu[1] + 38.0).abs() < 0.1, "the hit stays where the finger landed: {:?}", hit.enu);

    // A label hanging past the edge of the station: nothing is under the tap, the POI still answers.
    let (x, y) = label_point(&scene, &pkg, "poi-entrance-sw").expect("the entrance is a landmark");
    let none = PickOptions { hit_radius_pt: 0.0, ..PickOptions::default() };
    let below = (0..=22).map(|d| y + d as f32).find(|&ty| scene.pick_with(x, ty, &none).is_none()).expect("the slab ends within reach of the label");
    let hit = scene.pick(x, below).expect("the label is within reach");
    assert_eq!((hit.poi_id.as_deref(), hit.feature, hit.unit_id), (Some("poi-entrance-sw"), None, None));
    assert!((hit.enu[0] + 50.0).abs() < 0.01 && (hit.enu[1] + 38.0).abs() < 0.01, "{:?}", hit.enu);

    // A label that is not drawn cannot be tapped: on a cut-away storey, or non-finite input.
    scene.set_mode(ViewMode::Oblique3d);
    scene.set_active_floor(B1);
    scene.frame_station();
    scene.settle();
    assert!(label_point(&scene, &pkg, "poi-gate").is_none());
    let grid = (0..40 * 25).map(|i| ((i % 40) as f32 * 32.0, (i / 40) as f32 * 32.0));
    assert!(grid.filter_map(|(x, y)| scene.pick(x, y)).all(|hit| hit.floor == B1 && hit.poi_id.as_deref() != Some("poi-gate")));
    assert!(scene.pick(f32::NAN, 10.0).is_none() && scene.pick(10.0, f32::INFINITY).is_none());
}

#[test]
fn a_tapped_label_names_its_own_unit_never_the_one_under_the_finger() {
    let options = StationOptions::v1_2();
    let pkg = open_station(&options);
    let mut scene = Scene::new(assets(&options), 1280, 800);
    stacked(&mut scene);
    let (office, concourse) = (scene.assets().find_unit(UNIT_TICKET_OFFICE).unwrap(), scene.assets().find_unit("unit-1f-concourse").unwrap());
    let index = |poi_id: &str| pkg.pois().index_of(poi_id).unwrap() as usize;
    assert_eq!(scene.assets().poi_units[index("poi-ticket-office")], Some(office));
    assert_eq!(scene.assets().poi_units[index("poi-gate")], None, "a gate has no polygon of its own");
    assert_eq!(scene.assets().poi_units.len(), pkg.pois().all().len());
    // Close enough for the facilities to be labelled, clear of the landmarks: 0.2 m to the point.
    scene.camera_mut().fly_to(Some(0.0), Some(-10.0), None, Some(160.0), None, None);
    scene.settle();
    let camera = scene.snapshot().camera;
    let under = PickOptions { hit_radius_pt: 0.0, ..PickOptions::default() };

    // The gate stands on the concourse. Its label is the target; the concourse is not what was tapped.
    let (x, y) = label_point(&scene, &pkg, "poi-gate").expect("the gate is a landmark");
    for (dx, dy) in [(3.0, 2.0), (9.0, -7.0), (-15.0, 12.0)] {
        let floor = scene.pick_with(x + dx, y + dy, &under).expect("the slab is under the label");
        assert!(floor.unit_id.as_deref().is_some_and(|id| id.ends_with("concourse")) && floor.poi_id.is_none(), "{floor:?}");
        let hit = scene.pick(x + dx, y + dy).expect("within reach of the label");
        assert_eq!((hit.poi_id.as_deref(), hit.unit_id.as_deref(), hit.feature), (Some("poi-gate"), None, None), "tap at ({dx}, {dy})");
        // Where the finger landed is still reported.
        assert_eq!((hit.floor, hit.enu), (F1, floor.enu));
    }

    // The ticket office's label, tapped where it hangs over the concourse in front of the room.
    let (x, y) = label_point(&scene, &pkg, "poi-ticket-office").expect("facilities are labelled at this zoom");
    let front = camera.project(Vec3::from_enu([-20.0, -28.5, 0.0]));
    // A fat finger: 32 pt of reach, and the tap 27 pt up the screen from the label.
    let reach = PickOptions { hit_radius_pt: 32.0, ..PickOptions::default() };
    assert!((front.x - x).abs() < 1.0 && (front.y - y).abs() < reach.hit_radius_pt, "the tap is within reach of the label: {front:?} vs ({x}, {y})");
    let floor = scene.pick_with(front.x, front.y, &under).unwrap();
    assert_eq!((floor.unit_id.as_deref(), floor.feature), (Some("unit-1f-concourse"), Some(concourse.1)), "the concourse is under the finger");
    let hit = scene.pick_with(front.x, front.y, &reach).unwrap();
    assert_eq!((hit.poi_id.as_deref(), hit.unit_id.as_deref(), hit.feature), (Some("poi-ticket-office"), Some(UNIT_TICKET_OFFICE), Some(office.1)));
    assert!((hit.enu[1] + 28.5).abs() < 0.1, "{:?}", hit.enu);
    // Selecting what the tap named tints the office, not the concourse.
    assert!(scene.select_unit(hit.unit_id.as_deref()));
    assert_eq!(scene.snapshot().highlight.map(|h| (h.floor, h.feature)), Some(office));

    // Inside the room the ray and the label agree: the same unit, where the finger landed.
    let inside = camera.project(Vec3::from_enu([-24.0, -36.0, 0.0]));
    let hit = scene.pick(inside.x, inside.y).unwrap();
    assert_eq!((hit.poi_id.as_deref(), hit.unit_id.as_deref(), hit.feature), (Some("poi-ticket-office"), Some(UNIT_TICKET_OFFICE), Some(office.1)));
    assert!((hit.enu[0] + 24.0).abs() < 0.1 && (hit.enu[1] + 36.0).abs() < 0.1, "{:?}", hit.enu);
    // And off every label, the polygon under the tap still answers for itself.
    let open = camera.project(Vec3::from_enu([-60.0, 0.0, 0.0]));
    let hit = scene.pick(open.x, open.y).unwrap();
    assert_eq!((hit.poi_id, hit.unit_id.as_deref()), (None, Some("unit-1f-concourse")));
}

#[test]
fn the_visible_label_pass_matches_the_full_pass_on_a_station() {
    let mut scene = scene_3d(&StationOptions::v1_2(), F3);
    let (mut scratch, mut visible) = (LabelScratch::default(), Vec::new());
    for mode in [ViewMode::Oblique3d, ViewMode::Plan2d] {
        scene.set_mode(mode);
        scene.frame_station();
        scene.settle();
        let options = LabelOptions::default();
        let full = scene.labels(&options);
        scene.visible_labels(&options, &mut scratch, &mut visible);
        let mut expected: Vec<u32> = (0..full.len() as u32).filter(|&i| full[i as usize].visible).collect();
        let mut got: Vec<u32> = visible.iter().map(|v| v.source).collect();
        assert!(got.len() >= 3 && got.len() < full.len(), "{mode:?}: {} of {} labels drawn", got.len(), full.len());
        // Claim order: a truncated buffer keeps landmarks and floor tags before tenants.
        assert!(visible.windows(2).all(|w| w[0].tier <= w[1].tier));
        got.sort_unstable();
        expected.sort_unstable();
        assert_eq!(got, expected, "{mode:?}");
    }
}

#[test]
fn points_not_pixels_drive_labels_framing_and_picking() {
    let options = StationOptions::v1_2();
    let build = |viewport: Viewport| {
        let mut scene = Scene::new(assets(&options), 1, 1);
        stacked(&mut scene);
        assert!(scene.set_viewport(viewport));
        scene.set_mode(ViewMode::Oblique3d);
        scene.set_route(Some(plan_route(&open_station(&options), nodes::ENTRANCE, nodes::PLATFORM_3F)));
        scene.frame_route();
        scene.settle();
        scene
    };
    // The same phone at 1×, 2× and 3×, a route sheet over the lower 45 %.
    let pad = |v: Viewport| v.with_padding_pt(47.0, 0.0, 383.0, 0.0);
    let one = build(pad(Viewport::new(393, 852)));
    for (px, scale) in [((786, 1704), 2.0), ((1179, 2556), 3.0)] {
        let dense = build(pad(Viewport::new(px.0, px.1).with_scale_factor(scale)));
        assert_eq!(dense.viewport().size_pt(), [393.0, 852.0]);
        assert_eq!(one.camera().rig(), dense.camera().rig(), "{scale}×: same framing");
        assert_eq!(one.labels(&LabelOptions::default()), dense.labels(&LabelOptions::default()), "{scale}×: same labels, same tiers");
        for (x, y) in [(120.0, 200.0), (196.5, 240.0), (300.0, 420.0)] {
            assert_eq!(one.pick(x, y), dense.pick(x, y), "{scale}×: a tap at ({x}, {y}) pt");
        }
    }
    // The whole route sits above the sheet.
    let camera = one.camera().snapshot(one.explode());
    for p in &one.route().unwrap().points {
        let s = camera.project(Vec3::from_enu([p.enu[0], p.enu[1], p.enu[2] * one.explode()]));
        assert!(s.y > 47.0 && s.y < 852.0 - 383.0 && s.x > 0.0 && s.x < 393.0, "{s:?} is under the sheet");
    }
    // Physical pixels only size the swapchain.
    let dense = build(pad(Viewport::new(1179, 2556).with_scale_factor(3.0)));
    assert_eq!((dense.viewport().width_px, dense.viewport().height_px), (1179, 2556));
    assert!(!build(Viewport::new(393, 852)).set_viewport(Viewport::new(393, 852).with_scale_factor(f32::NAN)));
}

#[test]
fn reduced_motion_freezes_the_chevron_clock() {
    let options = StationOptions::v1_2();
    let mut scene = scene_3d(&options, F3);
    scene.set_route(Some(plan_route(&open_station(&options), nodes::ENTRANCE, nodes::PLATFORM_3F)));
    assert!(scene.route_flows());
    for _ in 0..30 {
        scene.tick(1.0 / 60.0);
    }
    let flowing = scene.snapshot().time_s;
    assert!((flowing - 0.5).abs() < 1e-3, "{flowing}");
    scene.set_reduced_motion(true);
    assert!(!scene.route_flows());
    scene.set_mode(ViewMode::Plan2d);
    for _ in 0..30 {
        assert!(!scene.tick(1.0 / 60.0), "nothing animates under reduced motion");
    }
    assert_eq!(scene.snapshot().time_s, flowing, "the chevrons stand still");
    assert!(scene.camera().is_settled());
    // A non-finite frame time never poisons the clock.
    scene.set_reduced_motion(false);
    scene.tick(f32::NAN);
    scene.tick(f32::INFINITY);
    assert_eq!(scene.snapshot().time_s, flowing);
}

#[test]
fn the_position_anchor_follows_the_camera_and_the_cutaway() {
    let options = StationOptions::v1_2();
    let pkg = open_station(&options);
    let mut scene = Scene::new(assets(&options), 1000, 800);
    stacked(&mut scene);
    scene.frame_station();
    scene.settle();
    let level_1f = pkg.levels().index_of("level-1f").unwrap();
    let here = UserPosition { enu: [10.0, -5.0, 0.0], level: Some(level_1f), accuracy_m: 4.0, heading_deg: Some(90.0) };

    // Plan view, north up: the dot is where the point projects, east is to the right.
    let anchor = scene.project_position(&here).unwrap();
    let camera = scene.snapshot().camera;
    let expected = camera.project(Vec3::from_enu(here.enu));
    assert!((anchor.x - expected.x).abs() < 0.01 && (anchor.y - expected.y).abs() < 0.01, "{anchor:?}");
    assert!((anchor.accuracy_radius_pt - 4.0 / camera.metres_per_point()).abs() < 0.05, "{anchor:?}");
    assert!((anchor.heading_screen_rad.unwrap() - std::f32::consts::FRAC_PI_2).abs() < 1e-3);
    assert_eq!((anchor.floor, anchor.floor_shown, anchor.on_screen), (Some(F1), true, true));

    // Rotating the map rotates the heading on screen by the same angle.
    scene.camera_mut().gesture(500.0, 400.0, 0.0, 0.0, 1.0, 0.5, 0.0);
    let turned = scene.project_position(&here).unwrap();
    let delta = turned.heading_screen_rad.unwrap() - anchor.heading_screen_rad.unwrap();
    assert!((delta.abs() - 0.5).abs() < 1e-3, "{delta}");
    assert!((turned.accuracy_radius_pt - anchor.accuracy_radius_pt).abs() < 0.05);

    // Another storey in plan: the dot keeps its place but its floor is not on show.
    assert!(scene.set_active_floor(F3));
    scene.settle();
    let hidden = scene.project_position(&here).unwrap();
    assert_eq!((hidden.floor, hidden.floor_shown), (Some(F1), false));
    // No level, no heading, a broken accuracy, a position far off screen.
    let bare = scene.project_position(&UserPosition { enu: [5000.0, 0.0, 0.0], level: None, accuracy_m: f32::NAN, heading_deg: None }).unwrap();
    assert_eq!((bare.floor, bare.floor_shown, bare.on_screen, bare.heading_screen_rad, bare.accuracy_radius_pt), (None, false, false, None, 0.0));
    assert!(scene.project_position(&UserPosition { enu: [f32::NAN, 0.0, 0.0], ..here }).is_none());
}

#[test]
fn focusing_a_poi_switches_storey_and_centres_it_in_the_free_area() {
    let options = StationOptions::v1_2();
    let pkg = open_station(&options);
    let mut scene = Scene::new(assets(&options), 1, 1);
    stacked(&mut scene);
    assert!(scene.set_viewport(Viewport::new(786, 1704).with_scale_factor(2.0).with_padding_pt(0.0, 0.0, 400.0, 0.0)));
    scene.set_mode(ViewMode::Oblique3d);
    scene.settle();
    let poi = pkg.pois().index_of("poi-platform-3").unwrap();
    assert!(scene.focus_poi(poi));
    scene.settle();
    assert_eq!(scene.active_floor(), F3);
    let (x, y) = label_point(&scene, &pkg, "poi-platform-3").expect("the focused POI is labelled");
    assert!((x - 196.5).abs() < 12.0 && (y - (852.0 - 400.0) * 0.5).abs() < 24.0, "({x}, {y})");
    assert!(!scene.focus_poi(9_999));
}

#[test]
fn floor_tags_glide_through_a_full_turn() {
    // A phone in portrait, all four storeys on show, turned through a full circle in 0.01 rad steps.
    let options = StationOptions::v1_2();
    let mut scene = Scene::new(assets(&options), 390, 844);
    stacked(&mut scene);
    scene.set_mode(ViewMode::Oblique3d);
    assert!(scene.set_active_floor(F3));
    scene.frame_station();
    scene.settle();
    let labels = LabelOptions::default();
    // A zero-height box never stacks: where each tag would sit on its own.
    let unstacked = LabelOptions { box_pt: [labels.box_pt[0], 0.0], ..labels };
    let tags: Vec<usize> = scene.assets().labels.iter().enumerate().filter(|(_, s)| matches!(s.kind, LabelKind::Floor(_))).map(|(i, _)| i).collect();
    assert_eq!(tags.len(), 4);
    for tilt in [0.02f32, 0.6, TILT_3D] {
        let mut last: Option<(Vec<LabelAnchor>, Vec<LabelAnchor>)> = None;
        let (mut largest_step, mut largest_lift, mut hidden) = (0.0f32, 0.0f32, 0);
        for i in 0..=629 {
            let azimuth = -std::f32::consts::PI + 0.01 * i as f32;
            scene.camera_mut().fly_to(None, None, None, None, Some(azimuth), Some(tilt));
            scene.settle();
            let (anchors, alone) = (scene.labels(&labels), scene.labels(&unstacked));
            for &t in &tags {
                if !anchors[t].visible {
                    hidden += usize::from(alone[t].visible);
                    continue;
                }
                let lift = alone[t].y - anchors[t].y;
                assert!(lift.abs() <= 4.0 * labels.box_pt[1], "tilt {tilt} azimuth {azimuth}: moved {lift} pt off its storey");
                largest_lift = largest_lift.max(lift.abs());
                let Some((was, was_alone)) = &last else { continue };
                if was[t].visible {
                    // How far the stack moved the tag this step, over and above the camera's own motion.
                    let step: f32 = (lift - (was_alone[t].y - was[t].y)).abs();
                    assert!(step <= 3.0, "tilt {tilt} azimuth {azimuth}: the stack moved a tag {step} pt in one step");
                    largest_step = largest_step.max(step);
                }
            }
            last = Some((anchors, alone));
        }
        eprintln!("tilt {tilt}: largest per-step stack movement {largest_step:.2} pt, largest lift {largest_lift:.2} pt, {hidden} of {} tag-steps hidden by the stack", 630 * tags.len());
    }
}

/// A phone in portrait with all four storeys on show in 3D, as `floor_tags_glide_through_a_full_turn` sets it up.
fn four_storeys_on_a_phone() -> (Scene, Vec<usize>) {
    let mut scene = Scene::new(assets(&StationOptions::v1_2()), 390, 844);
    stacked(&mut scene);
    scene.set_mode(ViewMode::Oblique3d);
    assert!(scene.set_active_floor(F3));
    scene.frame_station();
    scene.settle();
    let tags: Vec<usize> = scene.assets().labels.iter().enumerate().filter(|(_, s)| matches!(s.kind, LabelKind::Floor(_))).map(|(i, _)| i).collect();
    assert_eq!(tags.len(), 4);
    (scene, tags)
}

/// The floor tags of one per-frame label pass: source to point.
fn shown_tags(scene: &Scene, options: &LabelOptions, scratch: &mut LabelScratch, tags: &[usize]) -> std::collections::HashMap<usize, (f32, f32)> {
    let mut visible = Vec::new();
    scene.visible_labels(options, scratch, &mut visible);
    visible.iter().filter(|v| tags.contains(&(v.source as usize))).map(|v| (v.source as usize, (v.x, v.y))).collect()
}

#[test]
fn a_still_view_shows_every_floor_tag_at_every_bearing() {
    let (mut scene, tags) = four_storeys_on_a_phone();
    let labels = LabelOptions::default();
    let [w, h] = labels.box_pt;
    let unstacked = LabelOptions { box_pt: [w, 0.0], ..labels };
    let mut held_while_moving = 0;
    for tilt in [0.02f32, 0.6, TILT_3D] {
        let mut scratch = LabelScratch::default();
        for i in 0..=629 {
            let azimuth = -std::f32::consts::PI + 0.01 * i as f32;
            scene.camera_mut().fly_to(None, None, None, None, Some(azimuth), Some(tilt));
            scene.settle();
            // The frame that turned the view here, then the next one, with nothing moving.
            let moving = shown_tags(&scene, &labels, &mut scratch, &tags);
            let still = shown_tags(&scene, &labels, &mut scratch, &tags);
            let alone = scene.labels(&unstacked);
            for &t in &tags {
                assert_eq!(still.contains_key(&t), alone[t].visible, "tilt {tilt} azimuth {azimuth}: tag {t} shown {} in a still view", still.contains_key(&t));
                held_while_moving += usize::from(alone[t].visible && !moving.contains_key(&t));
                // Only a tag that was held back moves when the view stops: one on show stays put.
                if let (Some(a), Some(b)) = (moving.get(&t), still.get(&t)) {
                    assert_eq!(a, b, "tilt {tilt} azimuth {azimuth}: tag {t} jumps as the view stops");
                }
            }
            let boxes: Vec<(f32, f32)> = still.values().copied().collect();
            for (n, a) in boxes.iter().enumerate() {
                for b in &boxes[..n] {
                    assert!((a.0 - b.0).abs() >= w - 1e-3 || (a.1 - b.1).abs() >= h - 1e-3, "tilt {tilt} azimuth {azimuth}: tags at {a:?} and {b:?} overlap");
                }
            }
        }
    }
    // The sweep does cross the bands it settles.
    assert!(held_while_moving > 0);
}

#[test]
fn jitter_at_the_edge_of_a_crossing_band_never_flashes_a_tag() {
    let (mut scene, tags) = four_storeys_on_a_phone();
    let labels = LabelOptions::default();
    let mut edges = 0;
    for tilt in [0.6f32, TILT_3D] {
        // Turning at 0.01 rad a frame, find where a tag's held state changes: the edges of its band.
        let mut scratch = LabelScratch::default();
        let at = |scene: &mut Scene, azimuth: f32| {
            scene.camera_mut().fly_to(None, None, None, None, Some(azimuth), Some(tilt));
            scene.settle();
        };
        let mut last = None;
        let mut found = Vec::new();
        for i in 0..=629 {
            let azimuth = -std::f32::consts::PI + 0.01 * i as f32;
            at(&mut scene, azimuth);
            let shown = shown_tags(&scene, &labels, &mut scratch, &tags);
            if let Some(last) = last.replace(shown.clone()) {
                found.extend(tags.iter().filter(|t| last.contains_key(t) != shown.contains_key(t)).map(|&t| (t, azimuth - 0.005)));
            }
        }
        // At each edge, the view jitters ±0.005 rad, never twice the same, for a second at 60 Hz.
        for (t, edge) in found {
            let mut scratch = LabelScratch::default();
            let mut flips = 0;
            let mut was: Option<bool> = None;
            for frame in 0..60 {
                let wobble = [-0.005, 0.0049, -0.0042, 0.005, -0.0031, 0.0046][frame % 6];
                at(&mut scene, edge + wobble);
                let shown = shown_tags(&scene, &labels, &mut scratch, &tags).contains_key(&t);
                flips += usize::from(was.is_some_and(|was| was != shown));
                was = Some(shown);
            }
            assert!(flips <= 1, "tilt {tilt}: tag {t} flips {flips} times jittering about {edge}");
            edges += 1;
        }
    }
    assert!(edges > 0, "the turn crosses no band");
}

/// FNV-1a over everything a backend uploads or draws with for one chunk.
fn hash_chunk(hash: &mut u64, chunk: &knz_scene::mesh::MeshChunk) {
    let mut eat = |bytes: &[u8]| {
        for &b in bytes {
            *hash = (*hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    eat(knz_scene::mesh::Vertex::as_bytes(&chunk.vertices));
    eat(knz_scene::mesh::index_bytes(&chunk.indices));
    for g in &chunk.groups {
        let band = g.band.map_or([0u32; 2], |b| [b.lo_y.to_bits(), b.hi_y.to_bits()]);
        for word in [g.layer as u32, band[0], band[1], g.start, g.count] {
            eat(&word.to_le_bytes());
        }
    }
    chunk.model.0.iter().chain(&chunk.bounds.min.to_array()).chain(&chunk.bounds.max.to_array()).for_each(|f| eat(&f.to_bits().to_le_bytes()));
}

/// One hash per storey (its floor GLB, then its context tracks) and one for the circulation.
fn geometry_hashes(assets: &SceneAssets) -> Vec<String> {
    let hash_of = |meshes: &mut dyn Iterator<Item = u32>| {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        meshes.for_each(|m| hash_chunk(&mut hash, &assets.meshes[m as usize]));
        format!("{hash:016x}")
    };
    let mut out: Vec<String> = assets.floors.iter().map(|f| hash_of(&mut f.meshes.clone().chain(f.context.iter().copied()))).collect();
    out.push(hash_of(&mut assets.circulation.clone()));
    out
}

#[test]
fn decoded_geometry_is_byte_for_byte_what_it_was() {
    // Taken before the decoder learnt to write meshopt output straight into the
    // chunks: any change here changes what every backend draws.
    let cases: [(&str, StationOptions, [&str; 5]); 4] = [
        ("v1.2 meshopt", StationOptions::v1_2(), ["eea0af59379c49a1", "d201f682f7627edb", "7829285400b55950", "cd0c1200aceb2087", "6b97063b589b62b2"]),
        (
            "v1.2 plain",
            StationOptions { meshopt: false, ..StationOptions::v1_2() },
            ["eea0af59379c49a1", "d201f682f7627edb", "7829285400b55950", "cd0c1200aceb2087", "6b97063b589b62b2"],
        ),
        ("legacy", StationOptions::legacy(), ["eea0af59379c49a1", "d201f682f7627edb", "7829285400b55950", "cd0c1200aceb2087", "7cd124a42404b293"]),
        (
            "float",
            StationOptions { encoding: GlbEncoding::Float, ..StationOptions::legacy() },
            ["7d1896d0c29fe39a", "d81de3a108350ba7", "33d8720121f7c5ae", "037dd589a7c77826", "0fdc8bb22806bedd"],
        ),
    ];
    let mut report = String::new();
    for (name, options, _) in &cases {
        report.push_str(&format!("{name}: {:?}\n", geometry_hashes(&assets(options))));
    }
    for (name, options, expected) in &cases {
        assert_eq!(geometry_hashes(&assets(options)), expected, "{name}\n{report}");
    }
}

/// An archive held outside the decoder's memory, as the browser holds it:
/// every read is a copy.
struct Elsewhere(Vec<u8>);

impl knz_core::package::ArchiveSource for Elsewhere {
    fn size(&self) -> u64 {
        self.0.len() as u64
    }

    fn read(&self, offset: u64, len: usize) -> std::io::Result<Vec<u8>> {
        Ok(self.0[offset as usize..offset as usize + len].to_vec())
    }
}

#[test]
fn a_package_read_through_a_source_decodes_to_the_same_geometry() {
    for station in [StationOptions::v1_2(), StationOptions::legacy()] {
        let bytes = synthetic_station(&station).build();
        let resident = knz_core::LoadedPackage::from_slice(&bytes, &knz_core::OpenOptions::default()).unwrap();
        let source = knz_core::LoadedPackage::from_source(Elsewhere(bytes), &knz_core::OpenOptions::default()).unwrap();
        let serial = SceneOptions { parallel: false, ..SceneOptions::default() };
        let (a, b) = (SceneAssets::from_package(&resident, &serial).unwrap(), SceneAssets::from_package(&source, &serial).unwrap());
        assert_eq!(geometry_hashes(&a), geometry_hashes(&b), "{station:?}");
        assert_eq!((a.labels.len(), &a.poi_units, &a.warnings), (b.labels.len(), &b.poi_units, &b.warnings));
    }
}

#[test]
fn assets_without_geometry_get_it_back_byte_for_byte_from_the_package() {
    let variants = [
        StationOptions::v1_2(),
        StationOptions { meshopt: false, ..StationOptions::v1_2() },
        StationOptions::legacy(),
        StationOptions { context: false, ..StationOptions::v1_2() },
    ];
    for station in variants {
        let pkg = open_station(&station);
        let full = SceneAssets::from_package(&pkg, &SceneOptions::default()).unwrap();
        for parallel in [true, false] {
            let lean = SceneAssets::from_package(&pkg, &SceneOptions { keep_geometry: false, parallel, ..SceneOptions::default() }).unwrap();
            assert!(lean.meshes.iter().all(|m| !m.has_geometry() && m.vertices.is_empty() && m.indices.is_empty()), "{station:?}");
            // Everything but the geometry is what a full decode makes.
            assert_eq!(lean.mesh_stats(), full.mesh_stats());
            for (a, b) in lean.meshes.iter().zip(&full.meshes) {
                assert_eq!(
                    (&a.groups, a.model, a.bounds, a.vertex_count(), a.index_count()),
                    (&b.groups, b.model, b.bounds, b.vertex_count(), b.index_count())
                );
            }
            for (a, b) in lean.floors.iter().zip(&full.floors) {
                assert_eq!((&a.meshes, &a.context, &a.slab, a.bounds, &a.features.ids), (&b.meshes, &b.context, &b.slab, b.bounds, &b.features.ids));
            }
            assert_eq!(
                (&lean.context_meshes, &lean.circulation, &lean.circulation_features.ids),
                (&full.context_meshes, &full.circulation, &full.circulation_features.ids)
            );
            assert_eq!((lean.labels.len(), &lean.poi_units, &lean.warnings), (full.labels.len(), &full.poi_units, &full.warnings));

            let mut refilled = lean.clone();
            let mut batches = 0;
            lean.decode_geometry(&pkg, parallel, |first, chunks| {
                batches += 1;
                for (k, chunk) in chunks.into_iter().enumerate() {
                    let slot = &mut refilled.meshes[first as usize + k];
                    assert!(!slot.has_geometry(), "{station:?}: mesh {} handed over twice", first as usize + k);
                    *slot = chunk;
                }
                ControlFlow::Continue(())
            })
            .unwrap();
            assert!(batches >= full.floors.len(), "a batch per storey at least");
            assert_eq!(geometry_hashes(&refilled), geometry_hashes(&full), "{station:?}");
        }
    }
}

#[test]
fn geometry_that_decodes_differently_is_refused() {
    let pkg = open_station(&StationOptions::v1_2());
    let mut lean = SceneAssets::from_package(&pkg, &SceneOptions { keep_geometry: false, ..SceneOptions::default() }).unwrap();
    // As if the package had changed under the assets: the first storey recorded one chunk fewer.
    lean.floors[0].meshes.end -= 1;
    let mut handed = 0;
    let error = lean
        .decode_geometry(&pkg, false, |_, chunks| {
            handed += chunks.len();
            ControlFlow::Continue(())
        })
        .unwrap_err();
    assert!(error.to_string().contains("other meshes"), "{error}");
}

#[test]
fn single_floor_is_the_3d_default_and_all_floors_recede_by_rank() {
    let assets = assets(&StationOptions::v1_2());
    let mut scene = Scene::new(assets.clone(), 1280, 800);
    assert_eq!(scene.cutaway_mode(), CutawayMode::SingleFloor, "a new scene focuses one storey");
    scene.set_mode(ViewMode::Oblique3d);
    scene.set_active_floor(B1);
    scene.frame_station();
    scene.settle();
    // The basement alone: its storey and its tracks, at true scale and unreceded.
    let frame = scene.snapshot();
    let states: Vec<FloorState> = frame.floors.iter().map(|f| f.state).collect();
    assert_eq!(states, [FloorState::Opaque, FloorState::Hidden, FloorState::Hidden, FloorState::Hidden]);
    assert_eq!((frame.explode, scene.explode_requested()), (1.0, 1.4));
    assert!(frame.opaque.iter().chain(&frame.glass).all(|d| d.recede == 0.0));
    assert!(frame.opaque.iter().any(|d| d.rail), "the basement's tracks are railway context");
    assert!(frame.opaque.iter().all(|d| d.rail == assets.floors[B1].context.contains(&d.mesh)));
    // Only the connectors touching the basement: the flights up to 1F, nothing between upper storeys.
    let touching = |frame: &FrameSnapshot| -> Vec<f32> {
        frame.opaque.iter().filter(|i| assets.circulation.contains(&i.mesh)).flat_map(|i| drawn(&assets, i)).map(|(p, _)| p.y).collect()
    };
    let ys = touching(&frame);
    assert!(!ys.is_empty() && ys.iter().all(|y| *y < 4.0), "circulation above 1F is hidden: {:?}", ys.iter().fold(f32::MIN, |a, b| a.max(*b)));
    // Framed on the storey's own slab, not on the station.
    let slab = assets.floors[B1].slab_bounds();
    assert!(!slab.is_empty() && assets.floors[B1].bounds.extent().x > slab.extent().x + 1.0, "the tracks run past the slab: {slab:?}");

    // "All floors" from 3F: every storey below on show, receded one rank further each, spread as far as four allow.
    scene.set_active_floor(F3);
    scene.set_cutaway_mode(CutawayMode::Stack);
    scene.settle();
    let frame = scene.snapshot();
    assert!(frame.floors.iter().all(|f| f.state == FloorState::Opaque));
    let recedes: Vec<f32> = frame.floors.iter().map(|f| f.recede).collect();
    assert_eq!(recedes, [recession(3), recession(2), recession(1), 0.0]);
    assert!((frame.explode - 1.4).abs() < 1e-6 && scene.explode_limit() >= 1.4, "the default spread fits four storeys");
    for item in frame.opaque.iter().filter(|i| !assets.circulation.contains(&i.mesh)) {
        let floor = assets.floors.iter().position(|f| f.meshes.contains(&item.mesh) || f.context.contains(&item.mesh)).expect("a storey's chunk");
        assert_eq!(item.recede, recedes[floor]);
        assert!((item.slab_y - (assets.floors[floor].y + frame.floors[floor].y_offset)).abs() < 1e-4);
    }
    assert!(frame.opaque.iter().filter(|i| assets.circulation.contains(&i.mesh)).all(|i| i.slab_y == NO_SLAB));
    // Props: one run per recession, none receded more than the cap.
    assert!(frame.props.iter().any(|p| p.recede == 0.0) && frame.props.iter().any(|p| p.recede > 0.5));
    assert!(frame.props.iter().all(|p| p.recede <= RECEDE_MAX));

    // Back to a single floor: the spread eases home and the request is still there.
    scene.set_cutaway_mode(CutawayMode::SingleFloor);
    scene.settle();
    let frame = scene.snapshot();
    assert_eq!((frame.explode, scene.explode_requested()), (1.0, 1.4));
    assert_eq!(frame.floors.iter().filter(|f| f.state != FloorState::Hidden).count(), 1);
}

#[test]
fn a_stack_shows_at_most_five_storeys_and_tall_stacks_spread_less() {
    assert_eq!(STACK_WINDOW, 5);
    assert_eq!(explode_max(1), 2.2);
    assert_eq!(explode_max(STACK_WINDOW), 1.15);
    assert!((1..STACK_WINDOW).all(|n| explode_max(n) > explode_max(n + 1)));
    assert_eq!(explode_max(40), 1.15);
    assert_eq!(recession(1), 1.0 - 0.62);
    assert!((1..8).all(|s| recession(s) <= recession(s + 1) && recession(s) <= RECEDE_MAX));
    assert_eq!(CutawayMode::from_name("cutaway"), Some(CutawayMode::Stack));
    assert_eq!(CutawayMode::from_name("ghost"), Some(CutawayMode::StackGhost));
    for mode in [CutawayMode::SingleFloor, CutawayMode::Stack, CutawayMode::StackGhost] {
        assert_eq!(CutawayMode::from_name(mode.as_str()), Some(mode));
    }
    assert_eq!(CutawayMode::from_name("exploded"), None);
}

#[test]
fn the_accuracy_halo_centres_on_the_raw_estimate_fades_and_stays_on_its_storey() {
    use knz_scene::nav_camera::{halo_alpha, HALO_MAX_ALPHA};
    use knz_scene::PositionHalo;
    let mut scene = scene_3d(&StationOptions::v1_2(), 0);
    scene.set_cutaway_mode(CutawayMode::SingleFloor);
    scene.settle();
    let level = scene.assets().floors[0].level;
    // The dot is snapped onto the route elsewhere; the halo stays on the raw estimate, 3 m off it.
    let halo = PositionHalo { enu: [4.0, -3.0, 0.0], level: Some(level), radius_m: 6.0, alpha: halo_alpha(6.0, 1), stale: false };
    scene.set_position_halo(Some(halo));
    assert!(scene.snapshot().halo.is_none(), "it eases in from nothing");
    scene.tick(0.05);
    let rising = scene.snapshot().halo.expect("easing in").alpha;
    assert!(rising > 0.0 && rising < HALO_MAX_ALPHA);
    scene.settle();
    let frame = scene.snapshot().halo.expect("a halo on the active storey");
    assert_eq!((frame.center.x, frame.center.z, frame.radius_m, frame.alpha), (4.0, 3.0, 6.0, HALO_MAX_ALPHA));
    assert_eq!(frame.color, scene.theme().route.linear());
    // On a storey the single-floor view does not show, it is not drawn.
    let upstairs = scene.assets().floors.iter().position(|f| f.y > 1.0).expect("an upper storey");
    scene.set_position_halo(Some(PositionHalo { level: Some(scene.assets().floors[upstairs].level), ..halo }));
    scene.settle();
    assert!(scene.snapshot().halo.is_none());
    // A confident fix, then none at all, fades it out.
    scene.set_position_halo(Some(PositionHalo { radius_m: 1.0, alpha: halo_alpha(1.0, 3), ..halo }));
    scene.settle();
    assert!(scene.snapshot().halo.is_none() && scene.halo_opacity() == 0.0);
    scene.set_position_halo(Some(halo));
    scene.settle();
    scene.set_position_halo(None);
    assert!(scene.tick(0.016), "the fade-out animates");
    scene.settle();
    assert!(scene.snapshot().halo.is_none());
}

#[test]
fn the_route_cue_reaches_the_ribbon_frame() {
    let package = open_station(&StationOptions::v1_2());
    let mut scene = Scene::new(assets(&StationOptions::v1_2()), 390, 844);
    scene.set_route(Some(plan_route(&package, nodes::ENTRANCE, nodes::PLATFORM_3F)));
    assert_eq!(scene.snapshot().route.unwrap().cue_along_m, -1.0);
    scene.set_route_cue(Some(12.5));
    assert_eq!((scene.route_cue(), scene.snapshot().route.unwrap().cue_along_m), (Some(12.5), 12.5));
    for bad in [Some(f32::NAN), Some(-1.0), None] {
        scene.set_route_cue(bad);
        assert_eq!(scene.snapshot().route.unwrap().cue_along_m, -1.0, "{bad:?}");
    }
}

#[test]
fn reciprocal_distance_lens_avoids_frame_one_perspective_jump_at_100m() {
    let mut scene = Scene::new(assets(&StationOptions::v1_2()), 1280, 800);
    scene.set_mode(ViewMode::Plan2d);
    scene.camera_mut().fly_to(Some(0.0), Some(0.0), Some(0.0), Some(100.0), Some(0.0), Some(0.0));
    scene.settle();
    // Measure foreshortening ratio between a point 25 m closer and 25 m further along north.
    let foreshortening = |snap: &knz_scene::camera::CameraSnapshot| {
        let a = snap.project(vec3(-20.0, 0.0, 25.0));
        let b = snap.project(vec3(20.0, 0.0, 25.0));
        let c = snap.project(vec3(-20.0, 0.0, -25.0));
        let d = snap.project(vec3(20.0, 0.0, -25.0));
        let near_w = (b.x - a.x).abs();
        let far_w = (d.x - c.x).abs();
        near_w / far_w.max(1e-4) - 1.0
    };
    let mut full_3d = scene.clone();
    full_3d.set_mode(ViewMode::Oblique3d);
    full_3d.camera_mut().fly_to(Some(0.0), Some(0.0), Some(0.0), Some(100.0), Some(0.0), Some(TILT_3D));
    full_3d.settle();
    let full_f = foreshortening(&full_3d.snapshot().camera);
    assert!(full_f > 0.15, "3D at 100 m has visible foreshortening: {full_f}");

    // Early into the 2D -> 3D switch (1/60 s), reciprocal-distance remap must stay small,
    // never jumping to ~96% perspective on frame 1.
    scene.set_mode(ViewMode::Oblique3d);
    scene.tick(1.0 / 60.0);
    let early_f = foreshortening(&scene.snapshot().camera);
    assert!(early_f / full_f < 0.25, "frame 1 jumped to {:.1}% of full perspective", 100.0 * early_f / full_f);
}

#[test]
fn tilt_gesture_below_eight_degrees_snaps_to_exact_2d_ortho_and_keeps_bearing() {
    let mut scene = scene_3d(&StationOptions::v1_2(), F1);
    let bearing = 0.72f32;
    scene.camera_mut().fly_to(None, None, None, None, Some(bearing), Some(0.5));
    scene.settle();
    // Tilt down to 5° (< 8°): releasing snaps cleanly back to exact 0.0 2D ortho.
    let target_below = 5.0_f32.to_radians();
    let cur = scene.camera().rig().tilt;
    scene.gesture(640.0, 400.0, 0.0, 0.0, 1.0, 0.0, target_below - cur);
    assert_eq!(scene.mode(), ViewMode::Oblique3d);
    assert!(scene.end_tilt_gesture(), "pitch < 8° must trigger 2D ortho snap");
    assert_eq!(scene.mode(), ViewMode::Plan2d);
    scene.settle();
    let snap = scene.snapshot();
    assert_eq!(snap.camera.rig.tilt, 0.0);
    assert_eq!(snap.camera.rig.lens, 0.0);
    assert_eq!(snap.camera.proj.0[11], 0.0, "exact orthographic matrix");
    assert!((snap.camera.rig.azimuth - bearing).abs() < 1e-3, "bearing preserved across 8° snap");

    // Holding tilt at 5° over > 200 ms of ticks must NOT prematurely snap to 2D
    // and must NOT freeze concurrent camera channels (e.g. floor elevation y_m).
    scene.gesture(640.0, 400.0, 0.0, 0.0, 1.0, 0.0, 5.0_f32.to_radians());
    assert_eq!(scene.mode(), ViewMode::Oblique3d);
    let y_before = scene.camera().rig().y_m;
    scene.set_active_floor(F2);
    for _ in 0..15 {
        scene.tick(1.0 / 60.0);
    }
    assert_eq!(scene.mode(), ViewMode::Oblique3d, "holding tilt at 5° for 250 ms must not auto-snap");
    assert!(scene.camera().rig().y_m > y_before + 0.5, "concurrent y_m move must keep advancing");

    // Under reduced_motion, explicit end_tilt_gesture() snaps to exact 0.0 2D ortho immediately.
    scene.set_reduced_motion(true);
    assert!(scene.end_tilt_gesture(), "pitch < 8° snaps immediately under reduced_motion");
    assert_eq!(scene.mode(), ViewMode::Plan2d);
    let reduced_snap = scene.snapshot();
    assert_eq!(reduced_snap.camera.rig.tilt, 0.0);
    assert_eq!(reduced_snap.camera.rig.lens, 0.0);
    assert_eq!(reduced_snap.camera.proj.0[11], 0.0, "exact orthographic matrix under reduced_motion");
    scene.set_reduced_motion(false);

    // Pitch >= 8° stays in 3D on release.
    scene.gesture(640.0, 400.0, 0.0, 0.0, 1.0, 0.0, 12.0_f32.to_radians());
    assert!(!scene.end_tilt_gesture(), "pitch >= 8° must stay in 3D");
    assert_eq!(scene.mode(), ViewMode::Oblique3d);
}

#[test]
fn mid_tilt_pick_parity_holds_across_tau_and_with_rig_shift_y_lead() {
    let mut scene = scene_3d(&StationOptions::v1_2(), F1);
    scene.set_cutaway_mode(CutawayMode::SingleFloor);
    let target_world = Vec3::from_enu([0.0, 0.0, 0.0]);
    for &tau in &[0.0f32, 0.5, 1.0] {
        let tilt = tau * TILT_3D;
        let lens = knz_scene::blend::lens(tau);
        if tau == 0.0 {
            scene.set_mode(ViewMode::Plan2d);
            scene.camera_mut().fly_to(Some(0.0), Some(0.0), Some(0.0), Some(80.0), Some(0.35), Some(0.0));
            scene.settle();
        } else {
            scene.set_mode(ViewMode::Oblique3d);
            scene.camera_mut().fly_to(Some(0.0), Some(0.0), Some(0.0), Some(80.0), Some(0.35), Some(TILT_3D));
            scene.settle();
            if tau < 1.0 {
                // Drive exact mid-tilt pose via gesture so tilt and lens sit at tau = 0.5.
                let dt = tilt - scene.camera().rig().tilt;
                scene.gesture(640.0, 400.0, 0.0, 0.0, 1.0, 0.0, dt);
                assert!((scene.camera().rig().lens - lens).abs() < 1e-4);
            }
        }
        // Check parity both centred and with PR-G4's Rig.shift_y look-ahead lead active.
        for &lead in &[0.0f32, 0.19] {
            scene.camera_mut().set_follow_lead(lead);
            scene.settle();
            let snap = scene.snapshot();
            let p = snap.camera.project(target_world);
            let hit = scene.pick(p.x, p.y).unwrap_or_else(|| panic!("tau={tau} lead={lead}: pick missed projected point {p:?}"));
            assert_eq!(hit.floor, F1, "tau={tau} lead={lead}");
            assert!((hit.world - target_world).length() < 0.15, "tau={tau} lead={lead}: hit {:?} vs {:?}", hit.world, target_world);
        }
    }
}

#[test]
fn route_stack_shows_only_route_floors_bridges_glass_hoistway_and_falls_back_to_single_floor() {
    let options = StationOptions::v1_2();
    let pkg = open_station(&options);
    let mut scene = scene_3d(&options, F1);
    scene.set_cutaway_mode(CutawayMode::RouteStack);
    scene.settle();

    // Without a route, RouteStack falls back cleanly to SingleFloor.
    assert_eq!(scene.explode_limit(), 1.0);
    assert!(scene.is_floor_shown(F1));
    assert!(!scene.is_floor_shown(B1) && !scene.is_floor_shown(F2) && !scene.is_floor_shown(F3));

    // With a step-free elevator route (1F -> 3F skipping 2F), RouteStack shows ONLY 1F and 3F
    // and bridges the translucent glass hoistway cleanly across the skipped 2F gap.
    let graph = pkg.graph();
    let from = graph.node_index(nodes::ENTRANCE as u32).expect("entrance");
    let to = graph.node_index(nodes::PLATFORM_3F as u32).expect("platform 3f");
    let mut session = knz_core::NavSession::new(pkg.clone());
    let outcome = session.route(&knz_core::RouteRequest::new(from, to, knz_core::Profile::StepFree), 0).expect("route request");
    let route = outcome.route().expect("step-free route");
    let path = RoutePath::from_route(route, &pkg);
    let leg_floors: Vec<usize> = path.legs.iter().filter_map(|l| scene.assets().floor_of_level(l.level)).collect();
    assert!(leg_floors.contains(&F1) && leg_floors.contains(&F3), "route legs: {leg_floors:?}");

    scene.set_route(Some(path));
    scene.set_explode(2.0);
    scene.settle();
    assert!(scene.explode_limit() > 1.0, "multi-floor RouteStack allows floor spread");
    assert!(scene.is_floor_shown(F1) && scene.is_floor_shown(F3));
    assert!(!scene.is_floor_shown(B1), "untouched B1F must be hidden in RouteStack");
    if !leg_floors.contains(&F2) {
        assert!(!scene.is_floor_shown(F2), "skipped 2F must be hidden in RouteStack");
    }
    let frame = scene.snapshot();
    let assets = scene.assets().clone();
    // Translucent glass hoistway spans across the shown storeys (1F..3F), while true-scale cabs stay 2.55 m tall (unstretched).
    let glass_circ: Vec<f32> = frame.glass.iter().filter(|i| assets.circulation.contains(&i.mesh)).flat_map(|i| drawn(&assets, i)).map(|(p, _)| p.y).collect();
    assert!(!glass_circ.is_empty(), "glass hoistway must bridge shown route storeys");
    let k = frame.explode;
    let ev_a = assets.circulation_features.find("ev-a").unwrap() as u16;
    let f3_cab_ys: Vec<f32> = frame
        .opaque
        .iter()
        .filter(|i| assets.circulation.contains(&i.mesh))
        .flat_map(|i| drawn(&assets, i))
        .filter(|(p, f)| *f == ev_a && p.y > 11.0 * k - 0.5)
        .map(|(p, _)| p.y)
        .collect();
    let (cab_lo, cab_hi) = f3_cab_ys.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &y| (lo.min(y), hi.max(y)));
    let cab_h = cab_hi - cab_lo;
    assert!(cab_h > 2.4 && cab_h < 2.8, "3F elevator cab must stay true-scale ~2.55 m at k={k}, got {cab_h:.2} m");

    // Clearing the route restores SingleFloor fallback.
    scene.set_route(None);
    scene.settle();
    assert_eq!(scene.explode_limit(), 1.0);
    assert!(scene.is_floor_shown(F1) && !scene.is_floor_shown(F3));
}

#[test]
fn zoom_sliding_3d_floor_tags_stay_visible_on_zoom_and_cap_at_six() {
    let mut scene = scene_3d(&StationOptions::v1_2(), F3);
    // Zoom tightly into the centre of 1F so the original SW corner of every slab is well off-screen.
    scene.camera_mut().fly_to(Some(0.0), Some(0.0), Some(0.0), Some(24.0), Some(0.0), Some(TILT_3D));
    scene.settle();
    let options = LabelOptions::default();
    let anchors = scene.labels(&options);
    let floor_tags: Vec<_> = scene.assets().labels.iter().zip(&anchors).filter(|(s, _)| matches!(s.kind, LabelKind::Floor(_))).collect();
    // At least one zoomed-in floor's tag must stay visible via 8-pt SlabHull zoom-sliding even though its SW corner is off-screen.
    let snap = scene.camera().snapshot(scene.explode());
    let [fx0, fy0, fx1, fy1] = snap.free_area();
    let slid = floor_tags.iter().any(|(s, a)| {
        let orig = snap.project(s.position + vec3(0.0, options.lift_m, 0.0));
        let orig_off = orig.x < fx0 || orig.x > fx1 || orig.y < fy0 || orig.y > fy1;
        orig_off && a.visible && a.x >= fx0 && a.x <= fx1 && a.y >= fy0 && a.y <= fy1
    });
    assert!(slid, "zoom-sliding SlabHull must keep visible floor tags inside free_area when SW corner is off-screen");

    // Verify MAX_3D_FLOOR_TAGS = 6 cap on a 9-storey synthetic asset.
    let bounds = knz_scene::math::Aabb { min: vec3(-40.0, 0.0, -30.0), max: vec3(40.0, 45.0, 30.0) };
    let mut floors = Vec::new();
    let mut labels = Vec::new();
    for i in 0..9usize {
        let y = i as f32 * 5.0;
        let fb = knz_scene::math::Aabb { min: vec3(-40.0, y, -30.0), max: vec3(40.0, y + 3.0, 30.0) };
        floors.push(knz_scene::assets::FloorAsset {
            group: 0,
            level: i as u16,
            levels: vec![i as u16],
            short_name: format!("{}F", i + 1),
            buildings: Vec::new(),
            ordinal: i as i32,
            y,
            meshes: 0..0,
            context: Vec::new(),
            features: knz_scene::glb::FeatureTable::default(),
            bounds: fb,
            slab_bounds: fb,
            slab: knz_scene::labels::SlabMask::default(),
            slab_hull: knz_scene::labels::SlabHull::from_aabb(&fb),
        });
        labels.push(knz_scene::labels::LabelSource {
            kind: LabelKind::Floor(i),
            position: vec3(-40.0 + i as f32 * 8.0, y, 30.0),
            floor: i,
            tier: 0,
            priority: 1.0e6,
        });
    }
    let tall = Arc::new(knz_scene::SceneAssets { floors, labels, bounds, ..knz_scene::SceneAssets::default() });
    let mut tall_scene = Scene::new(tall, 1280, 800);
    tall_scene.set_cutaway_mode(CutawayMode::Stack);
    tall_scene.set_mode(ViewMode::Oblique3d);
    tall_scene.set_active_floor(8);
    tall_scene.frame_station();
    tall_scene.settle();
    let mut scratch = LabelScratch::default();
    let mut out = Vec::new();
    tall_scene.visible_labels(&options, &mut scratch, &mut out);
    let shown_tags = out.iter().filter(|l| matches!(tall_scene.assets().labels[l.source as usize].kind, LabelKind::Floor(_))).count();
    assert!(shown_tags <= knz_scene::labels::MAX_3D_FLOOR_TAGS, "emitted {shown_tags} > MAX_3D_FLOOR_TAGS");
}

#[test]
fn escalator_comb_plates_are_brushed_metal_at_landings() {
    let assets = assets(&StationOptions::v1_2());
    let esc_a = assets.circulation_features.find("esc-a").expect("esc-a") as u16;
    let metal_verts = assets
        .circulation
        .clone()
        .flat_map(|m| assets.meshes[m as usize].vertices.iter())
        .filter(|v| v.feature[0] == esc_a && v.feature[1] == knz_scene::mesh::MaterialClass::Metal as u16)
        .count();
    assert!(metal_verts >= 16, "expected brushed-metal comb plates & side rails on esc-a, got {metal_verts} vertices");
}

/// The synthetic station plus three groups of storeys below it, each 1.5 m
/// or more from the others:
/// - B3F and B2F stacked 0.5 m apart, B2F's GLB shared by three buildings,
///   one of them B3F's own;
/// - C2F, a GLB shared by two buildings, beside W2F, a wing 0.6 m lower in a
///   building of its own, and under M2F, a mezzanine 1.0 m up in one of C2F's
///   buildings;
/// - EB3, a disconnected storey with B3F's ordinal at another elevation.
///
/// `rank` picks which member of each shared GLB sorts first (its canonical level).
fn basement_cluster(rank: usize) -> Arc<SceneAssets> {
    let mut fixture = synthetic_station(&StationOptions::v1_2());
    let glb = fixture.blobs.iter().find(|(path, _)| path == "3d/floors/b1f.glb").expect("b1f mesh").1.clone();
    let floor = |level: &str, building: &str, ordinal: i32, short: &str, z_m: f64, path: &str| serde_json::json!({ "level_id": level, "building_id": building, "ordinal": ordinal, "short_name": short, "name": { "ja": short, "en": short }, "z_m": z_m, "glb_path": format!("3d/floors/{path}.glb") });
    // Level ids order the members of one elevation, so `rank` moves each
    // building through its shared GLB's member order.
    let mut b2 = ["syn-b2-1", "syn-b2-2", "syn-b2-3"];
    b2.swap(0, rank % 3);
    let mut c2 = ["syn-c2-1", "syn-c2-2"];
    c2.swap(0, rank % 2);
    fixture.manifest["floors"].as_array_mut().unwrap().extend([
        floor("syn-b3", "bldg-a", -3, "B3F", -13.0, "syn-b3"),
        floor(b2[0], "bldg-a", -2, "B2F", -12.5, "syn-b2"),
        floor(b2[1], "bldg-b", -2, "B2F", -12.5, "syn-b2"),
        floor(b2[2], "bldg-c", -2, "B2F", -12.5, "syn-b2"),
        floor(c2[0], "bldg-f", -5, "C2F", -30.0, "syn-c2"),
        floor(c2[1], "bldg-g", -5, "C2F", -30.0, "syn-c2"),
        floor("syn-w2", "bldg-h", -5, "W2F", -30.6, "syn-w2"),
        floor("syn-m2", "bldg-g", -4, "M2F", -29.0, "syn-m2"),
        floor("syn-eb3", "bldg-e", -3, "EB3", -20.0, "syn-eb3"),
    ]);
    for path in ["syn-b3", "syn-b2", "syn-c2", "syn-w2", "syn-m2", "syn-eb3"] {
        fixture.blobs.push((format!("3d/floors/{path}.glb"), glb.clone()));
    }
    let pkg = Arc::new(knz_core::LoadedPackage::from_vec(fixture.build(), &knz_core::OpenOptions::default()).expect("cluster opens"));
    Arc::new(SceneAssets::from_package(&pkg, &SceneOptions::default()).expect("scene assets"))
}

#[test]
fn stacked_storeys_sharing_a_building_stay_distinct_whatever_the_member_order() {
    for rank in 0..6 {
        let assets = basement_cluster(rank);
        let name = |f: usize| assets.floors[f].short_name.as_str();
        let datum = assets.floors.iter().find(|f| f.short_name == "1F").expect("1F").y;
        let by_name = |short: &str| assets.floors.iter().position(|f| f.short_name == short).unwrap_or_else(|| panic!("{short}"));
        let [b3, b2, c2, w2, m2, eb3] = ["B3F", "B2F", "C2F", "W2F", "M2F", "EB3"].map(by_name);
        let cluster = [b3, b2, c2, w2, m2, eb3];
        for (floor, z_m) in [(b3, -13.0), (b2, -12.5), (c2, -30.0), (w2, -30.6), (m2, -29.0), (eb3, -20.0)] {
            assert_eq!(assets.floors[floor].y - datum, z_m, "rank {rank}: {} keeps its manifest elevation", name(floor));
        }
        for (active, expected) in [(b3, vec![b3]), (b2, vec![b2]), (c2, vec![c2, w2]), (w2, vec![c2, w2]), (m2, vec![m2]), (eb3, vec![eb3])] {
            for mode in [ViewMode::Plan2d, ViewMode::Oblique3d] {
                let mut scene = Scene::new(assets.clone(), 1280, 800);
                scene.set_mode(mode);
                scene.set_cutaway_mode(CutawayMode::SingleFloor);
                assert!(scene.set_active_floor(active));
                scene.settle();
                let shown: Vec<&str> = cluster.into_iter().filter(|&f| scene.is_floor_shown(f)).map(name).collect();
                let expected: Vec<&str> = cluster.into_iter().filter(|f| expected.contains(f)).map(name).collect();
                assert_eq!(shown, expected, "rank {rank}, {mode:?}, {} selected", name(active));
            }
        }
    }
}
