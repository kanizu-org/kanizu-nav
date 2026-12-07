//! Integration tests for `3d/connector_views.json` reading, zero-schema
//! fallback, coordinate-frame alignment (`anchor.elev_m != 0`), multi-flight
//! express elevator pass-through rings, narrow-FOV framing, and Stage 0/2
//! floor readiness.

use std::collections::HashMap;
use std::sync::Arc;

use knz_core::guidance::{build as build_guidance, Labels};
use knz_core::package::{LoadedPackage, OpenOptions};
use knz_core::testkit::{Fixture, GraphAuthor, ANCHOR};
use knz_core::{NavSession, Profile, RouteRequest};
use knz_scene::connector_views::{ConnectorViewKind, ConnectorViewSource, CONNECTOR_VIEWS_ENTRY};
use knz_scene::math::{vec3, Vec3};
use knz_scene::mesh::{MaterialClass, TriSoup};
use knz_scene::palette::Palette;
use knz_scene::testkit::{nodes, synthetic_station, GlbAuthor, GlbEncoding, StationOptions};
use knz_scene::transition::{PIP_COMPACT_SIZE, PIP_EXPANDED_SIZE};
use knz_scene::{Scene, SceneAssets, SceneOptions, TransitionKey};
use serde_json::{json, Value};

fn slab_glb(y_local: f32) -> Vec<u8> {
    let mut author = GlbAuthor::new(GlbEncoding::Interleaved);
    let feat = author.feature("unit-slab", "unit");
    let mut soup = TriSoup::new();
    soup.feature = feat;
    let c = Palette::STA_NAVI.zone_free.vertex();
    soup.quad(vec3(-20.0, y_local, 20.0), vec3(20.0, y_local, 20.0), vec3(20.0, y_local, -20.0), vec3(-20.0, y_local, -20.0), c, MaterialClass::Matte);
    author.node(json!({}), soup);
    author.build()
}

/// Builds a 4-storey synthetic station (`B2F`, `B1F`, `1F`, `2F`) with
/// configurable `anchor_elev_m`, optional `3d/connector_views.json`, and
/// express + local elevators + stairs/escalators.
///
/// Relative elevations above `anchor_elev_m` are `-9.0 (B2F)`, `-4.5 (B1F)`,
/// `0.0 (1F)`, and `+4.5 (2F)`.
fn build_four_storey_package(anchor_elev_m: f64, connector_views: Option<Value>, declare_manifest_entry: bool) -> Arc<LoadedPackage> {
    let b2 = ("level-b2f", anchor_elev_m - 9.0);
    let b1 = ("level-b1f", anchor_elev_m - 4.5);
    let f1 = ("level-1f", anchor_elev_m);
    let f2 = ("level-2f", anchor_elev_m + 4.5);

    let mut g = GraphAuthor::new();
    // Express elevator shaft at (east=12, north=8): connects B2F (100) <-> 2F (400) directly, skipping B1F & 1F.
    g.node(100, 12.0, 8.0, b2, "elevator");
    g.node(101, 4.0, 8.0, b2, "walk");
    g.node(400, 12.0, 8.0, f2, "elevator");
    g.node(401, 12.0, 16.0, f2, "walk");
    g.edge(101, 100, json!({}));
    g.edge(400, 401, json!({}));
    g.edge(
        100,
        400,
        json!({
            "connector": "elevator",
            "asset_id": "elevator:main:express",
            "key": "ek-express-ev",
            "step_free": true,
            "door_hint": { "entry": "front", "exit": "rear" }
        }),
    );

    // Local 4-stop elevator shaft at (east=-10, north=5): stops at B2F (200), B1F (210), 1F (220), 2F (230).
    g.node(200, -10.0, 5.0, b2, "elevator");
    g.node(201, -16.0, 5.0, b2, "walk");
    g.node(210, -10.0, 5.0, b1, "elevator");
    g.node(220, -10.0, 5.0, f1, "elevator");
    g.node(230, -10.0, 5.0, f2, "elevator");
    g.node(231, -10.0, -3.0, f2, "walk");
    g.edge(201, 200, json!({}));
    g.edge(230, 231, json!({}));
    for (u, v, key) in [(200, 210, "ek-local-1"), (210, 220, "ek-local-2"), (220, 230, "ek-local-3")] {
        g.edge(
            u,
            v,
            json!({
                "connector": "elevator",
                "asset_id": "elevator:main:local",
                "key": key,
                "step_free": true
            }),
        );
    }

    // Escalator B1F (300) -> 1F (310) running due east.
    g.node(300, 0.0, -10.0, b1, "landing");
    g.node(310, 10.0, -10.0, f1, "landing");
    g.edge(
        300,
        310,
        json!({
            "connector": "escalator",
            "asset_id": "escalator:main:e1",
            "key": "ek-esc-1",
            "step_free": false
        }),
    );

    // Multi-flight stairs B2F (500) -> B1F (510) -> 1F (520), two distinct assets unioned into one transition.
    g.node(500, -4.0, -14.0, b2, "landing");
    g.node(510, 4.0, -14.0, b1, "landing");
    g.node(520, 4.0, -6.0, f1, "landing");
    g.edge(500, 510, json!({ "connector": "stairs", "asset_id": "stair:main:s1", "key": "ek-st-1", "step_free": false }));
    g.edge(510, 520, json!({ "connector": "stairs", "asset_id": "stair:main:s2", "key": "ek-st-2", "step_free": false }));

    let mut entries = json!({
        "network_graph": "network/graph.json",
        "poi_index": "network/poi_index.json"
    });
    let mut texts = Vec::new();
    if let Some(cv) = connector_views {
        if declare_manifest_entry {
            entries["connector_views"] = json!(CONNECTOR_VIEWS_ENTRY);
        }
        texts.push((CONNECTOR_VIEWS_ENTRY.to_owned(), serde_json::to_vec(&cv).expect("cv json")));
    }

    let manifest = json!({
        "schema_version": "1.4",
        "station_id": "test-four-storey",
        "name": { "ja": "テスト駅", "en": "Test Station" },
        "frame": "station-local-tp",
        "vertical_datum": "TP",
        "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": anchor_elev_m },
        "floors": [
            { "level_id": b2.0, "ordinal": -2, "short_name": "B2F", "z_m": b2.1, "glb_path": "3d/b2f.glb" },
            { "level_id": b1.0, "ordinal": -1, "short_name": "B1F", "z_m": b1.1, "glb_path": "3d/b1f.glb" },
            { "level_id": f1.0, "ordinal": 0,  "short_name": "1F",  "z_m": f1.1, "glb_path": "3d/1f.glb" },
            { "level_id": f2.0, "ordinal": 1,  "short_name": "2F",  "z_m": f2.1, "glb_path": "3d/2f.glb" }
        ],
        "entries": entries
    });

    let fixture = Fixture {
        manifest,
        graph: g.graph("1.4"),
        pois: json!({ "schema_version": "1.4", "pois": [] }),
        blobs: vec![
            ("3d/b2f.glb".to_owned(), slab_glb(-9.0)),
            ("3d/b1f.glb".to_owned(), slab_glb(-4.5)),
            ("3d/1f.glb".to_owned(), slab_glb(0.0)),
            ("3d/2f.glb".to_owned(), slab_glb(4.5)),
        ],
        texts,
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    };

    Arc::new(LoadedPackage::from_vec(fixture.build(), &OpenOptions::default()).expect("open four-storey package"))
}

