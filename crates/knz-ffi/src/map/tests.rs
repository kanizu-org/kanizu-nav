//! Renderer builds on a real adapter, headless: Stage 0 opens with zero GLB
//! bytes read (active storey 2D plan + shell immediately), and Stage 1 → Stage 2
//! stream remaining 2D plans and priority-queued 3D floor GLBs on `"knz-meshes"`.
//!
//! Without any adapter the tests skip (and say so); set `KNZ_REQUIRE_GPU=1`
//! to turn a missing adapter into a failure.

use std::sync::Arc;

use knz_core::Verify;
use knz_render::{render_to_rgba, Gpu, GpuOptions, Offscreen, Renderer, RendererOptions};
use knz_scene::testkit::{synthetic_station, StationOptions};
use knz_scene::{Scene, SceneAssets, SceneOptions, ViewMode, Viewport};

use super::{LoadStage, Map, Pacing};
use crate::api::Package;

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
    let mut renderer = Renderer::new(gpu, RGBA, RendererOptions::default());
    renderer.upload(gpu, &full);
    let target = Offscreen::new(gpu, W, H, RGBA, renderer.options().sample_count);
    render_to_rgba(gpu, &mut renderer, &ref_scene.snapshot(), &target).expect("readback").0
}

fn finish_and_settle(map: &mut Map) {
    map.finish_build().expect("progressive build");
    map.scene.frame_station();
    map.scene.settle();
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
    let prop_entry = map.package.manifest().entries.prop_instances.clone().expect("v1.2 has prop_instances");
    let corrupt = synthetic_station(&StationOptions::v1_2()).build_with(|name, bytes| {
        if name == prop_entry {
            *bytes = b"{not valid json".to_vec();
        }
    });
    let bad = Package::from_vec(corrupt, Verify::Index).expect("archive valid, prop json bad");
    map.package = bad.core().clone();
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
