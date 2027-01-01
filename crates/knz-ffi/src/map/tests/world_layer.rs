use super::*;
use knz_core::world::{PointE7, WorldIndex};
use knz_render::FrameStats;

fn draw(map: &mut Map) -> (Vec<u8>, FrameStats) {
    map.render_frame(0.);
    map.snapshot_world();
    let gpu = map.gpu.as_ref().unwrap();
    let renderer = map.renderer.as_mut().unwrap();
    let target = Offscreen::new(gpu, W, H, RGBA, renderer.options().sample_count);
    gpu.validated(|| render_to_rgba(gpu, renderer, &map.frame, &target)).unwrap().unwrap()
}

#[test]
fn world_commands_tap_and_journey_guard() {
    let (mut map, a, b) = world();
    let call = |m: &mut Map, method: &str, payload: serde_json::Value| -> serde_json::Value {
        serde_json::from_str(&m.call(method, payload.to_string().as_bytes()).unwrap()).unwrap()
    };
    let aid = &a.core().manifest().station_id;
    let bid = &b.core().manifest().station_id;
    map.set_viewport(Viewport::new(1200, 800)).unwrap();
    map.render_frame(0.);
    let hits = call(&mut map, "world.search", json!({"query":"Demo B"}));
    assert_eq!(hits["results"][0]["station_id"], *bid);
    let badges = call(&mut map, "world.labels", json!({}));
    assert!(!badges["labels"].as_array().unwrap().is_empty());
    let point = map.world.as_ref().unwrap().origin.project_f64(b.core().manifest().anchor);
    let p = map.scene.camera().snapshot(1.).project(knz_scene::math::Vec3::from_enu(point.map(|v| v as f32)));
    let tap = call(&mut map, "world.pick", json!({"x_pt":p.x,"y_pt":p.y}));
    assert_eq!(tap["station_id"], *bid);
    let request = map.world_state()["request"].clone();
    assert_eq!(request["phase"], "fetching");
    let failed = call(&mut map, "world.failed", json!({"epoch":request["epoch"]}));
    assert_eq!(failed["accepted"], true);
    assert_eq!(map.world_state()["retry_station_id"], *bid);
    assert_eq!(call(&mut map, "world.retry", json!({}))["accepted"], true);
    assert_eq!(call(&mut map, "world.fetched", json!({"epoch":request["epoch"]}))["accepted"], false);
    map.mount(&a, None).unwrap();
    call(&mut map, "world.set_journey", json!({"station_id":aid,"companion_id":bid}));
    call(&mut map, "world.fly_to", json!({"station_id":bid}));
    for _ in 0..150 {
        map.render_frame(0.033);
    }
    let state = call(&mut map, "world.state", json!({}));
    assert_eq!(state["confirm_station_id"], *bid);
    assert_eq!(state["sessions"], json!([aid, bid]));
    assert!(state["station_id"].is_null());
    assert_eq!(map.mount(&b, None).unwrap_err().code, "confirmation_required");
    let confirmed = call(&mut map, "world.set_journey", json!({}));
    assert_eq!(confirmed["request"]["station_id"], *bid);
    assert_eq!(confirmed["request"]["phase"], "fetching");
}