fn authored_connector_views(z_offset: f64, frame_z: &str) -> Value {
    let z = |rel: f64| rel + z_offset;
    json!({
        "schema_version": 1,
        "coordinate_frame": "local_z_up_m",
        "frame": {
            "same_as": "3d/circulation_spec.json",
            "origin": "manifest.anchor",
            "x": "east_m",
            "y": "north_m",
            "z": frame_z
        },
        "views": [
            {
                "asset_id": "elevator:main:express",
                "kind": "elevator",
                "edge_keys": ["ek-express-ev"],
                "lower": { "level_id": "level-b2f", "ordinal": -2, "z_m": z(-9.0), "at": [12.0, 8.0] },
                "upper": { "level_id": "level-2f",  "ordinal": 1,  "z_m": z(4.5),  "at": [12.0, 8.0] },
                "stops": [
                    { "level_id": "level-b2f", "ordinal": -2, "z_m": z(-9.0), "door_bearing_deg": 35.0 },
                    { "level_id": "level-2f",  "ordinal": 1,  "z_m": z(4.5),  "door_bearing_deg": 215.0 }
                ],
                "bounds": { "min": [10.8, 6.8, z(-9.0)], "max": [13.2, 9.2, z(7.05)] },
                "target": [12.0, 8.0, z(-0.975)],
                "fit_radius_m": 8.2,
                "view_bearing_deg": 35.0,
                "view_basis": "door",
                "pitch_deg": 34.0
            },
            {
                "asset_id": "elevator:main:local",
                "kind": "elevator",
                "edge_keys": ["ek-local-1", "ek-local-2", "ek-local-3"],
                "lower": { "level_id": "level-b2f", "ordinal": -2, "z_m": z(-9.0), "at": [-10.0, 5.0] },
                "upper": { "level_id": "level-2f",  "ordinal": 1,  "z_m": z(4.5),  "at": [-10.0, 5.0] },
                "stops": [
                    { "level_id": "level-b2f", "ordinal": -2, "z_m": z(-9.0), "door_bearing_deg": 90.0 },
                    { "level_id": "level-b1f", "ordinal": -1, "z_m": z(-4.5), "door_bearing_deg": 90.0 },
                    { "level_id": "level-1f",  "ordinal": 0,  "z_m": z(0.0),  "door_bearing_deg": 270.0 },
                    { "level_id": "level-2f",  "ordinal": 1,  "z_m": z(4.5),  "door_bearing_deg": 180.0 }
                ],
                "bounds": { "min": [-11.2, 3.8, z(-9.0)], "max": [-8.8, 6.2, z(7.05)] },
                "target": [-10.0, 5.0, z(-0.975)],
                "fit_radius_m": 8.2,
                "view_bearing_deg": 0.0,
                "view_basis": "door",
                "pitch_deg": 34.0
            },
            {
                "asset_id": "escalator:main:e1",
                "kind": "escalator",
                "edge_keys": ["ek-esc-1"],
                "lower": { "level_id": "level-b1f", "ordinal": -1, "z_m": z(-4.5), "at": [0.0, -10.0] },
                "upper": { "level_id": "level-1f",  "ordinal": 0,  "z_m": z(0.0),  "at": [10.0, -10.0] },
                "bounds": { "min": [-0.5, -11.0, z(-4.5)], "max": [10.5, -9.0, z(0.0)] },
                "target": [5.0, -10.0, z(-2.25)],
                "fit_radius_m": 6.0,
                "travel_bearing_deg": 90.0,
                "view_bearing_deg": 0.0,
                "view_basis": "open_side",
                "pitch_deg": 34.0
            }
        ]
    })
}

