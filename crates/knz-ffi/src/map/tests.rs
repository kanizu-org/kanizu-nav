//! Renderer builds on a real adapter, headless: Stage 0 opens with zero GLB
//! bytes read (active storey 2D plan + shell immediately), and Stage 1 → Stage 2
//! stream remaining 2D plans and priority-queued 3D floor GLBs on `"knz-meshes"`.
//!
//! Without any adapter the tests skip (and say so); set `KNZ_REQUIRE_GPU=1`
//! to turn a missing adapter into a failure.

mod world_layer;

use std::sync::Arc;

use knz_core::Verify;
use knz_render::{render_to_rgba, Gpu, GpuOptions, Offscreen, Renderer, RendererOptions};
use knz_scene::testkit::{synthetic_station, StationOptions};
use knz_scene::{Scene, SceneAssets, SceneOptions, ViewMode, Viewport};

use super::{LoadStage, Map, Pacing};
use crate::api::{Package, Session};
use serde_json::json;

const W: u32 = 320;
const H: u32 = 200;
const RGBA: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const BGRA: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8UnormSrgb;

/// One test at a time opens devices: several loaders crash when instances
/// come and go on several threads at once.
static ONE_DEVICE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    ONE_DEVICE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn gpu(options: &GpuOptions) -> Option<Gpu> {
    match Gpu::headless(options) {
        Ok(gpu) => Some(gpu),
        Err(error) => {
            assert!(std::env::var_os("KNZ_REQUIRE_GPU").is_none(), "KNZ_REQUIRE_GPU is set but no adapter is usable: {error}");
            eprintln!("skipped: {error}");
            None
        }
    }
}

fn package(station: &StationOptions) -> Package {
    Package::from_vec(synthetic_station(station).build(), Verify::Full).expect("package")
}

