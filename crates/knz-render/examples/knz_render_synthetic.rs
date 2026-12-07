//! Renders the synthetic four-storey interchange from `knz_scene::testkit`
//! in five views (plus a ghosted variant of the cutaway, the 2D plan of 1F
//! and 2F in light and dark, and the plan and the ghosted 3D view as the
//! browser smoke test sets a fresh map up, the latter also shader-encoded)
//! and writes them as PNGs. With `--legacy` the station ships no IMDF and
//! the plan falls back to the floor meshes seen from above.
//!
//! ```text
//! cargo run --release -p knz-render --example knz_render_synthetic -- <out-dir> [--legacy] [--size WxH]
//! ```

use std::error::Error;
use std::path::PathBuf;
use std::sync::Arc;

use knz_render::{render_to_png, FrameStats, Gpu, GpuOptions, Offscreen, Renderer, RendererOptions};
use knz_scene::camera::{AZIMUTH_3D, TILT_3D};
use knz_scene::testkit::{self, nodes, StationOptions};
use knz_scene::{CutawayMode, Scene, SceneAssets, SceneOptions, Theme, ViewMode};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

fn main() -> Result<(), Box<dyn Error>> {
    let mut out = None;
    let mut station = StationOptions::v1_2();
    let (mut width, mut height) = (1280u32, 800u32);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--legacy" => station = StationOptions::legacy(),
            "--size" => {
                let value = args.next().ok_or("--size needs WxH")?;
                let (w, h) = value.split_once('x').ok_or("--size needs WxH")?;
                (width, height) = (w.parse()?, h.parse()?);
            }
            _ => out = Some(PathBuf::from(arg)),
        }
    }
    let out = out.unwrap_or_else(|| std::env::temp_dir().join("knz-render-synthetic"));

    let package = testkit::open_station(&station);
    let assets = Arc::new(SceneAssets::from_package(&package, &SceneOptions::default())?);
    let floor_at = |y: f32| assets.floor_at(y).ok_or("the synthetic station lost a floor");
    let (ground, top) = (floor_at(0.0)?, assets.floors.len() - 1);

    let gpu = Gpu::headless(&GpuOptions::default())?;
    println!("adapter: {}", gpu.describe());
    let mut renderer = Renderer::new(&gpu, FORMAT, RendererOptions::default());
    let upload = renderer.upload(&gpu, &assets);
    println!("uploaded {} meshes, {:.2} MiB", upload.meshes, upload.mib());
    let target = Offscreen::new(&gpu, width, height, FORMAT, renderer.options().sample_count);

    let mut shoot = |name: &str, scene: &mut Scene| -> Result<FrameStats, Box<dyn Error>> {
        scene.settle();
        let frame = scene.snapshot();
        let path = out.join(name);
        let stats = gpu.validated(|| render_to_png(&gpu, &mut renderer, &frame, &target, &path))??;
        println!("{}: {} draw calls, {} triangles, {} instances", path.display(), stats.draw_calls, stats.triangles, stats.instances);
        Ok(stats)
    };

    // The whole station ("All floors"), pulled apart, with a route from the street to the top platform.
    let mut hero = Scene::new(assets.clone(), width, height);
    hero.set_cutaway_mode(CutawayMode::Stack);
    hero.set_mode(ViewMode::Oblique3d);
    hero.set_active_floor(top);
    hero.set_explode(2.1);
    hero.camera_mut().fly_to(None, None, None, None, Some(AZIMUTH_3D), Some(TILT_3D + 0.12));
    hero.set_route(Some(testkit::plan_route(&package, nodes::ENTRANCE, nodes::PLATFORM_3F)));
    hero.frame_station();
    shoot("hero_3d.png", &mut hero)?;

    // What a shell shows on entering 3D: the preset angle, the active storey alone, framed on its slab.
    let mut preset = Scene::new(assets.clone(), width, height);
    preset.set_mode(ViewMode::Oblique3d);
    preset.set_active_floor(top);
    preset.set_route(Some(testkit::plan_route(&package, nodes::ENTRANCE, nodes::PLATFORM_3F)));
    preset.frame_station();
    shoot("default_3d.png", &mut preset)?;

    // One tap on "All floors": the storeys below, receded by rank, at the default spread.
    preset.set_cutaway_mode(CutawayMode::Stack);
    preset.frame_station();
    shoot("exploded_3d.png", &mut preset)?;

    // Ground floor active: the storeys above are cut away, and the route down
    // to the basement platform shows through the slab as an x-ray.
    let mut cutaway = Scene::new(assets.clone(), width, height);
    cutaway.set_mode(ViewMode::Oblique3d);
    cutaway.set_cutaway_mode(CutawayMode::Stack);
    cutaway.set_active_floor(ground);
    cutaway.set_route(Some(testkit::plan_route(&package, nodes::ENTRANCE, nodes::PLATFORM_B1)));
    cutaway.select_unit(Some(testkit::UNIT_TICKET_OFFICE));
    cutaway.camera_mut().fly_to(None, None, None, None, Some(AZIMUTH_3D + 0.3), Some(TILT_3D - 0.1));
    cutaway.frame_station();
    shoot("cutaway_1f_route.png", &mut cutaway)?;

    // The same view with the storeys above kept as a single translucent ghost layer.
    cutaway.set_cutaway_mode(CutawayMode::StackGhost);
    shoot("ghost_1f_route.png", &mut cutaway)?;

    // The same floor as a north-up plan.
    let mut plan = Scene::new(assets.clone(), width, height);
    plan.set_mode(ViewMode::Plan2d);
    plan.set_active_floor(ground);
    plan.set_route(Some(testkit::plan_route(&package, nodes::ENTRANCE, nodes::PLATFORM_B1)));
    plan.select_unit(Some(testkit::UNIT_TICKET_OFFICE));
    plan.frame_station();
    shoot("plan_2d.png", &mut plan)?;

    // The 2D plan in Kanizu's dark plan colours, and the gallery storey above.
    plan.set_theme(Theme::STA_NAVI_DARK);
    shoot("plan_2d_dark.png", &mut plan)?;
    let mut gallery = Scene::new(assets.clone(), width, height);
    gallery.set_mode(ViewMode::Plan2d);
    gallery.set_active_floor(floor_at(6.0)?);
    gallery.frame_station();
    shoot("plan_2d_2f.png", &mut gallery)?;
    gallery.set_theme(Theme::STA_NAVI_DARK);
    shoot("plan_2d_2f_dark.png", &mut gallery)?;

    // What a fresh map shows after `map.set_mode` plan_2d and `map.set_floor` 1F:
    // no route, nothing selected. The browser smoke test compares its canvas with this.
    let mut fresh = Scene::new(assets.clone(), width, height);
    fresh.set_mode(ViewMode::Plan2d);
    fresh.set_active_floor(ground);
    fresh.frame_station();
    shoot("plan_2d_plain.png", &mut fresh)?;

    // The same map next, as the browser smoke test sets it up: 3D at the default
    // heading, the storeys above as a ghost, a route down to B1 as an x-ray
    // through the slab, framed so the x-ray is wide. Translucent draws,
    // blended on linear values everywhere.
    fresh.set_mode(ViewMode::Oblique3d);
    fresh.set_cutaway_mode(CutawayMode::StackGhost);
    fresh.set_route(Some(testkit::plan_route(&package, nodes::ENTRANCE, nodes::PLATFORM_B1)));
    fresh.frame_route();
    shoot("ghost_1f_route_plain.png", &mut fresh)?;

    // That frame as a browser on a fallback WebGPU adapter draws it (see
    // `canvas_srgb_views` in knz-ffi): to a linear target with the shaders
    // encoding sRGB, so blending and the multisample resolve work on encoded values.
    let linear = wgpu::TextureFormat::Rgba8Unorm;
    let mut encoding = Renderer::new(&gpu, linear, RendererOptions::default());
    encoding.upload(&gpu, &assets);
    let target = Offscreen::new(&gpu, width, height, linear, encoding.options().sample_count);
    let path = out.join("ghost_1f_route_plain_encoded.png");
    gpu.validated(|| render_to_png(&gpu, &mut encoding, &fresh.snapshot(), &target, &path))??;
    println!("{}: shader-encoded", path.display());
    Ok(())
}