fn route_between(pkg: &Arc<LoadedPackage>, origin_id: u32, dest_id: u32) -> knz_core::guidance::GuidedRoute {
    let g = pkg.graph();
    let origin = g.node_index(origin_id).expect("origin node");
    let dest = g.node_index(dest_id).expect("dest node");
    let mut session = NavSession::new(Arc::clone(pkg));
    let outcome = session.route(&RouteRequest::new(origin, dest, Profile::Fastest), 0).expect("route");
    let route = outcome.route().expect("route found");
    build_guidance(pkg, route, &Labels::default())
}

fn assert_point_in_ndc(view_proj: &knz_scene::math::Mat4, world: Vec3, label: &str) {
    let [x, y, z, w] = view_proj.project(world);
    assert!(w > 0.0, "{label}: behind camera (w={w})");
    let (nx, ny, nz) = (x / w, y / w, z / w);
    assert!((-1.0..=1.0).contains(&nx), "{label}: ndc.x={nx} outside [-1, 1]");
    assert!((-1.0..=1.0).contains(&ny), "{label}: ndc.y={ny} outside [-1, 1]");
    assert!((0.0..=1.0).contains(&nz), "{label}: ndc.z={nz} outside [0, 1]");
}

#[test]
fn anchor_elev_m_nonzero_aligns_camera_anchors_and_passthrough_rings_within_1cm() {
    const ELEV_M: f64 = 42.5;
    let cases = [
        ("anchor_relative_frame", Some(authored_connector_views(0.0, "up_m_above_anchor_elev_m")), true),
        ("datum_absolute_tp_frame", Some(authored_connector_views(ELEV_M, "tp_m")), true),
        ("zero_schema_fallback", None, false),
    ];

    for (name, cv_json, declare_entry) in cases {
        let pkg = build_four_storey_package(ELEV_M, cv_json, declare_entry);
        let assets = Arc::new(SceneAssets::from_package(&pkg, &SceneOptions::default()).expect("scene assets"));
        let scene = Scene::new(assets.clone(), 1280, 800);

        // Rendered floor slabs live at anchor-relative elevations: -9.0, -4.5, 0.0, +4.5.
        let floor_y = |short: &str| assets.floors.iter().find(|f| f.short_name == short).expect("floor").y;
        assert!((floor_y("B2F") - (-9.0)).abs() < 1e-4, "{name}: B2F slab y");
        assert!((floor_y("B1F") - (-4.5)).abs() < 1e-4, "{name}: B1F slab y");
        assert!((floor_y("1F") - 0.0).abs() < 1e-4, "{name}: 1F slab y");
        assert!((floor_y("2F") - 4.5).abs() < 1e-4, "{name}: 2F slab y");

        let guided = route_between(&pkg, 101, 401);
        assert_eq!(guided.transitions.len(), 1, "{name}: one express elevator transition");
        let plan = scene.plan_transition(&pkg, &guided, 0).expect("transition plan");

        // Entry & exit anchors align within < 1 cm of the rendered floor slabs (ZERO 42.5 m drift!).
        assert!((plan.anchors.entry.y - floor_y("B2F")).abs() < 0.01, "{name}: entry.y={} vs {}", plan.anchors.entry.y, floor_y("B2F"));
        assert!((plan.anchors.exit.y - floor_y("2F")).abs() < 0.01, "{name}: exit.y={} vs {}", plan.anchors.exit.y, floor_y("2F"));
        assert!((plan.anchors.lower_y_m - floor_y("B2F")).abs() < 0.01, "{name}: lower_y_m");
        assert!((plan.anchors.upper_y_m - floor_y("2F")).abs() < 0.01, "{name}: upper_y_m");

        // Camera target Y sits at the midpoint of [-9.0, 4.5 + 2.55] = -0.975 m (within 1 cm, NEVER shifted by 42.5 m!).
        let expected_target_y = (-9.0f32 + (4.5 + 2.55)) * 0.5;
        assert!(
            (plan.camera.target.y - expected_target_y).abs() < 0.01,
            "{name}: camera.target.y={} expected ~{expected_target_y} (anchor.elev_m={ELEV_M})",
            plan.camera.target.y
        );

        // Pass-through rings B1F & 1F align within < 1 cm of rendered slabs.
        assert_eq!(plan.pass_through_rings.len(), 2, "{name}: B1F & 1F pass-through rings");
        assert!((plan.pass_through_rings[0].y_m - floor_y("B1F")).abs() < 0.01, "{name}: B1F ring y_m");
        assert!((plan.pass_through_rings[1].y_m - floor_y("1F")).abs() < 0.01, "{name}: 1F ring y_m");
    }
}