#[test]
fn line_flight_fits_and_highlights_without_a_station() {
    let (mut map, a, _) = world();
    map.set_viewport(Viewport::new(400, 800)).unwrap();
    map.mount(&a, None).unwrap();
    assert!(map.call("world.fly_to", br#"{"line_id":"missing"}"#).is_err());
    assert!(map.call("world.fly_to", br#"{"line_id":"synthetic-demo","station_id":"synthetic-transit-a"}"#).is_err());
    map.call("world.fly_to", br#"{"line_id":"synthetic-demo"}"#).unwrap();
    for _ in 0..150 {
        map.render_frame(0.033);
    }
    let state = map.world_state();
    assert!(state["station_id"].is_null() && state["request"].is_null() && state["target"].is_null());
    let world = map.world.as_ref().unwrap();
    assert_eq!(world.visible_lines().count(), 1);
    let line = world.visible_lines().next().unwrap();
    assert_eq!(line.line_id, "synthetic-demo");
    for &point in line.path_e7.iter().flatten() {
        let p = map.scene.camera().snapshot(1.).project(knz_scene::math::Vec3::from_enu(world.origin.project(point, 0.)));
        assert!((0.0..400.).contains(&p.x) && (0.0..800.).contains(&p.y));
    }
}

#[test]
fn phone_route_framing_does_not_evict_the_station() {
    let (mut map, _, b) = world();
    let mut session = Session::new(&b);
    map.mount(&b, Some(session.bridge())).unwrap();
    session.call("route.plan", br#"{"from":{"node_id":100},"to":{"poi_id":"poi-cafe"},"profile":"fastest","now_unix_ms":1000,"guidance":true}"#).unwrap();
    for (width, height) in [(375, 812), (390, 700), (390, 664), (375, 667)] {
        // The sheet leaves just 8 pt after the route margins.
        map.set_viewport(Viewport::new(width, height).with_padding_pt(72., 68., height as f32 - 224., 0.)).unwrap();
        for mode in ["plan_2d", "oblique_3d"] {
            map.call("map.set_mode", json!({"mode":mode}).to_string().as_bytes()).unwrap();
            for (method, payload) in [("map.frame_station", ""), ("map.frame_route", ""), ("map.show_route_floor", r#"{"leg_index":0}"#)] {
                map.call(method, payload.as_bytes()).unwrap();
                let span = map.camera_span_m();
                assert!(span < 900., "{width}x{height} {mode} {method}: {span}");
                for _ in 0..35 {
                    map.render_frame(0.033);
                    assert!(map.package.is_some() && !map.world.as_ref().unwrap().should_unmount());
                }
                assert!(map.scene.route().is_some());
            }
        }
    }
}

#[test]
fn far_station_is_exact() {
    let _serial = serial();
    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let files = knz_scene::testkit::synthetic_world();
    let mut index = WorldIndex::from_json_bytes(&files["world-index.v1.json"]).unwrap();
    let (_, a, _) = world();
    for s in &mut index.stations[1..] {
        s.center_e7 = PointE7(index_longitude(&a) + 8_300_000, 300_000_000);
    }
    let mut map = Map::world(Arc::new(index));
    let mut sdk = Map::new(&a, None).unwrap();
    let anchor = a.core().manifest().anchor;
    let [x, _, _] = map.world.as_ref().unwrap().origin.project_f64(anchor);
    assert!((x.abs() - 40000.).abs() < 1000., "{x}");
    map.mount(&a, None).unwrap();
    for m in [&mut map, &mut sdk] {
        m.set_viewport(Viewport::new(W, H)).unwrap();
        m.gpu = Some(device.clone());
        m.build_renderer(RGBA).unwrap();
        finish_and_settle(m);
    }
    for mode in ["plan_2d", "oblique_3d"] {
        for scheme in ["light", "dark"] {
            for m in [&mut map, &mut sdk] {
                m.call("map.set_mode", json!({"mode":mode}).to_string().as_bytes()).unwrap();
                m.call("map.set_theme", json!({"scheme":scheme}).to_string().as_bytes()).unwrap();
                m.scene.frame_station();
                m.scene.settle();
            }
            let (actual, stats) = draw(&mut map);
            assert!(stats.triangles > 0);
            assert!(actual == draw(&mut sdk).0, "{mode} {scheme}");
        }
    }
}

fn index_longitude(a: &Package) -> i32 {
    (a.core().manifest().anchor.lon * 1e7).round() as i32
}

#[test]
fn world_gpu_levels_and_flight() {
    let _serial = serial();
    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let files = knz_scene::testkit::synthetic_world();
    let (mut map, a, b) = world();
    map.set_viewport(Viewport::new(W, H)).unwrap();
    map.gpu = Some(device.clone());
    map.build_renderer(RGBA).unwrap();
    map.world_base(&files["world-base.v1.json"]).unwrap();
    let mut images = Vec::new();
    for span in [8200., 2800.] {
        map.scene.camera_mut().fly_to(None, None, None, Some(span), None, Some(0.));
        map.scene.settle();
        map.render_frame(0.);
        if span < 5000. {
            for x in 30037..=30040 {
                for y in 13518..=13520 {
                    map.world_tile(x, y, &files[&format!("tiles/15/{x}/{y}.glb")]).unwrap();
                }
            }
        }
        for scheme in ["light", "dark"] {
            map.call("map.set_theme", json!({"scheme":scheme}).to_string().as_bytes()).unwrap();
            let (pixels, stats) = draw(&mut map);
            eprintln!("world {span} m {scheme}: {stats:?}");
            assert!(stats.draw_calls <= 60 && stats.triangles <= 400000);
            if span < 5000. {
                assert!(stats.triangles > 20000);
            }
            assert!(pixels.chunks_exact(4).filter(|p| p[..3] != pixels[..3]).count() > 1000);
            assert!(!images.contains(&pixels));
            images.push(pixels);
        }
    }
    map.mount(&a, None).unwrap();
    finish_and_settle(&mut map);
    map.call("world.fly_to", br#"{"station_id":"synthetic-transit-b"}"#).unwrap();
    let epoch = map.world_state()["request"]["epoch"].as_u64().unwrap();
    map.call("world.fetched", json!({"epoch":epoch}).to_string().as_bytes()).unwrap();
    let open = map.world_state()["request"]["epoch"].as_u64().unwrap();
    assert!(map.mount_requested(&b, None, open).unwrap().is_none());
    for _ in 0..32 {
        map.render_frame(0.033);
    }
    assert!(map.package.is_none());
    let (mid, stats) = draw(&mut map);
    assert!(stats.triangles > 1000 && stats.draw_calls <= 60);
    assert!(!images.contains(&mid));
    map.call("world.set_visible_lines", br#"{"line_ids":[]}"#).unwrap();
    assert!(draw(&mut map).0 != mid);
    assert!(map.frame.route.is_none());
    let mut mounted = false;
    for _ in 0..100 {
        map.render_frame(0.033);
        if !mounted && map.mount_requested(&b, None, open).unwrap().is_some() {
            assert!(map.world_state()["flying"].as_bool().unwrap());
            draw(&mut map);
            assert_eq!(map.frame.plan.as_ref().unwrap().alpha, 0.);
            assert!(map.frame.world.meshes.iter().any(|m| m.pass == knz_scene::world::WorldPass::Ground));
            mounted = true;
        }
    }
    assert!(mounted);
    finish_and_settle(&mut map);
    assert!(draw(&mut map).1.triangles > 0);
    assert_eq!(map.world_state()["station_id"], "synthetic-transit-b");
    assert!(map.mount_requested(&a, None, epoch).unwrap().is_none());
    // Include the world cache, not just the station pages: the two 3x3
    // neighbourhoods have different tile counts, so compare like with like.
    let mut baseline = [None; 2];
    for visit in 0..20 {
        let i = visit % 2;
        map.mount([&a, &b][i], None).unwrap();
        finish_and_settle(&mut map);
        draw(&mut map);
        assert!(map.unmount());
        draw(&mut map);
        let hub = device.instance.generate_report().unwrap().hub;
        let live = (hub.buffers.num_kept_from_user, hub.textures.num_kept_from_user);
        assert_eq!(*baseline[i].get_or_insert(live), live, "world cache after visit {visit}");
    }
    eprintln!("live world (buffers, textures) across 20 visits: {baseline:?}");
    map.gesture(160., 100., 0., 0., 0.01, 0., 0.);
    map.render_frame(0.016);
    assert!(map.package.is_none());
    assert_eq!(map.world_state()["level"], 0);
    map.call("map.set_reduced_motion", br#"{"reduced":true}"#).unwrap();
    map.call("world.fly_to", br#"{"station_id":"synthetic-transit-a"}"#).unwrap();
    for _ in 0..4 {
        map.render_frame(0.025);
    }
    let (fade, _) = draw(&mut map);
    assert!(fade.chunks_exact(4).all(|pixel| pixel == &fade[..4]), "fade hides the jump");
    for _ in 0..4 {
        map.render_frame(0.025);
    }
    assert!(draw(&mut map).0 != fade);
}
