//! Renderer builds on a real adapter, headless: the scene keeps no vertices
//! or indices, so every renderer a map builds decodes them again from the
//! package, and draws what a renderer of a fully decoded scene draws.
//!
//! Natively the meshes are decoded and uploaded on a thread of their own;
//! the tests wait for it with `finish_build`.
//!
//! Without any adapter the tests skip (and say so); set `KNZ_REQUIRE_GPU=1`
//! to turn a missing adapter into a failure.

use std::sync::Arc;

use knz_core::Verify;
use knz_render::{render_to_rgba, Gpu, GpuOptions, MeshUpload, Offscreen, Renderer, RendererOptions};
use knz_scene::testkit::{synthetic_station, StationOptions};
use knz_scene::{SceneAssets, SceneOptions, ViewMode, Viewport};

use super::Map;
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
    map.call("map.set_floor", format!(r#"{{"floor":{}}}"#, map.assets.floors.len() - 1).as_bytes()).expect("floor");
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
fn reference(package: &Package, map: &mut Map, gpu: &Gpu) -> Vec<u8> {
    let full = Arc::new(SceneAssets::from_package(package.core(), &SceneOptions::default()).expect("decode"));
    let mut renderer = Renderer::new(gpu, RGBA, RendererOptions::default());
    renderer.upload(gpu, &full);
    let target = Offscreen::new(gpu, W, H, RGBA, renderer.options().sample_count);
    render_to_rgba(gpu, &mut renderer, &map.scene.snapshot(), &target).expect("readback").0
}

#[test]
fn every_renderer_a_map_builds_decodes_the_meshes_again_and_draws_the_same_frame() {
    let _serial = serial();
    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let package = package(&StationOptions::v1_2());
    let mut map = map_of(&package);
    assert!(map.assets.meshes.iter().all(|m| !m.has_geometry()), "the scene keeps no geometry");
    let expected = reference(&package, &mut map, &device);

    // The first attach.
    map.gpu = Some(device);
    map.build_renderer(RGBA).expect("first build");
    map.finish_build().expect("first build: meshes");
    assert_eq!(map.geometry_decodes, 1);
    assert!(shoot(&mut map, RGBA) == expected, "the first renderer draws what a fully decoded scene draws");
    // A second attach to a surface of the same format keeps the renderer.
    map.build_renderer(RGBA).expect("same format");
    map.finish_build().expect("same format: meshes");
    assert_eq!(map.geometry_decodes, 1, "nothing is decoded for a renderer that is kept");

    // A surface of another format: new pipelines, the meshes decoded and uploaded again.
    map.build_renderer(BGRA).expect("other format");
    map.finish_build().expect("other format: meshes");
    assert_eq!(map.geometry_decodes, 2);
    assert!(shoot(&mut map, BGRA) == expected, "the same frame, read back in RGBA order");

    // A lost device (or a lost WebGL context): everything GPU-side goes, the next attach opens a device again.
    map.drop_gpu();
    assert!(map.renderer.is_none() && map.gpu.is_none());
    map.gpu = gpu(&GpuOptions::default());
    map.build_renderer(RGBA).expect("after the loss");
    map.finish_build().expect("after the loss: meshes");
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
    assert!(Arc::ptr_eq(&first.assets, &second.assets), "one decode of the scene for both maps");
    let expected = reference(&package, &mut first, &device);
    first.gpu = Some(device);
    first.build_renderer(RGBA).expect("first map");
    first.finish_build().expect("first map: meshes");
    second.gpu = gpu(&GpuOptions::default());
    second.build_renderer(RGBA).expect("second map");
    second.finish_build().expect("second map: meshes");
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
    let expected = reference(&package, &mut map, &device);
    map.gpu = Some(device);
    map.build_renderer(RGBA).expect("legacy package");
    map.finish_build().expect("legacy package: meshes");
    assert!(shoot(&mut map, RGBA) == expected);
    // The GLES / WebGL2 fallback: a device of another backend after the first one is dropped.
    map.drop_gpu();
    let Ok(gles) = Gpu::headless(&GpuOptions::gles()) else {
        eprintln!("skipped the GLES pass: no GLES adapter");
        return;
    };
    map.gpu = Some(gles);
    map.build_renderer(RGBA).expect("GLES");
    map.finish_build().expect("GLES: meshes");
    assert_eq!(map.geometry_decodes, 2);
    let gles = shoot(&mut map, RGBA);
    // Another backend rasterises a little differently: the station is there, nearly to the pixel.
    let differing = gles.chunks_exact(4).zip(expected.chunks_exact(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 24)).count();
    assert!(differing * 100 < (W * H) as usize, "{differing} of {} pixels differ", W * H);
}

#[test]
fn an_attach_returns_before_the_meshes_are_in_and_frames_show_no_labels_meanwhile() {
    let _serial = serial();
    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let package = package(&StationOptions::v1_2());
    let mut map = map_of(&package);
    let expected = reference(&package, &mut map, &device);
    map.gpu = Some(device);
    map.build_renderer(RGBA).expect("first build");
    assert!(map.meshes.is_some(), "the decode and the upload run on another thread");
    assert!(map.renderer.is_some(), "the pipelines are made on the calling thread");
    map.finish_build().expect("meshes");
    map.render_frame(0.0);
    let labels = map.frame_labels().len();
    assert!(labels > 0);

    // A build still running: no labels over a station not drawn yet, and a frame is still owed.
    let (done, running) = std::sync::mpsc::channel();
    map.meshes = Some(super::MeshBuild { built: running, gate: Arc::default() });
    map.render_frame(0.0);
    assert_eq!(map.frame_labels().len(), 0);
    assert!(map.dirty);
    let gpu = map.gpu.clone().expect("device");
    let meshes = MeshUpload::stream(&gpu, &map.assets, |sink| {
        map.assets.decode_geometry(&map.package, true, |first, chunks| {
            sink(first, &chunks);
            std::ops::ControlFlow::Continue(())
        })
    });
    done.send(meshes.map_err(crate::api::ApiError::from)).expect("send");
    map.render_frame(0.0);
    assert!(map.meshes.is_none(), "taken in by the next frame");
    assert_eq!(map.frame_labels().len(), labels);
    assert!(shoot(&mut map, RGBA) == expected);
}

#[test]
fn a_mesh_build_that_fails_is_reported_once_and_drops_the_renderer() {
    let _serial = serial();
    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let package = package(&StationOptions::v1_2());
    let mut map = map_of(&package);
    // The archive under the map is not the one its scene was built from: its meshes do not decode to the recorded layout.
    map.package = package_of_other_layout().core().clone();
    map.gpu = Some(device);
    map.build_renderer(RGBA).expect("the pipelines");
    let error = map.finish_build().expect_err("the meshes do not match");
    assert_eq!(error.code, "map_build_failed", "{error:?}");
    assert!(map.renderer.is_none(), "nothing to draw with");
    assert!(map.take_build_error().is_none(), "reported once");
    let frame = map.render_frame(0.0);
    assert_eq!(frame.pacing, super::Pacing::Idle, "no frame is owed by a map that cannot draw");
    // The next attach builds again.
    map.build_renderer(RGBA).expect("the pipelines again");
    assert_eq!(map.geometry_decodes, 2);
}

fn package_of_other_layout() -> Package {
    package(&StationOptions::legacy())
}

/// Long enough for an unchecked worker to submit the whole station.
const UNCHECKED: std::time::Duration = std::time::Duration::from_millis(300);
const PROMPTLY: std::time::Duration = std::time::Duration::from_secs(5);

fn build_gate(map: &Map) -> Arc<super::gate::Gate> {
    map.meshes.as_ref().expect("a build on its own thread").gate.clone()
}

#[test]
fn a_suspended_map_submits_no_mesh_batch_until_it_resumes() {
    let _serial = serial();
    let Some(device) = gpu(&GpuOptions::default()) else { return };
    let package = package(&StationOptions::v1_2());
    let mut map = map_of(&package);
    let expected = reference(&package, &mut map, &device);
    map.gpu = Some(device);

    // Attached in the background: the worker parks before its first batch.
    map.set_suspended(true);
    map.build_renderer(RGBA).expect("the pipelines");
    let gate = build_gate(&map);
    std::thread::sleep(UNCHECKED);
    assert_eq!(gate.batches(), 0, "nothing reaches the GPU while suspended");
    assert!(!gate.is_done() && map.meshes_pending(), "the build waits");
    map.set_suspended(false);
    map.finish_build().expect("the build resumes");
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
        assert!(map.meshes_pending());
    }
    map.set_suspended(false);
    map.finish_build().expect("the build resumes");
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
    assert!(map.meshes.is_none() && map.renderer.is_none(), "the next attach builds again");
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