#[test]
fn express_elevator_b2f_to_2f_passthrough_rings_door_bearing_and_narrow_fov_framing() {
    let pkg = build_four_storey_package(0.0, Some(authored_connector_views(0.0, "up_m_above_anchor_elev_m")), true);
    let assets = Arc::new(SceneAssets::from_package(&pkg, &SceneOptions::default()).expect("scene assets"));
    let scene = Scene::new(assets, 1280, 800);
    assert!(scene.connector_views().is_authored());

    let guided = route_between(&pkg, 101, 401);
    let plan = scene.plan_transition(&pkg, &guided, 0).expect("plan");

    assert_eq!(plan.view_source, ConnectorViewSource::Authored);
    assert_eq!(plan.key.asset_id, "elevator:main:express");
    assert_eq!(plan.key.kind, ConnectorViewKind::Elevator);
    assert_eq!(plan.from_short_name, "B2F");
    assert_eq!(plan.to_short_name, "2F");
    assert!(plan.is_express());

    // Express elevator skips B1F and 1F without stopping.
    assert_eq!(plan.pass_through_rings.len(), 2);
    assert_eq!(plan.pass_through_rings[0].level_id, "level-b1f");
    assert_eq!(plan.pass_through_rings[0].ordinal, -1);
    assert!((plan.pass_through_rings[0].y_m - (-4.5)).abs() < 1e-4);
    assert!(!plan.pass_through_rings[0].is_stop);
    assert_eq!(plan.pass_through_rings[0].door_bearing_deg, None);

    assert_eq!(plan.pass_through_rings[1].level_id, "level-1f");
    assert_eq!(plan.pass_through_rings[1].ordinal, 0);
    assert!((plan.pass_through_rings[1].y_m - 0.0).abs() < 1e-4);
    assert!(!plan.pass_through_rings[1].is_stop);
    assert_eq!(plan.pass_through_rings[1].door_bearing_deg, None);

    // Arrival door bearing from `stops[]` at 2F is 215°, departure at B2F is 35°.
    assert_eq!(plan.anchors.door_bearing_deg, Some(215.0));
    assert_eq!(plan.anchors.entry_door_bearing_deg, Some(35.0));

    // Narrow cutaway lens (25°–30°) frames both lower and upper anchors strictly inside NDC [-1, 1]
    // for compact (148×112), expanded (260×200), and portrait (112×148) PiP viewports.
    assert!((25.0..=30.0).contains(&plan.camera.fov_y_deg), "fov_y_deg={}", plan.camera.fov_y_deg);
    for [w, h] in [PIP_COMPACT_SIZE, PIP_EXPANDED_SIZE, [112, 148]] {
        let snap = plan.inset_snapshot(w, h);
        assert_point_in_ndc(&snap.view_proj, plan.anchors.entry, &format!("entry @{w}x{h}"));
        assert_point_in_ndc(&snap.view_proj, plan.anchors.exit, &format!("exit @{w}x{h}"));
        assert_point_in_ndc(&snap.view_proj, plan.camera.target, &format!("target @{w}x{h}"));
    }

    // Local 4-stop elevator B2F -> 2F marks intermediate B1F & 1F as stops with door bearings.
    let local_guided = route_between(&pkg, 201, 231);
    let local_plan = scene.plan_transition(&pkg, &local_guided, 0).expect("local plan");
    assert!(!local_plan.is_express());
    assert_eq!(local_plan.pass_through_rings.len(), 2);
    assert!(local_plan.pass_through_rings[0].is_stop);
    assert_eq!(local_plan.pass_through_rings[0].door_bearing_deg, Some(90.0));
    assert!(local_plan.pass_through_rings[1].is_stop);
    assert_eq!(local_plan.pass_through_rings[1].door_bearing_deg, Some(270.0));
    assert_eq!(local_plan.anchors.door_bearing_deg, Some(180.0));

    // Sub-span ride on local shaft (B1F -> 1F) re-centers camera target Y onto [-4.5, 0.0 + 2.55].
    let sub_guided = route_between(&pkg, 210, 220);
    let sub_plan = scene.plan_transition(&pkg, &sub_guided, 0).expect("sub-span plan");
    assert!(sub_plan.pass_through_rings.is_empty());
    let sub_mid_y = (-4.5f32 + 2.55) * 0.5;
    assert!((sub_plan.camera.target.y - sub_mid_y).abs() < 0.05, "sub_plan target.y={} expected ~{sub_mid_y}", sub_plan.camera.target.y);
    assert_eq!(sub_plan.anchors.door_bearing_deg, Some(270.0));
}