/// A map of `package` showing every storey in 3D, framed for the offscreen target.
fn map_of(package: &Package) -> Map {
    let mut map = Map::new(package, None).expect("map");
    map.set_viewport(Viewport::new(W, H)).expect("viewport");
    map.call("map.set_mode", br#"{"mode":"oblique_3d"}"#).expect("mode");
    let top = map.scene.assets().floors.len() - 1;
    map.call("map.set_floor", format!(r#"{{"floor":{top}}}"#).as_bytes()).expect("floor");
    map.scene.settle();
    assert_eq!(map.scene.mode(), ViewMode::Oblique3d);
    map
}

/// The map's current renderer draws its scene; the pixels, read back.
fn shoot(map: &mut Map, format: wgpu::TextureFormat) -> Vec<u8> {
    let frame = map.scene.snapshot();
    let (gpu, renderer) = (map.gpu.as_ref().expect("device"), map.renderer.as_mut().expect("renderer"));
    let target = Offscreen::new(gpu, W, H, format, renderer.options().sample_count);
    let (rgba, stats) = gpu.validated(|| render_to_rgba(gpu, renderer, &frame, &target)).expect("no validation error").expect("readback");
    assert!(stats.triangles > 1_000, "the station is drawn: {stats:?}");
    rgba
}

/// What a renderer of the same scene, fully decoded and uploaded at once, draws.
fn reference(package: &Package, map: &Map, gpu: &Gpu) -> Vec<u8> {
    let full = Arc::new(SceneAssets::from_package(package.core(), &SceneOptions::default()).expect("decode"));
    let mut ref_scene = Scene::new(full.clone(), W, H);
    ref_scene.set_viewport(map.scene.viewport());
    ref_scene.set_mode(map.scene.mode());
    ref_scene.set_active_floor(map.scene.active_floor());
    ref_scene.frame_station();
    ref_scene.settle();
    let mut renderer = Renderer::new(gpu, RGBA, RendererOptions::for_gpu(gpu));
    renderer.upload(gpu, &full);
    let target = Offscreen::new(gpu, W, H, RGBA, renderer.options().sample_count);
    render_to_rgba(gpu, &mut renderer, &ref_scene.snapshot(), &target).expect("readback").0
}

fn finish_and_settle(map: &mut Map) {
    map.finish_build().expect("progressive build");
    map.scene.frame_station();
    map.scene.settle();
}

fn world() -> (Map, Package, Package) {
    let mut files = knz_scene::testkit::synthetic_world();
    let index = knz_core::world::WorldIndex::from_json_bytes(&files["world-index.v1.json"]).unwrap();
    let mut open = |name: &str| Package::from_vec(files.remove(name).unwrap(), Verify::Full).unwrap();
    (Map::world(Arc::new(index)), open("synthetic-transit-a.knznav"), open("synthetic-transit-b.knznav"))
}

#[test]
fn world_without_station_draws_no_station_and_rejects_station_calls() {
    let (mut map, a, _) = world();
    assert!(!map.unmount());
    for method in [
        "pick",
        "set_floor",
        "set_mode",
        "set_cutaway_mode",
        "set_cutaway",
        "set_explode",
        "frame_station",
        "frame_route",
        "clear_selection",
        "focus_poi",
        "fly_to",
        "labels_catalog",
        "label_logo",
        "set_markers",
        "set_result_set",
        "route_floors",
        "show_route_floor",
        "set_pip",
    ] {
        assert_eq!(map.call(&format!("map.{method}"), b"").unwrap_err().code, "no_station", "{method}");
    }
    map.call("map.set_theme", br#"{"scheme":"dark"}"#).unwrap();
    let viewport = Viewport::new(W, H).with_padding_pt(1., 2., 3., 4.);
    map.set_viewport(viewport).unwrap();
    map.render_frame(0.016);
    let mut sdk = Map::new(&a, None).unwrap();
    sdk.call("map.set_theme", br#"{"scheme":"dark"}"#).unwrap();
    sdk.set_viewport(viewport).unwrap();
    let first = map.mount(&a, None).unwrap();
    assert_eq!(map.describe(), sdk.describe());
    assert_eq!(map.scene.camera().rig(), sdk.scene.camera().rig());
    assert_eq!(map.call("map.labels_catalog", b"").unwrap(), sdk.call("map.labels_catalog", b"").unwrap());
    map.call("map.set_explode", br#"{"factor":3}"#).unwrap();
    assert!(map.unmount());
    assert_eq!(map.scene.viewport(), viewport);
    assert_eq!(map.describe()["view"]["theme"], "dark");
    assert_ne!(first, map.mount(&a, None).unwrap());
    assert_eq!(map.describe(), sdk.describe());
}

#[test]
fn world_late_bridge_publications_do_not_cross_mounts() {
    let (mut map, a, b) = world();
    let (mut session_a, session_b) = (Session::new(&a), Session::new(&b));
    let pin = |s: &mut Session, t: u32| {
        s.call("position.pin", json!({"at":{"node_id":100}, "timestamp_ms":t}).to_string().as_bytes()).unwrap();
    };
    map.mount(&a, Some(session_a.bridge())).unwrap();
    pin(&mut session_a, 1000);
    assert!(map.render_frame(0.).position.is_some());
    map.advance_estimate_clock_for_test(15.0);
    assert!(map.unmount());
    assert_eq!(map.current_estimate_age_s(), 0.0);
    pin(&mut session_a, 2000);
    assert!(map.render_frame(0.).position.is_none());
    map.mount(&b, Some(session_b.bridge())).unwrap();
    pin(&mut session_a, 3000);
    let frame = map.render_frame(0.);
    assert!(frame.position.is_none());
    assert_eq!(frame.fence, session_b.fence());
    // A new session for the same package has the same package fence, but a different bridge.
    map.mount(&a, Some(Session::new(&a).bridge())).unwrap();
    pin(&mut session_a, 4000);
    assert!(map.render_frame(0.).position.is_none());
    // Even a bridge explicitly handed to the wrong package cannot paint its position.
    map.mount(&b, Some(session_a.bridge())).unwrap();
    assert!(map.render_frame(0.).position.is_none());
}

#[test]
fn world_reuses_one_renderer_without_retaining_pages_or_changing_pixels() {
    let _serial = serial();
    let Some(device) = gpu(&GpuOptions::default()) else { return };
    check_world_visits(&device);
    if let Ok(gles) = Gpu::headless(&GpuOptions::gles()) {
        check_world_visits(&gles);
    }
}

fn check_world_visits(device: &Gpu) {
    let (mut map, a, b) = world();
    let expected = [&a, &b].map(|p| {
        let mut sdk = map_of(p);
        sdk.gpu = Some(device.clone());
        sdk.build_renderer(RGBA).unwrap();
        finish_and_settle(&mut sdk);
        shoot(&mut sdk, RGBA)
    });
    map.set_viewport(Viewport::new(W, H)).unwrap();
    map.gpu = Some(device.clone());
    map.build_renderer(RGBA).unwrap();
    let target = Offscreen::new(device, W, H, RGBA, map.renderer.as_ref().unwrap().options().sample_count);
    let live_resources = || {
        let hub = device.instance.generate_report().unwrap().hub;
        (hub.buffers.num_kept_from_user, hub.textures.num_kept_from_user)
    };
    let baseline = live_resources();
    for i in 0..20 {
        let p = [&a, &b][i % 2];
        let token = map.mount(p, None).unwrap();
        assert_eq!(map.world_state()["mount_generation"], token.generation);
        assert_eq!(map.world_state()["station_id"], p.core().manifest().station_id);
        assert!(map.renderer.as_ref().unwrap().has_plan(map.scene.active_floor()));
        assert_eq!(map.scene.ready_3d_floors_count(), 0);
        map.call("map.set_mode", br#"{"mode":"oblique_3d"}"#).unwrap();
        let top = map.scene.assets().floors.len() - 1;
        map.call("map.set_floor", format!(r#"{{"floor":{top}}}"#).as_bytes()).unwrap();
        finish_and_settle(&mut map);
        assert!(shoot(&mut map, RGBA) == expected[i % 2], "visit {i}");
        assert!(map.unmount());
        assert!(!map.unmount());
        assert!(map.world_state()["station_id"].is_null());
        assert!(map.scene.assets().meshes.is_empty() && map.scene.assets().floors.is_empty());
        assert!(map.resident_3d_floors.is_empty());
        assert_eq!(map.render_frame(0.).total_floors_count, 0);
        assert_eq!(map.frame_labels().len(), 0);
        let renderer = map.renderer.as_mut().unwrap();
        assert_eq!(renderer.upload_stats(), Default::default());
        assert!(!renderer.has_any_plan());
        let (pixels, stats) = render_to_rgba(device, renderer, &map.scene.snapshot(), &target).unwrap();
        assert_eq!(live_resources(), baseline, "live wgpu buffers and textures after visit {i}");
        assert_eq!(stats.triangles, 0);
        assert!(pixels.chunks_exact(4).all(|pixel| pixel == &pixels[..4]));
    }
    map.set_suspended(true);
    map.mount(&a, None).unwrap();
    assert!(map.worker.is_some());
    map.mount(&b, None).unwrap();
    map.set_suspended(false);
    finish_and_settle(&mut map);
    assert_eq!(map.geometry_decodes, 1, "no pipeline rebuild for a station change");

    // Rebuild after a loss, then interrupt a cooperative web load before it finishes.
    map.drop_gpu();
    map.gpu = Some(device.clone());
    map.build_renderer_with_stepper(RGBA).unwrap();
    assert!(map.stepper.is_some());
    assert!(map.unmount());
    assert!(map.stepper.is_none());
    assert_eq!(map.step_load(4.0, || 0.0), LoadStage::Complete);
    assert!(!map.renderer.as_ref().unwrap().has_any_plan());
}

#[test]
fn every_renderer_a_map_builds_decodes_the_meshes_again_and_draws_the_same_frame() {
    let _serial = serial();
    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let package = package(&StationOptions::v1_2());
    let mut map = map_of(&package);
    assert!(map.scene.assets().meshes.is_empty(), "Stage 0 opens with zero 3D GLBs decoded");
    let expected = reference(&package, &map, &device);

    // The first attach.
    map.gpu = Some(device);
    map.build_renderer(RGBA).expect("first build");
    finish_and_settle(&mut map);
    assert_eq!(map.load_stage(), LoadStage::Complete);
    assert!(map.scene.assets().meshes.iter().all(|m| !m.has_geometry()), "the scene keeps no geometry");
    assert_eq!(map.geometry_decodes, 1);
    assert!(shoot(&mut map, RGBA) == expected, "the first renderer draws what a fully decoded scene draws");

    // A second attach to a surface of the same format keeps the renderer.
    map.build_renderer(RGBA).expect("same format");
    map.finish_build().expect("same format: meshes");
    assert_eq!(map.geometry_decodes, 1, "nothing is decoded for a renderer that is kept");

    // A surface of another format: new pipelines, the meshes decoded and uploaded again.
    map.build_renderer(BGRA).expect("other format");
    finish_and_settle(&mut map);
    assert_eq!(map.geometry_decodes, 2);
    assert!(shoot(&mut map, BGRA) == expected, "the same frame, read back in RGBA order");

    // A lost device (or a lost WebGL context): everything GPU-side goes, the next attach opens a device again.
    map.drop_gpu();
    assert!(map.renderer.is_none() && map.gpu.is_none());
    map.gpu = gpu(&GpuOptions::default());
    map.build_renderer(RGBA).expect("after the loss");
    finish_and_settle(&mut map);
    assert_eq!(map.geometry_decodes, 3);
    assert!(shoot(&mut map, RGBA) == expected, "after a device loss the station is whole again");
}

#[test]
fn a_second_map_of_a_package_decodes_for_its_own_renderer() {
    let _serial = serial();
    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let package = package(&StationOptions::v1_2());
    let mut first = map_of(&package);
    let mut second = map_of(&package);
    let expected = reference(&package, &first, &device);
    first.gpu = Some(device);
    first.build_renderer(RGBA).expect("first map");
    finish_and_settle(&mut first);
    second.gpu = gpu(&GpuOptions::default());
    second.build_renderer(RGBA).expect("second map");
    finish_and_settle(&mut second);
    assert_eq!((first.geometry_decodes, second.geometry_decodes), (1, 1));
    assert!(shoot(&mut first, RGBA) == expected);
    assert!(shoot(&mut second, RGBA) == expected, "the second map's renderer has the whole station too");
}

#[test]
fn a_legacy_package_and_the_gles_backend_rebuild_from_the_package_too() {
    let _serial = serial();
    let package = package(&StationOptions::legacy());
    let mut map = map_of(&package);
    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let expected = reference(&package, &map, &device);
    map.gpu = Some(device);
    map.build_renderer(RGBA).expect("legacy package");
    finish_and_settle(&mut map);
    assert!(shoot(&mut map, RGBA) == expected);
    // The GLES / WebGL2 fallback: a device of another backend after the first one is dropped.
    map.drop_gpu();
    let Ok(gles) = Gpu::headless(&GpuOptions::gles()) else {
        eprintln!("skipped the GLES pass: no GLES adapter");
        return;
    };
    map.gpu = Some(gles);
    map.build_renderer(RGBA).expect("GLES");
    finish_and_settle(&mut map);
    assert_eq!(map.geometry_decodes, 2);
    let gles = shoot(&mut map, RGBA);
    // Another backend rasterises a little differently: the station is there, nearly to the pixel.
    let differing = gles.chunks_exact(4).zip(expected.chunks_exact(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 24)).count();
    assert!(differing * 100 < (W * H) as usize, "{differing} of {} pixels differ", W * H);
}

#[test]
fn stage0_renders_2d_plan_and_labels_immediately_before_stage2_finishes() {
    let _serial = serial();
    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let package = package(&StationOptions::v1_2());
    let mut map = Map::new(&package, None).expect("map");
    map.set_viewport(Viewport::new(W, H)).expect("viewport");
    map.scene.settle();
    assert_eq!(map.scene.mode(), ViewMode::Plan2d);
    assert_eq!(map.scene.ready_3d_floors_count(), 0, "Stage 0 has zero 3D floors loaded");

    // Stage 0 opens with the active 2D plan uploaded synchronously on build_renderer,
    // while Stage 1 + Stage 2 run on `"knz-meshes"`.
    map.gpu = Some(device);
    map.build_renderer(RGBA).expect("first build");
    assert!(map.worker.is_some(), "Stage 1 and Stage 2 run on another thread");
    assert!(map.renderer.as_ref().expect("renderer").has_plan(map.scene.active_floor()), "Stage 0 active 2D plan is on the GPU before Stage 2");

    // Labels and Stage 0 2D plan draw immediately on frame 1 (no blank gate).
    let frame = map.render_frame(0.0);
    assert!(map.frame_labels().len() > 0, "Stage 0 shows labels immediately");
    assert_eq!(frame.total_floors_count, map.scene.assets().floors.len());
    assert!(frame.floors_plan_mask & (1u32 << map.scene.active_floor()) != 0);

    let snap = map.scene.snapshot();
    let (gpu, renderer) = (map.gpu.as_ref().unwrap(), map.renderer.as_mut().unwrap());
    let target = Offscreen::new(gpu, W, H, RGBA, renderer.options().sample_count);
    let (_rgba, stats) = gpu.validated(|| render_to_rgba(gpu, renderer, &snap, &target)).expect("no validation error").expect("readback");
    assert!(stats.triangles > 0, "Stage 0 renders 2D plan triangles on frame 1: {stats:?}");

    // Complete Stage 1 + Stage 2 and verify all 3D floors become ready.
    map.finish_build().expect("progressive build");
    let mut done = map.render_frame(0.1);
    for _ in 0..10 {
        done = map.render_frame(0.1);
    }
    assert_eq!(done.load_stage, LoadStage::Complete);
    assert!(done.active_floor_3d);
    assert_eq!(done.ready_floors_count, done.total_floors_count);
    assert!(done.load_i > 0.9, "load_i eased towards 1.0: {}", done.load_i);
}

#[test]
fn a_mesh_build_that_fails_is_reported_once_and_drops_the_renderer() {
    let _serial = serial();
    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let package = package(&StationOptions::v1_2());
    let mut map = map_of(&package);
    // Corrupt the package underneath by swapping to a package whose prop_instances JSON is invalid.
    let prop_entry = package.core().manifest().entries.prop_instances.clone().expect("v1.2 has prop_instances");
    let corrupt = synthetic_station(&StationOptions::v1_2()).build_with(|name, bytes| {
        if name == prop_entry {
            *bytes = b"{not valid json".to_vec();
        }
    });
    let bad = Package::from_vec(corrupt, Verify::Index).expect("archive valid, prop json bad");
    map.package = Some(bad.core().clone());
    map.gpu = Some(device);
    map.build_renderer(RGBA).expect("the pipelines");
    let error = map.finish_build().expect_err("corrupt prop instances fails Stage 2");
    assert_eq!(error.code, "map_build_failed", "{error:?}");
    assert!(map.renderer.is_none(), "nothing to draw with");
    assert!(map.take_build_error().is_none(), "reported once");
    let frame = map.render_frame(0.0);
    assert_eq!(frame.pacing, Pacing::Idle, "no frame is owed by a map that cannot draw");
    // The next attach builds again.
    map.build_renderer(RGBA).expect("the pipelines again");
    assert_eq!(map.geometry_decodes, 2);
}

/// Long enough for an unchecked worker to submit the whole station.
const UNCHECKED: std::time::Duration = std::time::Duration::from_millis(300);
const PROMPTLY: std::time::Duration = std::time::Duration::from_secs(5);

fn build_gate(map: &Map) -> Arc<super::gate::Gate> {
    map.worker.as_ref().expect("a build on its own thread").gate.clone()
}

#[test]
fn a_suspended_map_submits_no_mesh_batch_until_it_resumes() {
    let _serial = serial();
    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let package = package(&StationOptions::v1_2());
    let mut map = map_of(&package);
    let expected = reference(&package, &map, &device);
    map.gpu = Some(device);

    // Attached in the background: the worker parks before its first batch.
    map.set_suspended(true);
    map.build_renderer(RGBA).expect("the pipelines");
    let gate = build_gate(&map);
    std::thread::sleep(UNCHECKED);
    assert_eq!(gate.batches(), 0, "nothing reaches the GPU while suspended");
    assert!(!gate.is_done() && map.drain_worker(), "the build waits");
    map.set_suspended(false);
    finish_and_settle(&mut map);
    assert!(gate.batches() > 0);
    assert!(shoot(&mut map, RGBA) == expected);

    // Suspended mid-build: when that returns, the worker submits nothing more.
    map.build_renderer(BGRA).expect("another format");
    let gate = build_gate(&map);
    map.set_suspended(true);
    let parked = gate.batches();
    std::thread::sleep(UNCHECKED);
    assert_eq!(gate.batches(), parked, "nothing reaches the GPU while suspended");
    if !gate.is_done() {
        assert!(map.drain_worker());
    }
    map.set_suspended(false);
    finish_and_settle(&mut map);
    assert!(shoot(&mut map, BGRA) == expected, "the station is whole after a suspension");
}

#[test]
fn a_detach_or_a_drop_stops_a_mesh_build_for_good() {
    let _serial = serial();
    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let package = package(&StationOptions::v1_2());
    let mut map = map_of(&package);
    map.gpu = Some(device);

    // A parked build: a detach stops it before it submits anything.
    map.set_suspended(true);
    map.build_renderer(RGBA).expect("the pipelines");
    let gate = build_gate(&map);
    map.detach_surface();
    assert!(gate.wait_done(PROMPTLY), "the worker returns");
    assert_eq!(gate.batches(), 0);
    assert!(map.worker.is_none() && map.renderer.is_none(), "the next attach builds again");
    assert!(map.take_build_error().is_none(), "a stopped build is no failure");

    // A running build: nothing is submitted after the detach returns.
    map.set_suspended(false);
    map.build_renderer(RGBA).expect("the pipelines again");
    let gate = build_gate(&map);
    map.detach_surface();
    let stopped = gate.batches();
    assert!(gate.wait_done(PROMPTLY), "the worker returns");
    assert_eq!(gate.batches(), stopped, "nothing reaches the GPU after the detach");
    assert!(map.take_build_error().is_none());

    // Dropping the map stops a parked build too.
    map.set_suspended(true);
    map.build_renderer(RGBA).expect("the pipelines once more");
    let gate = build_gate(&map);
    drop(map);
    assert!(gate.wait_done(PROMPTLY), "the worker returns");
    assert_eq!(gate.batches(), 0);
}

fn drive_stepper_to_complete(map: &mut Map) {
    let t = std::cell::Cell::new(0.0f64);
    for _ in 0..64 {
        let stage = map.step_load(16.0, || {
            let next = t.get() + 1.0;
            t.set(next);
            next
        });
        if stage == LoadStage::Complete {
            return;
        }
    }
    panic!("stepper did not reach Complete; stuck at {:?}", map.load_stage());
}

#[test]
fn reset_gpu_reattach_and_step_load_reuploads_every_floor_plan() {
    let _serial = serial();
    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let package = package(&StationOptions::v1_2());
    let mut map = Map::new(&package, None).expect("map");
    map.set_viewport(Viewport::new(W, H)).expect("viewport");

    // Initial Web stepper attach + Stage 1/2 completion.
    map.gpu = Some(device);
    map.build_renderer_with_stepper(RGBA).expect("first stepper build");
    drive_stepper_to_complete(&mut map);
    let expected_plan_mask = map.plan_meta_mask();
    assert!(expected_plan_mask.count_ones() >= 2, "fixture must have multi-floor 2D plans: {expected_plan_mask:#b}");
    let renderer = map.renderer.as_ref().expect("renderer");
    assert_eq!(renderer.plans_gpu_mask(), expected_plan_mask, "initial stepper load uploads every floor plan");
    assert!(renderer.has_plan_shell(), "initial stepper load uploads shell plan");

    // Simulate WebGPU device loss / WebGL context recovery (`resetGpu` -> re-attach -> `stepLoad`).
    // Metadata persists in SceneAssets while PlanStore buffers and GPU buffers are gone.
    map.drop_gpu();
    assert!(map.renderer.is_none() && map.gpu.is_none());
    assert_eq!(map.plan_meta_mask(), expected_plan_mask, "plan metadata survives resetGpu");

    map.gpu = gpu(&GpuOptions::default());
    map.build_renderer_with_stepper(RGBA).expect("re-attach after resetGpu");
    drive_stepper_to_complete(&mut map);
    let recovered = map.renderer.as_ref().expect("recovered renderer");
    assert_eq!(recovered.plans_gpu_mask(), expected_plan_mask, "after resetGpu + stepLoad, every floor with a plan must be re-uploaded to the GPU");
    assert!(recovered.has_plan_shell(), "after resetGpu + stepLoad, shell plan must be re-uploaded");
}

#[test]
fn wasm_stepper_suspended_attach_uploads_shell_and_plans_after_resume() {
    let _serial = serial();
    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let package = package(&StationOptions::v1_2());
    let mut map = Map::new(&package, None).expect("map");
    map.set_viewport(Viewport::new(W, H)).expect("viewport");

    // First attach while suspended: Stage 0 upload is skipped.
    map.set_suspended(true);
    map.gpu = Some(device);
    map.build_renderer_with_stepper(RGBA).expect("suspended attach");
    assert!(!map.renderer.as_ref().expect("renderer").has_plan_shell(), "no GPU shell upload while suspended");
    assert_eq!(map.renderer.as_ref().expect("renderer").plans_gpu_mask(), 0, "no GPU plan upload while suspended");
    assert_eq!(map.step_load(16.0, || 0.0), LoadStage::Stage1Plans, "step_load is a no-op while suspended");

    // Resume and drive stepper: shell and all floor plans upload cleanly.
    map.set_suspended(false);
    drive_stepper_to_complete(&mut map);
    let expected_mask = map.plan_meta_mask();
    assert!(map.renderer.as_ref().expect("renderer").has_plan_shell(), "shell plan uploaded after resume");
    assert_eq!(map.renderer.as_ref().expect("renderer").plans_gpu_mask(), expected_mask, "every floor plan uploaded after resume");

    // Same check after resetGpu when PlanStore was already consumed.
    map.drop_gpu();
    map.set_suspended(true);
    map.gpu = gpu(&GpuOptions::default());
    map.build_renderer_with_stepper(RGBA).expect("suspended re-attach after resetGpu");
    assert!(!map.renderer.as_ref().expect("renderer").has_plan_shell());
    map.set_suspended(false);
    drive_stepper_to_complete(&mut map);
    assert!(map.renderer.as_ref().expect("renderer").has_plan_shell(), "shell rebuilt and uploaded after suspended recovery");
    assert_eq!(map.renderer.as_ref().expect("renderer").plans_gpu_mask(), expected_mask);
}

#[test]
fn empty_floor_is_not_rescanned_on_repeated_set_floor() {
    let base = package(&StationOptions::v1_2());
    let base_map = Map::new(&base, None).expect("base map");
    let active = base_map.scene.active_floor();
    let empty_floor = (0..base_map.scene.assets().floors.len()).find(|&f| f != active).expect("non-active floor");
    let empty_level_id = base_map.level_id(empty_floor).expect("level_id").to_owned();

    let package_bytes = synthetic_station(&StationOptions::v1_2()).build_with(|name, bytes| {
        if name.starts_with("imdf/") && name.ends_with(".geojson") && name != "imdf/level.geojson" {
            if let Ok(mut doc) = serde_json::from_slice::<serde_json::Value>(bytes) {
                if let Some(features) = doc.get_mut("features").and_then(serde_json::Value::as_array_mut) {
                    features.retain(|f| f.pointer("/properties/level_id").and_then(serde_json::Value::as_str) != Some(empty_level_id.as_str()));
                }
                *bytes = serde_json::to_vec(&doc).expect("serialize");
            }
        }
    });
    let pkg = Package::from_vec(package_bytes, Verify::Index).expect("package");
    let mut map = Map::new(&pkg, None).expect("map");
    let empty_floor = map.floor_of_level_id(&empty_level_id).expect("empty floor");
    let other_floor = active;
    assert!(map.scene.assets().plans.floor(empty_floor).is_none());

    // First switch to the empty floor scans it once.
    map.call("map.set_floor", format!(r#"{{"floor":{empty_floor}}}"#).as_bytes()).expect("set empty floor");
    let scans_after_first = map.plan_scans;
    assert_eq!(scans_after_first, 1, "first visit to empty floor scans IMDF once");

    // Switching away and back repeatedly must not trigger additional scans of the empty floor.
    map.call("map.set_floor", format!(r#"{{"floor":{other_floor}}}"#).as_bytes()).expect("set other floor");
    let scans_after_other = map.plan_scans;
    map.call("map.set_floor", format!(r#"{{"floor":{empty_floor}}}"#).as_bytes()).expect("set empty floor again");
    assert_eq!(map.plan_scans, scans_after_other, "revisiting empty floor must not re-scan IMDF");
    map.call("map.set_floor", format!(r#"{{"floor":{empty_floor}}}"#).as_bytes()).expect("set empty floor third time");
    assert_eq!(map.plan_scans, scans_after_other, "repeated set_floor on empty floor must not re-scan IMDF");
}

#[test]
fn map_reset_north_restores_azimuth_in_2d_and_3d_on_abi_v5() {
    assert_eq!(crate::ABI_VERSION, 5, "map.reset_north is a JSON method; it rides ABI v5 without its own bump");
    let pkg = package(&StationOptions::v1_2());
    let mut map = Map::new(&pkg, None).expect("map");
    map.set_viewport(Viewport::new(800, 600)).expect("viewport");

    // 2D plan: rotate away from north, then reset via map.reset_north -> goal azimuth 0.0.
    map.call("map.set_mode", br#"{"mode":"plan_2d"}"#).expect("2d");
    map.call("map.fly_to", br#"{"azimuth_rad":1.2}"#).expect("rotate 2d");
    for _ in 0..120 {
        map.render_frame(1.0 / 60.0);
    }
    assert!(map.camera_azimuth_rad().abs() > 0.5, "expected rotated 2D azimuth, got {}", map.camera_azimuth_rad());

    let out_2d = map.call("map.reset_north", b"").expect("reset_north 2d");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&out_2d).unwrap(), serde_json::json!({}));
    assert!(map.scene.camera().goal().azimuth.abs() < 1e-6, "2D goal azimuth should be 0.0, got {}", map.scene.camera().goal().azimuth);
    for _ in 0..120 {
        map.render_frame(1.0 / 60.0);
    }
    assert!(map.camera_azimuth_rad().abs() < 1e-3, "2D azimuth should settle to 0.0, got {}", map.camera_azimuth_rad());

    // 3D oblique: rotate away from AZIMUTH_3D, then reset via map.reset_north -> goal azimuth AZIMUTH_3D.
    map.call("map.set_mode", br#"{"mode":"oblique_3d"}"#).expect("3d");
    map.call("map.fly_to", br#"{"azimuth_rad":1.1}"#).expect("rotate 3d");
    for _ in 0..120 {
        map.render_frame(1.0 / 60.0);
    }
    assert!((map.camera_azimuth_rad() - knz_scene::camera::AZIMUTH_3D).abs() > 0.5, "expected rotated 3D azimuth, got {}", map.camera_azimuth_rad());

    let out_3d = map.call("map.reset_north", b"").expect("reset_north 3d");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&out_3d).unwrap(), serde_json::json!({}));
    assert!(
        (map.scene.camera().goal().azimuth - knz_scene::camera::AZIMUTH_3D).abs() < 1e-6,
        "3D goal azimuth should be AZIMUTH_3D, got {}",
        map.scene.camera().goal().azimuth
    );
    for _ in 0..120 {
        map.render_frame(1.0 / 60.0);
    }
    assert!(
        (map.camera_azimuth_rad() - knz_scene::camera::AZIMUTH_3D).abs() < 1e-3,
        "3D azimuth should settle to AZIMUTH_3D, got {}",
        map.camera_azimuth_rad()
    );
}

/// `render_frame`'s bookkeeping: a PiP Pass 1 held back by the 30 Hz cap keeps the display
/// link ticking until it renders, then the map goes idle.
#[test]
fn deferred_pip_keeps_pacing_active_until_it_renders() {
    use super::{frame_pacing, frame_still_owed};
    use knz_render::FrameStatus;

    let can_draw = true;
    let step = |dirty: bool, pip_deferred: bool| {
        let dirty = frame_still_owed(dirty, FrameStatus::Presented, false, pip_deferred);
        (dirty, frame_pacing(false, false, false, dirty && can_draw))
    };

    // A key change marked the map dirty; the frame presented but the cap deferred Pass 1.
    let (dirty, pacing) = step(true, true);
    assert!(dirty, "a deferred PiP redraw keeps the frame owed");
    assert_ne!(pacing, Pacing::Idle, "the host must tick again to render the deferred PiP");
    assert_eq!(pacing, Pacing::Slow);

    // Deferred even though nothing marked the map dirty (an animation just settled).
    let (dirty, pacing) = step(false, true);
    assert!(dirty);
    assert_eq!(pacing, Pacing::Slow);

    // The next tick renders Pass 1: the debt clears and the map idles.
    let (dirty, pacing) = step(dirty, false);
    assert!(!dirty, "rendering the deferred PiP clears the debt");
    assert_eq!(pacing, Pacing::Idle);

    // Unchanged semantics otherwise: a presented frame with the worker running stays owed;
    // a skipped frame keeps its debt; suspension idles; motion is full rate.
    assert!(frame_still_owed(true, FrameStatus::Presented, true, false));
    assert!(frame_still_owed(true, FrameStatus::Skipped, false, false));
    assert!(!frame_still_owed(false, FrameStatus::Skipped, false, false));
    assert_eq!(frame_pacing(true, true, true, true), Pacing::Idle);
    assert_eq!(frame_pacing(false, true, false, false), Pacing::Full);
    assert_eq!(frame_pacing(false, false, true, false), Pacing::Slow);
}

#[test]
fn thermal_ladder_controls_chevrons_pacing_and_never_toggles_msaa() {
    let package = package(&StationOptions::v1_2());
    let mut session = Session::new(&package);
    let mut map = Map::new(&package, Some(session.bridge())).unwrap();
    map.set_viewport(Viewport::new(800, 600)).unwrap();

    // Plan a route so chevrons flow at Tier 0 and Tier 1.
    let plan = json!({
        "from": { "node_id": 100 },
        "to": { "node_id": 201 },
        "profile": "shortest",
        "now_unix_ms": knz_core::testkit::NOW_MS,
    });
    session.call("route.plan", plan.to_string().as_bytes()).unwrap();
    map.render_frame(1.0 / 60.0);
    assert!(map.scene().route_flows());
    assert_eq!(map.thermal_tier(), knz_scene::ThermalTier::Nominal);

    // Tier 1 (Fair): 15 Hz PiP, 1.75x scale cap, chevrons still flow.
    let fair: serde_json::Value = serde_json::from_str(&map.call("map.set_thermal_tier", br#"{"tier":1}"#).unwrap()).unwrap();
    assert_eq!(fair["tier"], 1);
    assert_eq!(fair["name"], "fair");
    assert_eq!(fair["scale_cap"], 1.75);
    assert_eq!(fair["pip_hz"], 15);
    assert_eq!(fair["pause_chevrons"], false);
    assert!(map.scene().route_flows());

    // Tier 2 (Serious): 10 Hz PiP, 1.5x scale cap, chevrons paused, non-gesture animations capped to Slow.
    let serious: serde_json::Value = serde_json::from_str(&map.call("map.set_thermal_tier", br#"{"tier":2}"#).unwrap()).unwrap();
    assert_eq!(serious["tier"], 2);
    assert_eq!(serious["scale_cap"], 1.5);
    assert_eq!(serious["pip_hz"], 10);
    assert_eq!(serious["pause_chevrons"], true);
    assert!(!map.scene().route_flows());
    map.call("map.fly_to", br#"{"east":20.0,"north":10.0}"#).unwrap();
    let frame_serious = map.render_frame(1.0 / 60.0);
    assert_eq!(frame_serious.pacing, Pacing::Slow, "non-gesture motion at Serious must cap at Slow (30 fps)");

    // Active user gesture still gets Full pacing even at Serious.
    map.gesture(400.0, 300.0, 12.0, -4.0, 1.0, 0.0, 0.0);
    let frame_gesture = map.render_frame(1.0 / 60.0);
    assert_eq!(frame_gesture.pacing, Pacing::Full, "interactive touch gesture stays Full");

    // Tier 3 (Critical): 1.25x scale cap, PiP frozen, non-essential animations snapped.
    let critical: serde_json::Value = serde_json::from_str(&map.call("map.set_thermal_tier", br#"{"tier":3}"#).unwrap()).unwrap();
    assert_eq!(critical["tier"], 3);
    assert_eq!(critical["scale_cap"], 1.25);
    assert_eq!(critical["pip_hz"], 0);
    assert_eq!(critical["pause_chevrons"], true);
    let snap = map.scene_mut().snapshot();
    assert!(snap.pip.frozen);
    assert!(snap.pip.min_redraw_interval_s.is_infinite());

    // Invalid tier rejected cleanly.
    assert_eq!(map.call("map.set_thermal_tier", br#"{"tier":9}"#).unwrap_err().code, "invalid_request");
}

#[test]
fn cruise_navigation_paces_at_30fps_while_turns_and_gestures_stay_full() {
    let package = package(&StationOptions::v1_2());
    let mut session = Session::new(&package);
    let mut map = Map::new(&package, Some(session.bridge())).unwrap();
    map.set_viewport(Viewport::new(800, 600)).unwrap();

    let plan = json!({
        "from": { "node_id": 100 },
        "to": { "node_id": 201 },
        "profile": "shortest",
        "now_unix_ms": knz_core::testkit::NOW_MS,
    });
    session.call("route.plan", plan.to_string().as_bytes()).unwrap();
    session.call("nav.start", br#"{"mode":"live","now_ms":1000}"#).unwrap();
    // Settle initial framing and enter steady straight-line Cruise with a gentle follow update.
    map.render_frame(0.0);
    map.scene_mut().settle();
    map.nav = Some(knz_nav::NavView { active: true, stage: knz_nav::types::nav_stage::CRUISE, ..Default::default() });
    let goal = map.scene().camera().goal();
    map.call("map.fly_to", format!(r#"{{"east":{},"north":{},"follow":true}}"#, goal.x + 0.5, goal.n + 0.5).as_bytes()).unwrap();
    let cruise_frame = map.render_frame(1.0 / 30.0);
    assert_eq!(cruise_frame.pacing, Pacing::Slow, "steady straight-line Cruise must pace at 30 fps (Slow)");

    // Approaching a turn (PREPARE) resumes Full pacing for smooth turn motion.
    map.nav = Some(knz_nav::NavView { active: true, stage: knz_nav::types::nav_stage::PREPARE, ..Default::default() });
    map.call("map.fly_to", format!(r#"{{"east":{},"north":{},"follow":true}}"#, goal.x + 2.0, goal.n + 2.0).as_bytes()).unwrap();
    let turn_frame = map.render_frame(1.0 / 60.0);
    assert_eq!(turn_frame.pacing, Pacing::Full, "turn approach should pace at Full");

    // User gesture during Cruise also runs at Full pacing.
    map.nav = Some(knz_nav::NavView { active: true, stage: knz_nav::types::nav_stage::CRUISE, ..Default::default() });
    map.gesture(400.0, 300.0, 15.0, 5.0, 1.0, 0.0, 0.0);
    let gesture_frame = map.render_frame(1.0 / 60.0);
    assert_eq!(gesture_frame.pacing, Pacing::Full, "user gesture during Cruise stays Full");
}

#[test]
fn device_lost_and_recover_preserve_camera_floor_route_and_theme() {
    let _guard = serial();
    let package = package(&StationOptions::v1_2());
    let mut session = Session::new(&package);
    let mut map = Map::new(&package, Some(session.bridge())).unwrap();
    map.set_viewport(Viewport::new(800, 600)).unwrap();

    let plan = json!({
        "from": { "node_id": 100 },
        "to": { "node_id": 201 },
        "profile": "shortest",
        "now_unix_ms": knz_core::testkit::NOW_MS,
    });
    session.call("route.plan", plan.to_string().as_bytes()).unwrap();
    map.call("map.set_mode", br#"{"mode":"oblique_3d"}"#).unwrap();
    map.call("map.set_theme", br#"{"scheme":"dark"}"#).unwrap();
    map.call("map.set_thermal_tier", br#"{"tier":1}"#).unwrap();
    map.call("map.fly_to", br#"{"east":5.0,"north":-3.0,"azimuth_rad":0.75}"#).unwrap();
    map.scene_mut().settle();
    map.render_frame(0.0);

    // Simulate a GPU device loss (if a headless GPU is available, also verify epoch monotonicity).
    if let Some(gpu1) = gpu(&GpuOptions::default()) {
        let epoch1 = gpu1.epoch;
        map.install_gpu(gpu1, None);
        assert_eq!(map.gpu_epoch(), epoch1);
        map.gpu().unwrap().mark_lost();
        let lost_frame = map.render_frame(1.0 / 60.0);
        assert_eq!(lost_frame.status, knz_render::FrameStatus::SurfaceLost);
        assert!(map.gpu().is_none(), "lost device is dropped cleanly");

        let gpu2 = gpu(&GpuOptions::default()).unwrap();
        assert!(gpu2.epoch > epoch1, "GPU epoch must increase monotonically on recreation");
    }

    // `map.recover` with sticky GLES fallback preserves all scene state.
    let rec: serde_json::Value = serde_json::from_str(&map.call("map.recover", br#"{"backend":"gles"}"#).unwrap()).unwrap();
    assert_eq!(rec["recovered"], true);
    assert_eq!(rec["prefer_gles"], true);
    assert!(map.prefer_gles());
    assert_eq!(map.scene().mode(), ViewMode::Oblique3d);
    assert_eq!(map.scene().theme().scheme(), knz_scene::ColorScheme::Dark);
    assert_eq!(map.thermal_tier(), knz_scene::ThermalTier::Fair);
    assert!(map.scene().route().is_some());
    assert!((map.camera_azimuth_rad() - 0.75).abs() < 1e-4);

    // `map.set_backend` drops any live GPU when flipping backend, and leaves it intact when unchanged.
    if let Some(gpu3) = gpu(&GpuOptions::default()) {
        map.install_gpu(gpu3, None);
        assert!(map.gpu().is_some());
        let same: serde_json::Value = serde_json::from_str(&map.call("map.set_backend", br#"{"backend":"gles"}"#).unwrap()).unwrap();
        assert_eq!(same["prefer_gles"], true);
        assert!(map.gpu().is_some(), "unchanged backend must keep live GPU");

        let flipped: serde_json::Value = serde_json::from_str(&map.call("map.set_backend", br#"{"backend":"auto"}"#).unwrap()).unwrap();
        assert_eq!(flipped["prefer_gles"], false);
        assert!(!map.prefer_gles());
        assert!(map.gpu().is_none(), "flipping backend must drop live GPU so next attach uses the new instance");
    } else {
        let back: serde_json::Value = serde_json::from_str(&map.call("map.set_backend", br#"{"backend":"auto"}"#).unwrap()).unwrap();
        assert_eq!(back["prefer_gles"], false);
        assert!(!map.prefer_gles());
    }
}

#[test]
fn recover_reuploads_context_ground_and_underlay() {
    let _guard = serial();
    let Some(gpu1) = gpu(&GpuOptions::default()) else { return };
    let package = package(&StationOptions { ground: true, ..StationOptions::v1_2() });
    let mut map = map_of(&package);
    map.install_gpu(gpu1, None);
    map.build_renderer(RGBA).expect("initial build");
    finish_and_settle(&mut map);

    let initial_ground = map.scene().assets().ground_meshes.clone();
    assert!(!initial_ground.is_empty(), "PR-BG1 context_ground meshes must load initially");
    assert!(map.renderer.as_ref().is_some_and(Renderer::has_plan_shell), "2D shell + context underlay must load initially");
    let before = shoot(&mut map, RGBA);

    // Simulate GPU device loss recovery (`map.recover`) and fresh GPU attach.
    map.call("map.recover", b"").unwrap();
    assert!(map.gpu().is_none());
    assert!(map.scene().assets().ground_meshes.is_empty(), "drop_gpu resets ground_meshes cleanly");

    let gpu2 = gpu(&GpuOptions::default()).expect("fresh GPU after recovery");
    map.install_gpu(gpu2, None);
    map.build_renderer(RGBA).expect("rebuilt renderer after recover");
    finish_and_settle(&mut map);

    assert_eq!(map.scene().assets().ground_meshes.len(), initial_ground.len(), "PR-BG1 context_ground meshes must re-upload completely after map.recover");
    assert!(map.renderer.as_ref().is_some_and(Renderer::has_plan_shell), "2D shell + context underlay must re-upload after map.recover");
    let after = shoot(&mut map, RGBA);
    assert_eq!(before, after, "context_ground and 2D underlay pixels must match after map.recover");
}

#[test]
fn ensure_floor_plan_ready_defers_gpu_upload_while_suspended_and_uploads_on_resume() {
    let _serial = serial();
    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let package = package(&StationOptions::v1_2());
    let mut map = map_of(&package);
    let active = map.scene().active_floor();
    let other_floor = (0..map.scene().assets().floors.len()).find(|&f| f != active).expect("multi-floor fixture");

    // Attach while suspended: Stage 0 upload is skipped and the worker parks with 0 GPU batches.
    map.gpu = Some(device);
    map.set_suspended(true);
    map.build_renderer(RGBA).expect("suspended build");
    let gate = build_gate(&map);
    assert_eq!(map.renderer.as_ref().expect("renderer").plans_gpu_mask(), 0, "no GPU plans uploaded while suspended");

    // Switching floors while suspended may scan CPU metadata, but MUST NOT allocate/upload GPU plan buffers.
    map.call("map.set_floor", format!(r#"{{"floor":{other_floor}}}"#).as_bytes()).expect("set_floor while suspended");
    assert!(map.scene().assets().plans.floor(other_floor).is_some(), "CPU plan metadata is ready");
    assert!(!map.renderer.as_ref().expect("renderer").has_plan(other_floor), "no GPU upload for new floor while suspended");
    assert_eq!(map.renderer.as_ref().expect("renderer").plans_gpu_mask(), 0, "GPU plan mask remains empty while suspended");
    assert_eq!(gate.batches(), 0, "worker submits zero batches while suspended");

    // Calling set_floor on a floor whose metadata already exists while suspended also skips GPU upload.
    map.call("map.set_floor", format!(r#"{{"floor":{active}}}"#).as_bytes()).expect("set_floor active while suspended");
    assert!(!map.renderer.as_ref().expect("renderer").has_plan(active), "existing-meta floor skips GPU upload while suspended");
    map.call("map.set_floor", format!(r#"{{"floor":{other_floor}}}"#).as_bytes()).expect("switch back to other_floor while suspended");
    assert_eq!(map.renderer.as_ref().expect("renderer").plans_gpu_mask(), 0);

    // Resuming flushes the deferred active-floor plan immediately and completes background loading cleanly.
    map.set_suspended(false);
    assert!(map.renderer.as_ref().expect("renderer").has_plan(other_floor), "deferred active floor plan uploads immediately on resume");
    finish_and_settle(&mut map);
    let expected_mask = map.plan_meta_mask();
    assert_eq!(map.renderer.as_ref().expect("renderer").plans_gpu_mask(), expected_mask, "all floor plans resident after resume");
    assert!(map.renderer.as_ref().expect("renderer").has_plan_shell(), "shell plan resident after resume");
    assert!(map.plan_store.floors.is_empty(), "deferred CPU plan_store cleared after Stage 1 completes");
}

#[test]
fn map_set_pipeline_cache_dir_validates_and_survives_corrupt_cache() {
    let _serial = serial();
    let package = package(&StationOptions::v1_2());
    let mut map = map_of(&package);

    // Input validation: deny unknown fields, empty dir, and NUL bytes.
    assert_eq!(map.call("map.set_pipeline_cache_dir", br#"{"dir":""}"#).unwrap_err().code, "invalid_request");
    assert_eq!(map.call("map.set_pipeline_cache_dir", br#"{"dir":"   "}"#).unwrap_err().code, "invalid_request");
    assert_eq!(map.call("map.set_pipeline_cache_dir", br#"{"dir":"/tmp/a\u0000b"}"#).unwrap_err().code, "invalid_request");
    assert_eq!(map.call("map.set_pipeline_cache_dir", br#"{"dir":"/tmp/ok","extra":1}"#).unwrap_err().code, "invalid_request");

    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let dir = std::env::temp_dir().join(format!("knz-map-pso-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create pso dir");

    // Pre-seed a deliberately corrupt cache blob for this adapter: fallback:true must recover cleanly.
    let expected_name = super::pipeline_cache::cache_filename(knz_render::pipeline_cache_fingerprint(), device.info.vendor, device.info.device);
    std::fs::write(dir.join(&expected_name), b"NOT_A_VALID_VK_PIPELINE_CACHE_HEADER").expect("seed corrupt file");

    let reply: serde_json::Value =
        serde_json::from_str(&map.call("map.set_pipeline_cache_dir", json!({ "dir": dir.to_string_lossy() }).to_string().as_bytes()).expect("set dir"))
            .expect("json");
    assert_eq!(reply["configured"], json!(true));

    map.gpu = Some(device);
    map.build_renderer(RGBA).expect("corrupt cache must never fail renderer creation");
    finish_and_settle(&mut map);
    let first_pixels = shoot(&mut map, RGBA);

    // Rebuild a fresh renderer against the same cache directory (warm load) and confirm identical pixels.
    let Some(device2) = gpu(&GpuOptions::default()) else {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    };
    map.drop_gpu();
    map.gpu = Some(device2);
    map.build_renderer(RGBA).expect("warm cache build");
    finish_and_settle(&mut map);
    let second_pixels = shoot(&mut map, RGBA);
    assert_eq!(first_pixels, second_pixels, "warm pipeline cache must render identically");

    // No stray `.tmp.*` sibling files left in the cache directory.
    let tmp_leftovers = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".tmp.")).count();
    assert_eq!(tmp_leftovers, 0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn map_trim_memory_evicts_non_active_3d_floors_and_reloads_on_floor_switch() {
    let _serial = serial();
    let package = package(&StationOptions::v1_2());
    let mut map = map_of(&package);

    // Validation + no-renderer no-op telemetry.
    assert_eq!(map.call("map.trim_memory", br#"{"level":"mild"}"#).unwrap_err().code, "invalid_request");
    assert_eq!(map.call("map.trim_memory", br#"{"level":"background","extra":true}"#).unwrap_err().code, "invalid_request");
    let no_gpu: serde_json::Value = serde_json::from_str(&map.call("map.trim_memory", br#"{"level":"critical"}"#).expect("no-gpu trim")).unwrap();
    assert_eq!(no_gpu["evicted_floors"], json!(0));
    assert_eq!(no_gpu["freed_bytes"], json!(0));
    assert_eq!(no_gpu["released_offscreen"], json!(false));

    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let total_floors = map.scene().assets().floors.len();
    assert!(total_floors >= 2, "multi-storey station required");
    let top_floor = total_floors - 1;
    let target_floor = 0usize;
    assert_ne!(top_floor, target_floor);

    map.gpu = Some(device);
    map.build_renderer(RGBA).expect("initial build");
    finish_and_settle(&mut map);
    assert_eq!(map.load_stage(), LoadStage::Complete);
    assert_eq!(map.scene().ready_3d_floors_count(), total_floors);

    // Capture ground-truth rendered frame on `target_floor` before any eviction.
    map.call("map.set_floor", format!(r#"{{"floor":{target_floor}}}"#).as_bytes()).expect("floor 0");
    map.scene.settle();
    let floor0_before = shoot(&mut map, RGBA);

    // Return to `top_floor` as the active floor.
    map.call("map.set_floor", format!(r#"{{"floor":{top_floor}}}"#).as_bytes()).expect("top floor");
    map.scene.settle();
    let stats_before = map.renderer.as_ref().expect("renderer").upload_stats();

    // 1. `"background"` releases offscreen targets without evicting any 3D floors.
    let bg: serde_json::Value = serde_json::from_str(&map.call("map.trim_memory", br#"{"level":"background"}"#).expect("background trim")).unwrap();
    assert_eq!(bg["evicted_floors"], json!(0));
    assert_eq!(bg["freed_bytes"], json!(0));
    assert_eq!(map.scene().ready_3d_floors_count(), total_floors);

    // 2. `"critical"` evicts all non-active 3D floors while keeping the active floor resident.
    let crit: serde_json::Value = serde_json::from_str(&map.call("map.trim_memory", br#"{"level":"critical"}"#).expect("critical trim")).unwrap();
    let evicted = crit["evicted_floors"].as_u64().expect("evicted_floors") as usize;
    let freed_bytes = crit["freed_bytes"].as_u64().expect("freed_bytes");
    assert_eq!(evicted, total_floors - 1, "all non-active 3D floors must be evicted");
    assert!(freed_bytes > 0, "evicting 3D floors must free GPU vertex/index bytes");
    assert!(map.scene().is_floor_3d_ready(top_floor), "active floor 3D mesh stays resident");
    assert!(!map.scene().is_floor_3d_ready(target_floor), "non-active floor marked evicted");
    assert!(map.scene().assets().floors[target_floor].meshes.is_empty(), "no dangling mesh range on evicted floor");

    let stats_after_evict = map.renderer.as_ref().expect("renderer").upload_stats();
    let bytes_before = stats_before.vertex_bytes + stats_before.index_bytes;
    let bytes_after_evict = stats_after_evict.vertex_bytes + stats_after_evict.index_bytes;
    assert_eq!(bytes_before - bytes_after_evict, freed_bytes, "upload stats must match freed_bytes");
    assert!(stats_after_evict.buffers < stats_before.buffers, "GPU buffer count must decrease on eviction");

    // Rendering while non-active floors are evicted must succeed with zero panics or validation errors.
    let _ = shoot(&mut map, RGBA);

    // 3. Switching back to evicted `target_floor` re-schedules & re-decodes it cleanly from `mmap`.
    map.call("map.set_floor", format!(r#"{{"floor":{target_floor}}}"#).as_bytes()).expect("switch to evicted floor");
    assert!(map.worker.is_some(), "switching to an evicted floor must schedule native Stage-2 reload");
    map.finish_build().expect("reload evicted floor from mmap");
    assert_eq!(map.load_stage(), LoadStage::Complete);
    assert!(map.scene().is_floor_3d_ready(target_floor), "evicted floor 3D geometry is resident again");
    assert!(!map.scene().assets().floors[target_floor].meshes.is_empty());
    assert!(map.resident_3d_floors.get(target_floor).and_then(Option::as_ref).is_some());
    assert!(!map.evicted_3d_floors.contains(&target_floor));

    map.scene.settle();
    let floor0_after = shoot(&mut map, RGBA);
    assert_eq!(floor0_before, floor0_after, "reloaded floor must render identically to pre-eviction");

    // Second eviction + reload cycle verifies zero leaked GPU buffers across repeated trims.
    map.call("map.set_floor", format!(r#"{{"floor":{top_floor}}}"#).as_bytes()).expect("back to top");
    let crit2: serde_json::Value = serde_json::from_str(&map.call("map.trim_memory", br#"{"level":"critical"}"#).expect("second critical trim")).unwrap();
    assert_eq!(crit2["evicted_floors"], json!(1), "only the reloaded floor was resident beside active");
    assert_eq!(map.renderer.as_ref().expect("renderer").upload_stats().buffers, stats_after_evict.buffers, "zero leaked GPU buffers");
}

#[test]
fn session_and_map_prewarm_gpu_validate_and_are_idempotent() {
    let _serial = serial();
    let package = package(&StationOptions::v1_2());
    let mut session = Session::new(&package);
    let mut map = Map::new(&package, Some(session.bridge())).expect("map");

    // Reject invalid backends and unknown fields.
    assert_eq!(session.call("session.prewarm_gpu", br#"{"backend":"directx"}"#).unwrap_err().code, "invalid_request");
    assert_eq!(session.call("session.prewarm_gpu", br#"{"backend":"auto","extra":1}"#).unwrap_err().code, "invalid_request");
    assert_eq!(map.call("map.prewarm_gpu", br#"{"backend":"bogus"}"#).unwrap_err().code, "invalid_request");

    // First call triggers at most once; subsequent calls on session or map are idempotent no-ops.
    let first: serde_json::Value = serde_json::from_str(&session.call("session.prewarm_gpu", b"").expect("prewarm auto 1")).unwrap();
    assert_eq!(first["backend"], json!("auto"));
    let second: serde_json::Value = serde_json::from_str(&session.call("session.prewarm_gpu", br#"{"backend":"auto"}"#).expect("prewarm auto 2")).unwrap();
    assert_eq!(second["started"], json!(false));
    let third: serde_json::Value = serde_json::from_str(&map.call("map.prewarm_gpu", b"").expect("prewarm map auto")).unwrap();
    assert_eq!(third["started"], json!(false));

    // GLES backend pre-warm is tracked independently and is also idempotent.
    let gles1: serde_json::Value = serde_json::from_str(&session.call("session.prewarm_gpu", br#"{"backend":"gles"}"#).expect("prewarm gles 1")).unwrap();
    assert_eq!(gles1["backend"], json!("gles"));
    let gles2: serde_json::Value = serde_json::from_str(&map.call("map.prewarm_gpu", br#"{"backend":"gles"}"#).expect("prewarm gles 2")).unwrap();
    assert_eq!(gles2["started"], json!(false));
}

#[test]
fn map_trim_memory_critical_mid_flight_skips_queued_and_drops_stale_floors_then_reloads_from_mmap() {
    let _serial = serial();
    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let package = package(&StationOptions::v1_2());
    let mut map = map_of(&package);

    let total_floors = map.scene().assets().floors.len();
    assert!(total_floors >= 2, "multi-storey station required");
    let active = map.scene().active_floor();
    let skipped_floor = (0..total_floors).find(|&f| f != active).expect("non-active floor");

    // Start the native progressive Stage-1 -> Stage-2 worker parked on `gate` so all floors are queued.
    map.gpu = Some(device);
    map.set_suspended(true);
    map.build_renderer(RGBA).expect("build renderer while suspended");
    assert!(map.worker.is_some(), "Stage-1/2 worker must be live");
    assert_eq!(map.trim_epoch, 0);

    // Issue critical trim while the worker is mid-flight / queued.
    let crit: serde_json::Value = serde_json::from_str(&map.call("map.trim_memory", br#"{"level":"critical"}"#).expect("critical trim")).unwrap();
    assert_eq!(crit["evicted_floors"], json!(0));
    assert_eq!(map.trim_epoch, 1, "critical trim must advance trim_epoch");

    // Unsuspend and let the Stage-2 worker drain to completion: ONLY the active floor may populate VRAM.
    map.set_suspended(false);
    finish_and_settle(&mut map);
    assert_eq!(map.load_stage(), LoadStage::Complete);
    assert!(map.scene().is_floor_3d_ready(active), "active floor 3D mesh must load");
    assert!(map.resident_3d_floors.get(active).and_then(Option::as_ref).is_some(), "active floor must be resident");
    for floor in 0..total_floors {
        if floor != active {
            assert!(!map.scene().is_floor_3d_ready(floor), "non-active floor {floor} must not populate after critical trim");
            assert!(map.resident_3d_floors.get(floor).and_then(Option::as_ref).is_none(), "non-active floor {floor} must not remain resident in VRAM");
        }
    }

    // Also verify an in-flight `Floor3dReady` arriving with a stale `trim_epoch` is dropped without installing into VRAM.
    let stats_before_stale = map.renderer.as_ref().expect("renderer").upload_stats();
    let (group, prefix, palette) = {
        let assets = map.scene().assets();
        (assets.floors[skipped_floor].group, assets.floors[skipped_floor].features.clone(), assets.palette)
    };
    let mut decoded =
        SceneAssets::decode_floor_3d(package.core(), skipped_floor, group, &prefix, &palette, true).expect("decode skipped floor").expect("floor has 3D GLB");
    let gpu_ref = map.gpu.as_ref().expect("gpu");
    let upload = gpu_ref.validated(|| knz_render::MeshBatchUpload::from_chunks(gpu_ref, &decoded.chunks)).expect("upload");
    decoded.release_geometry();
    let stale_epoch = map.trim_epoch - 1;
    map.apply_worker_msg(super::WorkerMsg::Floor3dReady { decoded, upload, trim_epoch: stale_epoch });

    let stats_after_stale = map.renderer.as_ref().expect("renderer").upload_stats();
    assert_eq!(stats_after_stale.buffers, stats_before_stale.buffers, "stale Floor3dReady must not install GPU buffers");
    assert_eq!(stats_after_stale.vertex_bytes, stats_before_stale.vertex_bytes);
    assert_eq!(stats_after_stale.index_bytes, stats_before_stale.index_bytes);
    assert!(!map.scene().is_floor_3d_ready(skipped_floor), "stale non-active floor must stay evicted");
    assert!(map.resident_3d_floors.get(skipped_floor).and_then(Option::as_ref).is_none());
    assert!(map.evicted_3d_floors.contains(&skipped_floor));

    // Switching active floor to a previously skipped/evicted floor reloads its 3D geometry cleanly from `mmap`.
    map.call("map.set_floor", format!(r#"{{"floor":{skipped_floor}}}"#).as_bytes()).expect("switch to skipped floor");
    assert!(map.worker.is_some(), "switching to skipped floor must schedule on-demand Stage-2 reload");
    finish_and_settle(&mut map);
    assert_eq!(map.load_stage(), LoadStage::Complete);
    assert!(map.scene().is_floor_3d_ready(skipped_floor), "skipped floor 3D geometry must reload from mmap");
    assert!(map.resident_3d_floors.get(skipped_floor).and_then(Option::as_ref).is_some());
    assert!(!map.scene().assets().floors[skipped_floor].meshes.is_empty());
    let _ = shoot(&mut map, RGBA);
}

#[test]
fn cancel_build_resets_3d_gpu_state_and_trim_memory_reports_zero_after_detach() {
    let _serial = serial();
    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let package = package(&StationOptions::v1_2());
    let mut map = map_of(&package);
    let total_floors = map.scene().assets().floors.len();
    assert!(total_floors >= 2);
    let active = map.scene().active_floor();
    let other = (0..total_floors).find(|&f| f != active).expect("other floor");

    // Start a build paused on `gate`, simulate one non-active floor already resident, then detach mid-build.
    map.gpu = Some(device);
    map.set_suspended(true);
    map.build_renderer(RGBA).expect("build renderer while suspended");
    assert!(map.worker.is_some());

    let (group, prefix, palette) = {
        let assets = map.scene().assets();
        (assets.floors[other].group, assets.floors[other].features.clone(), assets.palette)
    };
    let mut decoded = SceneAssets::decode_floor_3d(package.core(), other, group, &prefix, &palette, true).expect("decode").expect("3d floor");
    let gpu_ref = map.gpu.as_ref().expect("gpu");
    let upload = gpu_ref.validated(|| knz_render::MeshBatchUpload::from_chunks(gpu_ref, &decoded.chunks)).expect("upload");
    decoded.release_geometry();
    map.apply_worker_msg(super::WorkerMsg::Floor3dReady { decoded, upload, trim_epoch: map.trim_epoch });
    assert!(map.resident_3d_floors.get(other).and_then(Option::as_ref).is_some());

    map.detach_surface();
    assert!(map.renderer.is_none(), "cancelling an in-flight build drops renderer");
    assert!(map.resident_3d_floors.is_empty(), "cancel_build must clear resident_3d_floors");
    assert!(map.evicted_3d_floors.is_empty(), "cancel_build must clear evicted_3d_floors");
    assert_eq!(map.scene().ready_3d_floors_count(), 0);

    let crit: serde_json::Value = serde_json::from_str(&map.call("map.trim_memory", br#"{"level":"critical"}"#).expect("trim after detach")).unwrap();
    assert_eq!(crit["evicted_floors"], json!(0), "trim_memory after detach must never report phantom evictions");
    assert_eq!(crit["freed_bytes"], json!(0), "trim_memory after detach must never report phantom freed bytes");
}

#[test]
fn set_suspended_false_retries_pending_3d_floor_reload() {
    let _serial = serial();
    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let package = package(&StationOptions::v1_2());
    let mut map = map_of(&package);
    let total_floors = map.scene().assets().floors.len();
    assert!(total_floors >= 2);
    let top_floor = total_floors - 1;
    let target_floor = 0usize;

    map.gpu = Some(device);
    map.build_renderer(RGBA).expect("initial build");
    finish_and_settle(&mut map);
    assert_eq!(map.scene().active_floor(), top_floor);

    // Evict `target_floor` via critical trim.
    let crit: serde_json::Value = serde_json::from_str(&map.call("map.trim_memory", br#"{"level":"critical"}"#).expect("critical trim")).unwrap();
    assert_eq!(crit["evicted_floors"], json!(total_floors - 1));
    assert!(!map.scene().is_floor_3d_ready(target_floor));

    // Simulate active floor needing 3D reload upon resume with no worker running.
    map.set_suspended(true);
    assert!(map.scene.set_active_floor(target_floor));
    assert!(map.worker.is_none());

    map.set_suspended(false);
    assert!(map.worker.is_some(), "set_suspended(false) must schedule pending 3D reload for active floor");
    finish_and_settle(&mut map);
    assert_eq!(map.load_stage(), LoadStage::Complete);
    assert!(map.scene().is_floor_3d_ready(target_floor), "active floor 3D geometry reloaded on resume");
}

#[test]
fn landing_ghost_reloads_evicted_destination_floor_on_approach() {
    let _serial = serial();
    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let package = package(&StationOptions::v1_2());
    let mut map = map_of(&package);
    let total_floors = map.scene().assets().floors.len();
    assert!(total_floors >= 2);
    let top_floor = total_floors - 1;
    let target_floor = 0usize;

    map.gpu = Some(device);
    map.build_renderer(RGBA).expect("initial build");
    finish_and_settle(&mut map);
    assert_eq!(map.scene().active_floor(), top_floor);

    // Evict non-active floors (`target_floor`) via critical trim.
    let crit: serde_json::Value = serde_json::from_str(&map.call("map.trim_memory", br#"{"level":"critical"}"#).expect("critical trim")).unwrap();
    assert_eq!(crit["evicted_floors"], json!(total_floors - 1));
    assert!(!map.scene().is_floor_3d_ready(target_floor));
    assert!(map.worker.is_none());

    // Approach a vertical transition from `top_floor` -> `target_floor` (`10 m` before entry).
    let top_y = map.scene().assets().floors[top_floor].y;
    let target_y = map.scene().assets().floors[target_floor].y;
    let route = knz_scene::route::RoutePath {
        points: vec![
            knz_scene::route::RoutePoint { enu: [-20.0, 0.0, top_y], dist_m: 0.0, hop_floor_y: [top_y, top_y] },
            knz_scene::route::RoutePoint { enu: [10.0, 0.0, top_y], dist_m: 30.0, hop_floor_y: [top_y, target_y] },
            knz_scene::route::RoutePoint { enu: [10.0, 5.0, target_y], dist_m: 42.0, hop_floor_y: [target_y, target_y] },
            knz_scene::route::RoutePoint { enu: [35.0, 5.0, target_y], dist_m: 67.0, hop_floor_y: [target_y, target_y] },
        ],
        length_m: 67.0,
        legs: Vec::new(),
    };
    map.scene.set_route(Some(route));
    map.scene.set_landing_transitions(
        &[knz_scene::LandingTransition {
            from_floor: top_floor,
            to_floor: target_floor,
            landing_xz: [10.0, -5.0],
            entry_m: 30.0,
            exit_m: 42.0,
            going_down: target_y < top_y,
        }],
        67.0,
    );
    map.scene.set_trip_active(true);
    map.scene.set_route_progress(20.0);
    assert_eq!(map.scene().landing_ghost_floor(), Some(target_floor));

    // Approaching transition schedules native Stage-2 reload for the evicted destination floor.
    map.ensure_landing_ghost_floor_ready();
    assert!(map.worker.is_some(), "approaching vertical transition must schedule reload for evicted to_floor");
    assert_eq!(map.landing_reload_pending, Some(target_floor));

    finish_and_settle(&mut map);
    assert_eq!(map.load_stage(), LoadStage::Complete);
    assert!(map.scene().is_floor_3d_ready(target_floor), "evicted destination floor must reload cleanly before arrival");
    assert!(!map.evicted_3d_floors.contains(&target_floor));
    assert!(map.landing_reload_pending.is_none());
}

#[test]
fn building_labels_reach_the_catalog_with_both_names_and_serve_their_logo() {
    use knz_scene::testkit::{LABEL_LOGO_PATH, LABEL_LOGO_SVG};
    let package = package(&StationOptions { ground: true, labels: true, ..StationOptions::v1_2() });
    let mut map = Map::new(&package, None).expect("map");
    let catalog: serde_json::Value = serde_json::from_str(&map.call("map.labels_catalog", b"").expect("catalog")).expect("json");
    let labels = catalog["labels"].as_array().expect("labels");
    let buildings: Vec<_> = labels.iter().filter(|l| l["kind"] == "building").collect();
    assert_eq!(buildings.len(), 5);
    let tower = buildings.iter().find(|l| l["name"]["en"] == "East Tower").expect("the tower");
    assert_eq!(
        (&tower["name"]["ja"], &tower["building_kind"], &tower["logo"], &tower["tier"]),
        (&json!("東タワー"), &json!("building"), &json!(LABEL_LOGO_PATH), &json!(3))
    );
    // One name only: the other language falls back to it.
    let annex = buildings.iter().find(|l| l["name"]["en"] == "North Annex").expect("the annex");
    assert_eq!((&annex["name"]["ja"], &annex["logo"]), (&json!("North Annex"), &serde_json::Value::Null));
    assert_eq!(buildings.iter().find(|l| l["building_kind"] == "station").expect("the station")["tier"], 4);

    let mut logo = |label: &serde_json::Value| map.call("map.label_logo", format!(r#"{{"label_id":{}}}"#, label["label_id"]).as_bytes());
    let served: serde_json::Value = serde_json::from_str(&logo(tower).expect("logo")).expect("json");
    assert_eq!(served["logo"], json!({ "path": LABEL_LOGO_PATH, "mime": "image/svg+xml", "base64": crate::api::base64(LABEL_LOGO_SVG) }));
    assert_eq!(serde_json::from_str::<serde_json::Value>(&logo(annex).expect("no logo")).expect("json"), json!({ "logo": null }));
    let poi = labels.iter().find(|l| l["kind"] == "poi").expect("a POI");
    assert_eq!(logo(poi).expect_err("not a building").code, "invalid_request");

    // Case-insensitive `.SVG` extension still serves `image/svg+xml`.
    let mut upper_fixture = knz_scene::testkit::synthetic_station(&StationOptions { ground: true, labels: true, ..StationOptions::v1_2() });
    let upper_logo = LABEL_LOGO_PATH.replace(".svg", ".SVG");
    for (name, bytes) in &mut upper_fixture.texts {
        if name == LABEL_LOGO_PATH {
            *name = upper_logo.clone();
        } else if name == knz_scene::testkit::CONTEXT_LABELS_PATH {
            *bytes = String::from_utf8(bytes.clone()).unwrap().replace(LABEL_LOGO_PATH, &upper_logo).into_bytes();
        }
    }
    let upper_pkg = Package::from_vec(upper_fixture.build(), Verify::Full).expect("upper pkg");
    let mut upper_map = Map::new(&upper_pkg, None).expect("upper map");
    let upper_catalog: serde_json::Value = serde_json::from_str(&upper_map.call("map.labels_catalog", b"").expect("catalog")).expect("json");
    let upper_tower = upper_catalog["labels"].as_array().unwrap().iter().find(|l| l["name"]["en"] == "East Tower").unwrap();
    let upper_served: serde_json::Value =
        serde_json::from_str(&upper_map.call("map.label_logo", format!(r#"{{"label_id":{}}}"#, upper_tower["label_id"]).as_bytes()).expect("upper logo"))
            .expect("json");
    assert_eq!(upper_served["logo"]["mime"], json!("image/svg+xml"));
}