#[test]
fn zero_schema_fallback_synthesizes_valid_plans_on_legacy_synthetic_station() {
    // Standard v1.2 synthetic station has NO `3d/connector_views.json`.
    let pkg = Arc::new(LoadedPackage::from_vec(synthetic_station(&StationOptions::v1_2()).build(), &OpenOptions::default()).expect("pkg"));
    let assets = Arc::new(SceneAssets::from_package(&pkg, &SceneOptions::default()).expect("assets"));
    let mut scene = Scene::new(assets, 1280, 800);

    assert!(!scene.connector_views().is_authored());
    assert!(!scene.connector_views().is_empty(), "fallback synthesizes views from graph connectors");

    // Multi-storey route from 1F entrance to 3F platform.
    let guided = route_between(&pkg, nodes::ENTRANCE as u32, nodes::PLATFORM_3F as u32);
    assert!(!guided.transitions.is_empty());

    let plans = scene.plan_all_transitions(&pkg, &guided);
    assert_eq!(plans.len(), guided.transitions.len());
    for plan in &plans {
        assert_eq!(plan.view_source, ConnectorViewSource::Synthesized);
        assert!(plan.readiness.ready_for_3d_pip);
        assert!(plan.readiness.missing_3d_floors.is_empty());
        let snap = plan.inset_snapshot(PIP_COMPACT_SIZE[0], PIP_COMPACT_SIZE[1]);
        assert_point_in_ndc(&snap.view_proj, plan.anchors.entry, "fallback entry");
        assert_point_in_ndc(&snap.view_proj, plan.anchors.exit, "fallback exit");
    }

    // Active transition selection respects progress_m + lookahead_m.
    let first = &plans[0];
    scene.set_route_progress(0.0);
    assert_eq!(scene.active_transition_plan(&pkg, &guided, first.start_m + 5.0).map(|p| p.key), Some(first.key.clone()));
    // Very short lookahead before approaching the transition yields None.
    if first.start_m > 5.0 {
        assert!(scene.active_transition_plan_at(&pkg, &guided, 0.0, 1.0).is_none());
    }
    // Past the last transition yields None.
    let last_end = plans.last().unwrap().end_m;
    assert!(scene.active_transition_plan_at(&pkg, &guided, last_end + 10.0, 20.0).is_none());
}

#[test]
fn stage0_floor_readiness_gates_3d_pip_until_required_storeys_decode_and_key_hashes() {
    let pkg = build_four_storey_package(0.0, Some(authored_connector_views(0.0, "up_m_above_anchor_elev_m")), false);
    // Even without `manifest.entries.connector_views`, archive lookup finds `3d/connector_views.json`.
    let (assets0, _store, _active) = SceneAssets::stage0_from_package(&pkg, None, &SceneOptions::default()).expect("stage0");
    assert!(assets0.connector_views().is_authored());

    let mut scene = Scene::new(Arc::new(assets0), 1280, 800);
    let guided = route_between(&pkg, 101, 401);

    // Stage 0: zero GLBs decoded yet -> card fallback (`ready_for_3d_pip == false`).
    let plan0 = scene.plan_transition(&pkg, &guided, 0).expect("plan0");
    assert!(!plan0.readiness.ready_for_3d_pip);
    assert!(!plan0.pip_spec().can_render_3d);
    assert_eq!(plan0.readiness.required_floors, vec![0, 1, 2, 3]);
    assert_eq!(plan0.readiness.missing_3d_floors, vec![0, 1, 2, 3]);

    // Decode lower and upper storeys, still missing intermediate storeys -> still falls back.
    scene.mark_floor_3d_ready(0);
    scene.mark_floor_3d_ready(3);
    let plan_partial = scene.plan_transition(&pkg, &guided, 0).expect("plan_partial");
    assert!(!plan_partial.readiness.ready_for_3d_pip);
    assert_eq!(plan_partial.readiness.missing_3d_floors, vec![1, 2]);

    // Decode remaining required storeys -> ready for live 3D PiP!
    scene.mark_floor_3d_ready(1);
    scene.mark_floor_3d_ready(2);
    let plan_ready = scene.plan_transition(&pkg, &guided, 0).expect("plan_ready");
    assert!(plan_ready.readiness.ready_for_3d_pip);
    assert!(plan_ready.readiness.missing_3d_floors.is_empty());

    let pip = plan_ready.pip_spec();
    assert!(pip.can_render_3d);
    assert!((pip.upper_slab_cut_y_m - 4.5).abs() < 1e-4);
    assert!((pip.cutback_side_xz[0].hypot(pip.cutback_side_xz[1]) - 1.0).abs() < 1e-4);

    // TransitionKey works cleanly as a HashMap cache key for PR-F19's PipCacheKey.
    let mut cache: HashMap<TransitionKey, u32> = HashMap::new();
    cache.insert(pip.key.clone(), 42);
    assert_eq!(cache.get(&plan0.key), Some(&42));
}

#[test]
fn escalator_travel_bearing_multi_flight_stairs_and_door_hint_fallback() {
    let mut cv = authored_connector_views(0.0, "up_m_above_anchor_elev_m");
    // Strip door_bearing_deg and view_bearing_deg from express elevator to verify DoorHint fallback.
    cv["views"][0].as_object_mut().unwrap().remove("view_bearing_deg");
    for stop in cv["views"][0]["stops"].as_array_mut().unwrap() {
        stop.as_object_mut().unwrap().remove("door_bearing_deg");
    }

    let pkg = build_four_storey_package(0.0, Some(cv), true);
    let assets = Arc::new(SceneAssets::from_package(&pkg, &SceneOptions::default()).expect("assets"));
    let scene = Scene::new(assets, 1280, 800);

    // Express elevator approached walking due east (4,8)->(12,8), door_hint entry=front exit=rear (through-cab -> exit due east = 90°).
    let ev_guided = route_between(&pkg, 101, 401);
    let ev_plan = scene.plan_transition(&pkg, &ev_guided, 0).expect("ev_plan");
    let ev_door = ev_plan.anchors.door_bearing_deg.expect("DoorHint rear exit bearing");
    assert!((ev_door - 90.0).abs() < 0.1, "DoorHint rear exit matches approach bearing 90° (got {ev_door})");
    assert!((ev_plan.camera.view_bearing_deg - 270.0).abs() < 0.1, "camera looks into arrival door (~270°, got {})", ev_plan.camera.view_bearing_deg);

    // Escalator up (B1F -> 1F) exits along travel_bearing (90°); down (1F -> B1F) exits opposite (270°).
    let esc_up = route_between(&pkg, 300, 310);
    let esc_up_plan = scene.plan_transition(&pkg, &esc_up, 0).expect("esc up");
    assert!((esc_up_plan.anchors.door_bearing_deg.unwrap() - 90.0).abs() < 0.1);
    let esc_down = route_between(&pkg, 310, 300);
    let esc_down_plan = scene.plan_transition(&pkg, &esc_down, 0).expect("esc down");
    assert!((esc_down_plan.anchors.door_bearing_deg.unwrap() - 270.0).abs() < 0.1);

    // Multi-flight stairs B2F -> B1F -> 1F: unioned transition has B1F intermediate landing ring (`is_stop == true`).
    let st_guided = route_between(&pkg, 500, 520);
    assert_eq!(st_guided.transitions.len(), 1);
    assert_eq!(st_guided.transitions[0].flight_count, 2);
    let st_plan = scene.plan_transition(&pkg, &st_guided, 0).expect("multi-flight stair plan");
    assert_eq!(st_plan.flight_count, 2);
    assert_eq!(st_plan.pass_through_rings.len(), 1);
    assert_eq!(st_plan.pass_through_rings[0].level_id, "level-b1f");
    assert!(st_plan.pass_through_rings[0].is_stop);
    let snap = st_plan.inset_snapshot(PIP_EXPANDED_SIZE[0], PIP_EXPANDED_SIZE[1]);
    assert_point_in_ndc(&snap.view_proj, st_plan.anchors.entry, "multi-flight entry");
    assert_point_in_ndc(&snap.view_proj, st_plan.anchors.exit, "multi-flight exit");

    // Multi-flight arrival `travel_bearing_deg`: flight 1 (500->510) runs due East (90°),
    // flight 2 (510->520) runs due North (0°). Using zero-schema synthesized views gives both
    // flights in `matched_views`, and the arrival door bearing must follow the arrival flight (0°).
    let synth_pkg = build_four_storey_package(0.0, None, false);
    let synth_assets = Arc::new(SceneAssets::from_package(&synth_pkg, &SceneOptions::default()).expect("synth assets"));
    let synth_scene = Scene::new(synth_assets, 1280, 800);
    let synth_st_guided = route_between(&synth_pkg, 500, 520);
    let synth_st_plan = synth_scene.plan_transition(&synth_pkg, &synth_st_guided, 0).expect("synth multi-flight plan");
    let arrival_bearing = synth_st_plan.anchors.door_bearing_deg.expect("arrival flight bearing");
    assert!(arrival_bearing.abs() < 0.1 || (arrival_bearing - 360.0).abs() < 0.1, "expected arrival flight bearing 0°, got {arrival_bearing}");
}

#[test]
fn adjacent_transitions_do_not_leak_preceding_hop_edge_key() {
    let b2 = ("level-b2f", -9.0);
    let b1 = ("level-b1f", -4.5);
    let f1 = ("level-1f", 0.0);

    let mut g = GraphAuthor::new();
    // Back-to-back connectors sharing node 20: escalator B2F->B1F immediately into stairs B1F->1F.
    g.node(10, 0.0, 0.0, b2, "landing");
    g.node(20, 10.0, 0.0, b1, "landing");
    g.node(30, 10.0, 10.0, f1, "landing");
    g.edge(10, 20, json!({ "connector": "escalator", "asset_id": "esc:prev", "key": "ek-prev", "step_free": false }));
    // Omit `asset_id` on stairs so lookup falls back to `edge_keys`.
    g.edge(20, 30, json!({ "connector": "stairs", "key": "ek-next", "step_free": false }));

    let cv = json!({
        "schema_version": 1,
        "coordinate_frame": "local_z_up_m",
        "views": [
            {
                "asset_id": "esc:prev",
                "kind": "escalator",
                "edge_keys": ["ek-prev"],
                "lower": { "level_id": "level-b2f", "ordinal": -2, "z_m": -9.0, "at": [0.0, 0.0] },
                "upper": { "level_id": "level-b1f", "ordinal": -1, "z_m": -4.5, "at": [10.0, 0.0] },
                "bounds": { "min": [-1.0, -1.0, -9.0], "max": [11.0, 1.0, -3.5] },
                "target": [5.0, 0.0, -6.75],
                "fit_radius_m": 6.0
            },
            {
                "asset_id": "stair:next",
                "kind": "stairs",
                "edge_keys": ["ek-next"],
                "lower": { "level_id": "level-b1f", "ordinal": -1, "z_m": -4.5, "at": [10.0, 0.0] },
                "upper": { "level_id": "level-1f", "ordinal": 0, "z_m": 0.0, "at": [10.0, 10.0] },
                "bounds": { "min": [9.0, -1.0, -4.5], "max": [11.0, 11.0, 1.0] },
                "target": [10.0, 5.0, -2.25],
                "fit_radius_m": 6.0
            }
        ]
    });

    let fixture = Fixture {
        manifest: json!({
            "schema_version": "1.4",
            "station_id": "test-adjacent",
            "name": { "ja": "隣接", "en": "Adjacent" },
            "frame": "station-local-tp",
            "vertical_datum": "TP",
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": 0.0 },
            "floors": [
                { "level_id": b2.0, "ordinal": -2, "short_name": "B2F", "z_m": b2.1, "glb_path": "3d/b2f.glb" },
                { "level_id": b1.0, "ordinal": -1, "short_name": "B1F", "z_m": b1.1, "glb_path": "3d/b1f.glb" },
                { "level_id": f1.0, "ordinal": 0,  "short_name": "1F",  "z_m": f1.1, "glb_path": "3d/1f.glb" }
            ],
            "entries": {
                "network_graph": "network/graph.json",
                "poi_index": "network/poi_index.json",
                "connector_views": CONNECTOR_VIEWS_ENTRY
            }
        }),
        graph: g.graph("1.4"),
        pois: json!({ "schema_version": "1.4", "pois": [] }),
        blobs: vec![("3d/b2f.glb".to_owned(), slab_glb(-9.0)), ("3d/b1f.glb".to_owned(), slab_glb(-4.5)), ("3d/1f.glb".to_owned(), slab_glb(0.0))],
        texts: vec![(CONNECTOR_VIEWS_ENTRY.to_owned(), serde_json::to_vec(&cv).unwrap())],
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    };
    let pkg = Arc::new(LoadedPackage::from_vec(fixture.build(), &OpenOptions::default()).expect("pkg"));
    let assets = Arc::new(SceneAssets::from_package(&pkg, &SceneOptions::default()).expect("assets"));
    let scene = Scene::new(assets, 1280, 800);

    let guided = route_between(&pkg, 10, 30);
    assert_eq!(guided.transitions.len(), 2);
    let plan0 = scene.plan_transition(&pkg, &guided, 0).expect("plan0");
    let plan1 = scene.plan_transition(&pkg, &guided, 1).expect("plan1");
    assert_eq!(plan0.key.asset_id, "esc:prev");
    assert_eq!(plan1.key.asset_id, "stair:next");
}

#[test]
fn stage0_circulation_3d_ready_tracks_legacy_glb_and_empty_spec() {
    // Legacy v1.1 package with `circulation_glb` (no `circulation_spec`): Stage 0 must report
    // `circulation_3d_ready == false` until `apply_circulation_3d` runs.
    let mut legacy_opts = StationOptions::v1_2();
    legacy_opts.v1_2 = false;
    let legacy_pkg = Arc::new(LoadedPackage::from_vec(synthetic_station(&legacy_opts).build(), &OpenOptions::default()).expect("legacy pkg"));
    let (mut assets_legacy, _store, _active) = SceneAssets::stage0_from_package(&legacy_pkg, None, &SceneOptions::default()).expect("stage0 legacy");
    assert!(!assets_legacy.circulation_3d_ready, "pending legacy circulation_glb must not be ready in Stage 0");

    let decoded = SceneAssets::decode_circulation_3d(&legacy_pkg, &assets_legacy.floors, assets_legacy.circulation_spec.as_ref(), &Palette::STA_NAVI)
        .expect("decode circ")
        .expect("has circ");
    assets_legacy.apply_circulation_3d(decoded);
    assert!(assets_legacy.circulation_3d_ready, "ready after apply_circulation_3d");

    // Empty `circulation_spec.json` produces 0 chunks, yet `apply_circulation_3d` must flip `circulation_3d_ready` to `true`.
    let b1 = ("level-b1f", -4.5);
    let f1 = ("level-1f", 0.0);
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, b1, "landing");
    g.node(2, 5.0, 0.0, f1, "landing");
    g.edge(1, 2, json!({ "connector": "stairs", "key": "ek-1", "step_free": false }));
    let empty_spec = json!({
        "schema_version": 1,
        "coordinate_frame": "local_z_up_m",
        "stairs": [],
        "escalators": [],
        "elevators": [],
        "ramps": []
    });
    let fixture = Fixture {
        manifest: json!({
            "schema_version": "1.2",
            "station_id": "test-empty-circ",
            "name": { "ja": "空", "en": "Empty" },
            "frame": "station-local-tp",
            "vertical_datum": "TP",
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": 0.0 },
            "floors": [
                { "level_id": b1.0, "ordinal": -1, "short_name": "B1F", "z_m": b1.1, "glb_path": "3d/b1f.glb" },
                { "level_id": f1.0, "ordinal": 0,  "short_name": "1F",  "z_m": f1.1, "glb_path": "3d/1f.glb" }
            ],
            "entries": {
                "network_graph": "network/graph.json",
                "poi_index": "network/poi_index.json",
                "circulation_spec": "3d/circulation_spec.json"
            }
        }),
        graph: g.graph("1.2"),
        pois: json!({ "schema_version": "1.2", "pois": [] }),
        blobs: vec![("3d/b1f.glb".to_owned(), slab_glb(-4.5)), ("3d/1f.glb".to_owned(), slab_glb(0.0))],
        texts: vec![("3d/circulation_spec.json".to_owned(), serde_json::to_vec(&empty_spec).unwrap())],
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    };
    let empty_pkg = Arc::new(LoadedPackage::from_vec(fixture.build(), &OpenOptions::default()).expect("empty spec pkg"));
    let (mut assets_empty, _store, _active) = SceneAssets::stage0_from_package(&empty_pkg, None, &SceneOptions::default()).expect("stage0 empty");
    assert!(!assets_empty.circulation_3d_ready);
    let dec_empty = SceneAssets::decode_circulation_3d(&empty_pkg, &assets_empty.floors, assets_empty.circulation_spec.as_ref(), &Palette::STA_NAVI)
        .expect("decode empty")
        .expect("has empty spec");
    assert!(dec_empty.chunks.is_empty());
    assets_empty.apply_circulation_3d(dec_empty);
    assert!(assets_empty.circulation_3d_ready, "empty spec is ready after apply_circulation_3d even with 0 chunks");
}
