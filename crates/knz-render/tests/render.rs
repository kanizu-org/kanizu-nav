//! Headless rendering of the synthetic station on a real adapter, under
//! WebGL2 limits and inside a validation error scope.
//!
//! Without any adapter the tests skip (and say so); set `KNZ_REQUIRE_GPU=1`
//! to turn a missing adapter into a failure.

use std::sync::Arc;

use knz_core::LoadedPackage;
use knz_render::{render_to_png, render_to_rgba, FrameStats, FrameStatus, Gpu, GpuOptions, Offscreen, Renderer, RendererOptions, SurfacePresenter};
use knz_scene::camera::{AZIMUTH_3D, TILT_3D};
use knz_scene::testkit::{self, nodes, StationOptions};
use knz_scene::{CutawayMode, FrameSnapshot, Scene, SceneAssets, SceneOptions, Theme, ViewMode};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const W: u32 = 640;
const H: u32 = 400;
/// `Theme::STA_NAVI.backdrop`, sRGB-encoded.
const BACKDROP: [u8; 3] = [0xf1, 0xf0, 0xec];

fn acquire(options: &GpuOptions) -> Option<Gpu> {
    // Mesa RADV / EGL driver initialization races when 16+ test threads create adapters at once.
    static INIT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = INIT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    match Gpu::headless(options) {
        Ok(gpu) => Some(gpu),
        Err(error) => {
            assert!(std::env::var_os("KNZ_REQUIRE_GPU").is_none(), "KNZ_REQUIRE_GPU is set but no adapter is usable: {error}");
            eprintln!("skipped: {error}");
            None
        }
    }
}

struct Bench {
    gpu: Gpu,
    package: Arc<LoadedPackage>,
    assets: Arc<SceneAssets>,
    renderer: Renderer,
    target: Offscreen,
}

impl Bench {
    fn new(station: &StationOptions, gpu_options: &GpuOptions) -> Option<Self> {
        Self::with_package(testkit::open_station(station), gpu_options)
    }

    fn with_package(package: Arc<LoadedPackage>, gpu_options: &GpuOptions) -> Option<Self> {
        let gpu = acquire(gpu_options)?;
        let assets = Arc::new(SceneAssets::from_package(&package, &SceneOptions::default()).expect("decode"));
        let (renderer, target) = Self::pipeline(&gpu, &assets, FORMAT);
        Some(Self { gpu, package, assets, renderer, target })
    }

    fn pipeline(gpu: &Gpu, assets: &SceneAssets, format: wgpu::TextureFormat) -> (Renderer, Offscreen) {
        gpu.validated(|| {
            let mut renderer = Renderer::new(gpu, format, RendererOptions::default());
            renderer.upload(gpu, assets);
            let target = Offscreen::new(gpu, W, H, format, renderer.options().sample_count);
            (renderer, target)
        })
        .expect("pipelines and upload are valid under WebGL2 limits")
    }

    /// Rebuilds the renderer and its target for another colour format, on the same device.
    fn retarget(&mut self, format: wgpu::TextureFormat) {
        (self.renderer, self.target) = Self::pipeline(&self.gpu, &self.assets, format);
        assert_eq!(self.renderer.format(), format);
    }

    /// The stacked ("All floors") view at true scale, on the storey at `active_y`.
    fn scene(&self, mode: ViewMode, active_y: f32) -> Scene {
        let mut scene = Scene::new(self.assets.clone(), W, H);
        scene.set_cutaway_mode(CutawayMode::Stack);
        scene.set_explode(1.0);
        scene.set_mode(mode);
        scene.set_active_floor(self.assets.floor_at(active_y).expect("floor"));
        scene.frame_station();
        scene.settle();
        scene
    }

    /// Renders inside an error scope: any validation error fails the test.
    fn shoot(&mut self, scene: &mut Scene) -> (Vec<u8>, FrameStats, FrameSnapshot) {
        scene.settle();
        let frame = scene.snapshot();
        let (rgba, stats) =
            self.gpu.validated(|| render_to_rgba(&self.gpu, &mut self.renderer, &frame, &self.target)).expect("no validation error").expect("readback");
        assert_eq!(rgba.len(), (W * H * 4) as usize);
        (rgba, stats, frame)
    }
}

fn pixel(rgba: &[u8], x: u32, y: u32) -> [u8; 3] {
    let at = ((y * W + x) * 4) as usize;
    [rgba[at], rgba[at + 1], rgba[at + 2]]
}

fn near(a: [u8; 3], b: [u8; 3], tolerance: u8) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= tolerance)
}

fn count(rgba: &[u8], keep: impl Fn([u8; 3]) -> bool) -> usize {
    rgba.chunks_exact(4).filter(|p| keep([p[0], p[1], p[2]])).count()
}

/// Pixels that differ by more than `threshold` on some channel.
fn differing(a: &[u8], b: &[u8], threshold: u8) -> usize {
    a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(a, b)| a.abs_diff(*b) > threshold)).count()
}

/// The ribbon's route blue (`#1A73E8` core / `#0F4FB8` rim), including its
/// antialiased blend into the white casing: blue leads green strongly and
/// green leads red. Paid floors (`#cfe2f2`), glass, lift lids (`#0f6d72`) and
/// gate readers (`#1fb6da`) do not reach `b >= g + 50`.
fn is_route_blue(p: [u8; 3]) -> bool {
    let [r, g, b] = p.map(i16::from);
    b > 130 && b >= g + 50 && g >= r + 25
}

#[test]
fn the_device_is_held_to_webgl2_limits() {
    let Some(gpu) = acquire(&GpuOptions::default()) else { return };
    let webgl2 = wgpu::Limits::downlevel_webgl2_defaults();
    assert!(gpu.webgl2_limits);
    assert_eq!(gpu.limits.max_storage_buffers_per_shader_stage, 0);
    assert_eq!(gpu.limits.max_uniform_buffers_per_shader_stage, webgl2.max_uniform_buffers_per_shader_stage);
    assert_eq!(gpu.limits.max_vertex_buffer_array_stride, webgl2.max_vertex_buffer_array_stride);
    assert_eq!(gpu.limits.max_texture_dimension_2d, webgl2.max_texture_dimension_2d);
}

#[test]
fn hero_frame_is_lit_on_a_warm_grey_backdrop() {
    let Some(mut bench) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let mut scene = bench.scene(ViewMode::Oblique3d, 11.0);
    scene.set_explode(1.8);
    scene.set_route(Some(testkit::plan_route(&bench.package, nodes::ENTRANCE, nodes::PLATFORM_3F)));
    scene.frame_station();
    let (rgba, stats, frame) = bench.shoot(&mut scene);

    for (x, y) in [(0, 0), (W - 1, 0), (0, H - 1), (W - 1, H - 1)] {
        assert!(near(pixel(&rgba, x, y), BACKDROP, 1), "corner ({x}, {y}) is {:?}", pixel(&rgba, x, y));
    }
    let total = (W * H) as usize;
    let model = count(&rgba, |p| !near(p, BACKDROP, 6));
    assert!(model > total / 6, "only {model} of {total} pixels show the model");
    // The storeys below the active platform recede towards cool slate: bright, and bluer than they are warm.
    let slate = count(&rgba, |p| p.iter().all(|c| *c > 185) && p[2] >= p[0]);
    assert!(slate > total / 25, "{slate} receded slate pixels");
    // Track beds read as mid grey, and nothing is crushed to black: there are no cast shadows.
    assert!(count(&rgba, |p| p[0] < 200 && p[0] > 60 && p[0].abs_diff(p[2]) < 40) > 500);
    assert!(count(&rgba, |p| p.iter().all(|c| *c < 24)) < total / 500, "nothing is black");
    let ribbon = count(&rgba, is_route_blue);
    assert!(ribbon > 150, "{ribbon} pixels of route ribbon");

    assert!(stats.draw_calls > 5);
    assert!(stats.triangles > 5_000);
    assert_eq!(stats.instances as usize, bench.assets.props.instance_count());
    assert!(frame.ghost.is_empty());
}

/// The hero view with a route, once per colour format, all on one device.
fn hero_in<const N: usize>(formats: [wgpu::TextureFormat; N]) -> Option<[Vec<u8>; N]> {
    let mut bench = Bench::new(&StationOptions::v1_2(), &GpuOptions::default())?;
    let mut scene = bench.scene(ViewMode::Oblique3d, 11.0);
    scene.set_explode(1.8);
    scene.set_route(Some(testkit::plan_route(&bench.package, nodes::ENTRANCE, nodes::PLATFORM_3F)));
    scene.frame_station();
    Some(formats.map(|format| {
        bench.retarget(format);
        bench.shoot(&mut scene).0
    }))
}

#[test]
fn a_bgra_swapchain_format_shows_the_same_frame_as_rgba() {
    let Some([rgba, bgra]) = hero_in([wgpu::TextureFormat::Rgba8UnormSrgb, wgpu::TextureFormat::Bgra8UnormSrgb]) else { return };
    assert!(count(&rgba, is_route_blue) > 150, "the reference frame shows the route");
    // Same shaders, same blending, same encoding: only the byte order in memory differs.
    assert_eq!(differing(&rgba, &bgra, 0), 0, "a CAMetalLayer's format changes no pixel");
}

#[test]
fn a_linear_target_is_encoded_by_the_shader() {
    let Some([srgb, linear]) = hero_in([wgpu::TextureFormat::Rgba8UnormSrgb, wgpu::TextureFormat::Rgba8Unorm]) else { return };
    for (x, y) in [(0, 0), (W - 1, 0), (0, H - 1), (W - 1, H - 1)] {
        assert!(near(pixel(&linear, x, y), BACKDROP, 1), "the clear colour is encoded too: {:?}", pixel(&linear, x, y));
    }
    // Opaque surfaces match to rounding. Antialiased edges and translucent
    // layers blend encoded values instead of linear light, so they may drift.
    let total = (W * H) as usize;
    let off = differing(&srgb, &linear, 2);
    assert!(off < total / 12, "{off} of {total} pixels differ: an unencoded frame would differ nearly everywhere");
    assert!(differing(&srgb, &linear, 48) < total / 200, "no pixel is far off");
    assert!(count(&linear, is_route_blue) > 150, "the route keeps its colour");
}

#[test]
fn a_presenter_without_a_surface_skips_frames_and_detaches_any_number_of_times() {
    let Some(mut bench) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let mut scene = bench.scene(ViewMode::Oblique3d, 11.0);
    let frame = scene.snapshot();
    let mut presenter = SurfacePresenter::new();
    let mut draw = |presenter: &mut SurfacePresenter| {
        let (status, stats) = bench.gpu.validated(|| presenter.render_to_surface(&bench.gpu, &mut bench.renderer, &frame)).expect("no validation error");
        assert_eq!(stats.draw_calls, 0, "a skipped frame submits nothing");
        status
    };
    assert_eq!(draw(&mut presenter), FrameStatus::Skipped);

    // The host may tear down, resize and background a view in any order.
    presenter.detach_surface(&bench.gpu);
    presenter.detach_surface(&bench.gpu);
    presenter.resize(&bench.gpu, 1170, 2532).expect("resizing nothing is not an error");
    presenter.set_suspended(&bench.gpu, true);
    presenter.set_suspended(&bench.gpu, true);
    assert!(presenter.is_suspended() && !presenter.is_attached());
    assert_eq!(draw(&mut presenter), FrameStatus::Skipped);
    presenter.set_suspended(&bench.gpu, false);
    assert_eq!(draw(&mut presenter), FrameStatus::Skipped);
    assert_eq!(presenter.format(), None);
}

#[test]
fn props_take_one_draw_call_per_catalog_id_and_storey_recession() {
    let Some(mut bench) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    for (mode, y, single) in [(ViewMode::Oblique3d, 11.0, false), (ViewMode::Oblique3d, 0.0, false), (ViewMode::Oblique3d, 11.0, true)] {
        let mut scene = bench.scene(mode, y);
        if single {
            scene.set_cutaway_mode(CutawayMode::SingleFloor);
        }
        let (_, with_props, frame) = bench.shoot(&mut scene);
        // A stack draws each catalog id once per run of storeys at one recession; a single floor once.
        let mut catalogs: Vec<_> = frame.props.iter().map(|p| (p.catalog as usize, p.recede.to_bits())).collect();
        let draws = catalogs.len();
        catalogs.sort_unstable();
        catalogs.dedup();
        assert_eq!(catalogs.len(), draws, "a catalog id was drawn twice at one recession");
        let runs = frame.props.iter().map(|p| p.recede.to_bits()).collect::<std::collections::BTreeSet<_>>().len();
        assert!(runs <= knz_scene::scene::STACK_WINDOW, "{runs} recession runs");
        if single {
            assert!(frame.props.iter().all(|p| p.recede == 0.0), "a single floor is not receded");
        } else if y > 0.0 {
            assert!(runs >= 3, "the storeys below the platform recede by rank: {runs} runs");
        }
        assert!(draws >= 2, "{draws} prop batches");
        // Massing and exactly one draw per batch.
        let massing = (frame.opaque.len() + frame.opaque_clipped.len() + frame.glass.len() + 2 * frame.ghost.len()) as u32;
        assert_eq!(with_props.draw_calls, massing + draws as u32);
    }
}

/// `rgb` as the 8-bit sRGB a target stores.
fn srgb(rgb: u32) -> [u8; 3] {
    [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8]
}

/// Pixels of exactly `rgb`, give or take a step of rounding.
fn ink(rgba: &[u8], rgb: u32) -> usize {
    count(rgba, |p| near(p, srgb(rgb), 1))
}

#[test]
fn the_plan_draws_kanizus_flat_light_colours() {
    let Some(mut bench) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let mut scene = bench.scene(ViewMode::Plan2d, 0.0);
    let (rgba, stats, frame) = bench.shoot(&mut scene);
    let plan = frame.plan.as_ref().expect("an IMDF station draws its plan");
    assert_eq!(plan.floors.len(), 1, "only the active storey");
    // The plan replaces the storey's massing, its circulation and its props.
    assert!(frame.props.is_empty() && stats.instances == 0);
    assert!(frame.opaque.is_empty() && frame.glass.is_empty() && frame.ghost.is_empty(), "{} opaque draws", frame.opaque.len());
    // Shell fills and outlines, then the storey's: four draws.
    assert_eq!(stats.draw_calls, 4);
    let area = (W * H) as usize;
    // The concourse and the level under it, the facilities, the paid
    // concourse, the venue around the building: unlit, so exactly their ink.
    for (name, rgb, share) in
        [("concourse", 0xffffff, 6), ("facilities", 0xddebec, 60), ("paid concourse", 0xf2f7fb, 30), ("venue", 0xf2f2f2, 60), ("unit outline", 0x657678, 2000)]
    {
        let n = ink(&rgba, rgb);
        assert!(n * share > area, "{name} #{rgb:06x} covers {n} pixels");
    }
    // The backdrop shows around the venue.
    assert!(near(pixel(&rgba, 0, 0), BACKDROP, 1));
}

#[test]
fn the_dark_plan_uses_the_dark_inks_without_a_rebuild() {
    let Some(mut bench) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let mut scene = bench.scene(ViewMode::Plan2d, 0.0);
    let (light, _, _) = bench.shoot(&mut scene);
    scene.set_theme(Theme::STA_NAVI_DARK);
    let (dark, _, _) = bench.shoot(&mut scene);
    let area = (W * H) as usize;
    for (name, rgb, share) in [("concourse", 0x2a302e, 6), ("facilities", 0x24403f, 60), ("paid concourse", 0x26323b, 30), ("outline", 0x7f8c88, 2000)] {
        let n = ink(&dark, rgb);
        assert!(n * share > area, "{name} #{rgb:06x} covers {n} pixels");
    }
    assert_eq!(ink(&dark, 0xffffff), 0, "no light ink is left");
    assert!(differing(&light, &dark, 40) > area / 2);
}

#[test]
fn a_package_without_imdf_plans_with_its_floor_meshes() {
    let Some(mut bench) = Bench::new(&StationOptions::legacy(), &GpuOptions::default()) else { return };
    let mut scene = bench.scene(ViewMode::Plan2d, 0.0);
    let (rgba, stats, frame) = bench.shoot(&mut scene);
    assert!(frame.plan.is_none());
    assert!(!frame.opaque.is_empty() && stats.draw_calls as usize >= frame.opaque.len());
    assert!(count(&rgba, |p| !near(p, BACKDROP, 6)) > (W * H / 8) as usize);
    assert_eq!(ink(&rgba, 0x657678), 0, "no plan outlines");
}

/// The synthetic station plus `imdf/footprint.geojson`: one footprint
/// without an `ordinal`, which the plan draws in the shell under every
/// storey, inside the 1F concourse and clear of its holes and outlines.
fn station_with_a_shell_footprint() -> Arc<LoadedPackage> {
    let geo = knz_core::testkit::Geo::default();
    let ring: Vec<String> = [[-60.0, -20.0], [-45.0, -20.0], [-45.0, -5.0], [-60.0, -5.0], [-60.0, -20.0]]
        .iter()
        .map(|&[e, n]| {
            let (lon, lat) = geo.lon_lat(e, n);
            format!("[{lon},{lat}]")
        })
        .collect();
    let footprint = format!(
        r#"{{"type":"FeatureCollection","features":[{{"type":"Feature","id":"footprint-shell","feature_type":"footprint","properties":{{"category":"ground","building_ids":[]}},"geometry":{{"type":"Polygon","coordinates":[[{}]]}}}}]}}"#,
        ring.join(",")
    );
    let mut fixture = testkit::synthetic_station(&StationOptions::v1_2());
    fixture.texts.push(("imdf/footprint.geojson".to_owned(), footprint.into_bytes()));
    Arc::new(LoadedPackage::from_vec(fixture.build(), &knz_core::OpenOptions::default()).expect("station opens"))
}

#[test]
fn a_storey_covers_the_shell_outlines_under_it() {
    // The shell is drawn on every storey. Each layer is painted whole,
    // fills then outlines, so the storey's fills hide the shell's outlines
    // wherever the storey has floor. On the primary backend and on GLES (WebGL2).
    let package = station_with_a_shell_footprint();
    for options in [GpuOptions::default(), GpuOptions::gles()] {
        let Some(mut plain) = Bench::new(&StationOptions::v1_2(), &options) else { return };
        let Some(mut with_footprint) = Bench::with_package(package.clone(), &options) else { return };
        assert!(with_footprint.assets.plans.shell.segments.len() > plain.assets.plans.shell.segments.len(), "the footprint is in the shell");
        let mut scene = plain.scene(ViewMode::Plan2d, 0.0);
        let (expected, _, _) = plain.shoot(&mut scene);
        let mut scene = with_footprint.scene(ViewMode::Plan2d, 0.0);
        let (rgba, _, frame) = with_footprint.shoot(&mut scene);
        assert!(frame.plan.as_ref().is_some_and(|p| p.draw_shell && p.floors.len() == 1));
        let shows_through = differing(&rgba, &expected, 8);
        assert_eq!(shows_through, 0, "{}: {shows_through} pixels of the shell footprint show through the 1F fills", with_footprint.gpu.describe());
    }
}

#[test]
fn live_train_replaces_only_its_track_and_sleeps_at_the_platform() {
    use knz_scene::rail::{RailCar, RailFrame, Track};
    let Some(mut bench) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let mut scene = bench.scene(ViewMode::Oblique3d, -6.);
    scene.set_cutaway_mode(CutawayMode::SingleFloor);
    let (before, static_stats, _) = bench.shoot(&mut scene);
    let level = bench.assets.floors[scene.active_floor()].level;
    let car = RailCar { express: false, pos: [0., -7., 26.6], yaw: 0., length_scale: 0.97, level, highlight: true };
    let frame = |animating| RailFrame { revision: 1, cars: vec![car], animating };
    scene.set_rail_frame(Some(frame(false)));
    scene.set_occupied_tracks(vec![Track { level, path: vec![[-110., 24.2], [110., 24.2]] }]);
    let (live, stats, snapshot) = bench.shoot(&mut scene);
    assert!(!scene.has_non_camera_animation());
    assert_eq!(stats.instances + 5, static_stats.instances);
    assert_eq!(snapshot.rail.instances.len(), 1);
    assert!(differing(&before, &live, 5) > 50);
    scene.set_occupied_tracks(vec![Track { level, path: vec![[-110., 24.], [110., 24.]] }]);
    assert_eq!(bench.shoot(&mut scene).1.instances, static_stats.instances + 1);
    scene.set_rail_frame(Some(frame(true)));
    assert!(scene.has_non_camera_animation());
    scene.set_active_floor(bench.assets.floor_at(0.).unwrap());
    let (upstairs, _, snapshot) = bench.shoot(&mut scene);
    assert!(snapshot.rail.instances.is_empty());
    scene.set_rail_frame(None);
    assert_eq!(differing(&upstairs, &bench.shoot(&mut scene).0, 0), 0);
}

#[test]
fn uploaded_props_draw_on_their_own() {
    // The props alone, against the same frame with nothing in it: their
    // meshes must have reached the GPU (a mesh left zero draws nothing).
    let Some(mut bench) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let mut scene = bench.scene(ViewMode::Oblique3d, 0.0);
    scene.settle();
    let mut props_only = scene.snapshot();
    assert!(props_only.props.len() >= 4, "{} prop batches in view", props_only.props.len());
    props_only.opaque.clear();
    props_only.opaque_clipped.clear();
    props_only.ghost.clear();
    props_only.glass.clear();
    props_only.route = None;
    let empty = FrameSnapshot { props: Vec::new(), ..props_only.clone() };
    let mut shoot = |frame: &FrameSnapshot| {
        bench.gpu.validated(|| render_to_rgba(&bench.gpu, &mut bench.renderer, frame, &bench.target)).expect("no validation error").expect("readback")
    };
    let (with, stats) = shoot(&props_only);
    let (without, _) = shoot(&empty);
    assert_eq!(stats.draw_calls, props_only.props.len() as u32);
    assert!(stats.triangles > 0);
    let drawn = differing(&with, &without, 8);
    assert!(drawn > 200, "the props cover {drawn} pixels");
    assert_eq!(count(&without, |p| !near(p, BACKDROP, 2)), 0, "nothing but the backdrop without them");
}

#[test]
fn uploading_assets_without_their_geometry_is_refused() {
    // Their meshes would upload as zeros and draw nothing, in release builds too.
    let Some(gpu) = acquire(&GpuOptions::default()) else { return };
    let package = testkit::open_station(&StationOptions::v1_2());
    let lean = SceneAssets::from_package(&package, &SceneOptions { keep_geometry: false, ..SceneOptions::default() }).expect("decode");
    let mut renderer = Renderer::new(&gpu, FORMAT, RendererOptions::default());
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| renderer.upload(&gpu, &lean)));
    assert!(refused.is_err(), "lean assets uploaded");
}

#[test]
fn cutaway_removes_upper_floors_and_xrays_the_route_below() {
    let Some(mut bench) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let mut full = bench.scene(ViewMode::Oblique3d, 11.0);
    let (whole, whole_stats, _) = bench.shoot(&mut full);
    let mut cut = bench.scene(ViewMode::Oblique3d, 0.0);
    cut.camera_mut().fly_to(None, None, None, None, Some(AZIMUTH_3D), Some(TILT_3D));
    let (bare, cut_stats, frame) = bench.shoot(&mut cut);
    assert!(frame.ghost.is_empty());
    assert!(cut_stats.triangles < whole_stats.triangles);
    assert!(differing(&whole, &bare, 12) > 2_000);

    // A route that dives to the basement: bold where it is in view, a faint
    // tint where the active slab hides it.
    cut.set_route(Some(testkit::plan_route(&bench.package, nodes::ENTRANCE, nodes::PLATFORM_B1)));
    let (routed, routed_stats, _) = bench.shoot(&mut cut);
    assert_eq!(routed_stats.draw_calls, cut_stats.draw_calls + 2, "x-ray pass + visible pass");
    let (mut bold, mut tint) = (0, 0);
    for (a, b) in bare.chunks_exact(4).zip(routed.chunks_exact(4)) {
        let delta = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        if is_route_blue([b[0], b[1], b[2]]) {
            bold += 1;
        } else if (8..120).contains(&delta) && b[2] > b[0] {
            tint += 1;
        }
    }
    assert!(bold > 60, "{bold} pixels of visible ribbon");
    assert!(tint > 150, "{tint} pixels of x-ray ribbon");
}

#[test]
fn a_single_floor_hints_the_route_on_other_storeys_in_one_faint_pass() {
    let Some(mut bench) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let mut scene = bench.scene(ViewMode::Oblique3d, 6.0);
    scene.set_cutaway_mode(CutawayMode::SingleFloor);
    scene.frame_station();
    let (bare, bare_stats, _) = bench.shoot(&mut scene);
    scene.set_route(Some(testkit::plan_route(&bench.package, nodes::ENTRANCE, nodes::PLATFORM_3F)));
    let (routed, routed_stats, frame) = bench.shoot(&mut scene);
    let mesh = &frame.route.as_ref().expect("a route").mesh;
    assert!(!mesh.off_floor().is_empty() && mesh.on_floor_end > 0, "2F walks the route and hints 1F and 3F");
    assert_eq!(routed_stats.draw_calls, bare_stats.draw_calls + 3, "off-floor tint + x-ray + visible");
    // The hint is a faint tint (26 %), never the bold ribbon.
    let route = scene.theme().route.rgb8();
    let faint = bare.chunks_exact(4).zip(routed.chunks_exact(4)).filter(|(a, b)| {
        let delta = a.iter().zip(b.iter()).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        (6..90).contains(&delta) && b[2] > b[0] && !near([b[0], b[1], b[2]], route, 30)
    });
    assert!(faint.count() > 300, "the stretches on other storeys show as a tint");
    // Stacked, the same route has no off-floor part.
    scene.set_cutaway_mode(CutawayMode::Stack);
    let (_, stacked, frame) = bench.shoot(&mut scene);
    assert!(frame.route.as_ref().unwrap().mesh.off_floor().is_empty());
    assert!(stacked.draw_calls > 0);
}

#[test]
fn route_pins_mark_only_the_ends_on_a_floor_in_view() {
    let Some(mut bench) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let theme = knz_scene::Theme::default();
    let (origin, destination) = (theme.route_origin.rgb8(), theme.route_destination.rgb8());
    // Pixels the route turned into `colour`.
    let painted = |bare: &[u8], routed: &[u8], colour: [u8; 3]| {
        bare.chunks_exact(4).zip(routed.chunks_exact(4)).filter(|(a, b)| near([b[0], b[1], b[2]], colour, 24) && !near([a[0], a[1], a[2]], colour, 24)).count()
    };
    let route = testkit::plan_route(&bench.package, nodes::ENTRANCE, nodes::PLATFORM_3F);
    // `(view, floor elevation, origin pin expected, destination pin expected)`
    for (mode, floor_y, wants) in [(ViewMode::Plan2d, 0.0, [true, false]), (ViewMode::Plan2d, 11.0, [false, true]), (ViewMode::Oblique3d, 0.0, [true, false])] {
        let mut scene = bench.scene(mode, floor_y);
        scene.set_route(Some(route.clone()));
        let pins = scene.snapshot().route.expect("route").mesh.pins.clone();
        assert_eq!(pins.len(), 1, "{mode:?} at {floor_y}: {pins:?}");
        // Close in on the one pin there is: 30 m of floor across the frame's height.
        let at = pins[0].position;
        scene.camera_mut().fly_to(Some(at.x), Some(-at.z), None, Some(30.0), None, None);
        let (routed, routed_stats, _) = bench.shoot(&mut scene);
        scene.set_route(None);
        let (bare, bare_stats, _) = bench.shoot(&mut scene);

        // The pins ride in the ribbon's two draws.
        assert_eq!(routed_stats.draw_calls, bare_stats.draw_calls + 2);
        for (colour, wanted, name) in [(origin, wants[0], "origin"), (destination, wants[1], "destination")] {
            let pixels = painted(&bare, &routed, colour);
            if !wanted {
                assert!(pixels < 3, "{mode:?} at {floor_y}: {pixels} {name} pixels for a pin that is out of view");
            } else if mode == ViewMode::Plan2d {
                // Seen from straight above nothing can stand in front of a puck.
                assert!(pixels > 300, "{mode:?} at {floor_y}: only {pixels} {name} pixels");
            }
        }
    }
}

#[test]
fn ghost_mode_blends_one_translucent_layer() {
    let Some(mut bench) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let mut scene = bench.scene(ViewMode::Oblique3d, 0.0);
    let mut cut_frame = scene.snapshot();
    cut_frame.opaque_clipped.clear();
    let (cut, cut_stats) =
        bench.gpu.validated(|| render_to_rgba(&bench.gpu, &mut bench.renderer, &cut_frame, &bench.target)).expect("no validation error").expect("readback");
    scene.set_cutaway_mode(CutawayMode::StackGhost);
    let (ghosted, ghost_stats, frame) = bench.shoot(&mut scene);
    assert!(!frame.ghost.is_empty());
    // Prepass + colour pass per ghost item.
    assert_eq!(ghost_stats.draw_calls, cut_stats.draw_calls + 2 * frame.ghost.len() as u32);
    let changed = differing(&cut, &ghosted, 3);
    assert!(changed > 3_000, "{changed} pixels changed");
    // One layer at 10 % can move a pixel by at most ~10 % of the range plus
    // rounding; stacked blending of overlapping walls and slabs would exceed it.
    let alpha = scene.theme().ghost_alpha;
    let limit = (255.0 * alpha).ceil() as u8 + 26;
    let over = cut.chunks_exact(4).zip(ghosted.chunks_exact(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(a, b)| a.abs_diff(*b) > limit)).count();
    assert!(over * 200 < changed, "{over} of {changed} changed pixels moved by more than one ghost layer");
}

#[test]
fn selecting_a_unit_tints_it() {
    let Some(mut bench) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let mut scene = bench.scene(ViewMode::Plan2d, 0.0);
    let (plain, _, _) = bench.shoot(&mut scene);
    assert!(scene.select_unit(Some(testkit::UNIT_TICKET_OFFICE)));
    let (tinted, _, frame) = bench.shoot(&mut scene);
    assert!(frame.highlight.is_some());
    let changed = differing(&plain, &tinted, 6);
    assert!((200..(W * H / 8) as usize).contains(&changed), "{changed} pixels changed");
}

#[test]
fn one_renderer_serves_several_scenes() {
    let Some(mut bench) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let mut first = bench.scene(ViewMode::Plan2d, 0.0);
    first.set_route(Some(testkit::plan_route(&bench.package, nodes::ENTRANCE, nodes::FOOD_COURT_2F)));
    bench.shoot(&mut first);
    // A second scene whose first ribbon has the same generation number.
    let mut second = bench.scene(ViewMode::Plan2d, 0.0);
    second.set_route(Some(testkit::plan_route(&bench.package, nodes::ENTRANCE, nodes::PLATFORM_B1)));
    let (shared, _, _) = bench.shoot(&mut second);

    let Some(mut fresh) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let (alone, _, _) = fresh.shoot(&mut second);
    assert!(differing(&shared, &alone, 2) < 40, "the second scene was drawn with the first scene's ribbon");
}

#[test]
fn legacy_package_with_baked_circulation_renders() {
    let Some(mut bench) = Bench::new(&StationOptions::legacy(), &GpuOptions::default()) else { return };
    let mut scene = bench.scene(ViewMode::Oblique3d, 6.0);
    scene.set_explode(1.5);
    let (rgba, stats, frame) = bench.shoot(&mut scene);
    assert!(frame.props.is_empty() && stats.instances == 0);
    assert!(count(&rgba, |p| !near(p, BACKDROP, 6)) > (W * H / 8) as usize);
    assert!(near(pixel(&rgba, 0, 0), BACKDROP, 1));
}

#[test]
fn frames_export_as_png() {
    let Some(mut bench) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let mut scene = bench.scene(ViewMode::Plan2d, 0.0);
    let frame = scene.snapshot();
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("knz-render-tests").join("plan.png");
    render_to_png(&bench.gpu, &mut bench.renderer, &frame, &bench.target, &path).expect("png");
    let bytes = std::fs::read(&path).expect("file");
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(u32::from_be_bytes(bytes[16..20].try_into().expect("width")), W);
    assert_eq!(u32::from_be_bytes(bytes[20..24].try_into().expect("height")), H);
}

/// The same frame through the OpenGL ES backend, where the machine has one.
#[test]
fn the_gles_backend_renders_the_same_frame() {
    let Some(mut gles) = Bench::new(&StationOptions::v1_2(), &GpuOptions::gles()) else { return };
    eprintln!("GLES adapter: {}", gles.gpu.describe());
    let mut scene = gles.scene(ViewMode::Oblique3d, 0.0);
    scene.set_route(Some(testkit::plan_route(&gles.package, nodes::ENTRANCE, nodes::PLATFORM_B1)));
    let (rgba, _, _) = gles.shoot(&mut scene);
    assert!(near(pixel(&rgba, 0, 0), BACKDROP, 1));
    assert!(count(&rgba, |p| !near(p, BACKDROP, 6)) > (W * H / 8) as usize);
    let ribbon = count(&rgba, is_route_blue);
    assert!(ribbon > 60, "{ribbon} pixels of route ribbon");

    // And it agrees with the primary backend, up to rasterisation differences.
    let Some(mut primary) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let (reference, _, _) = primary.shoot(&mut scene);
    let far_off = differing(&rgba, &reference, 40);
    assert!(far_off < (W * H / 25) as usize, "{far_off} pixels disagree between backends");

    // The plan, whose outlines are instanced quads, as WebGL2 draws them.
    let mut plan = gles.scene(ViewMode::Plan2d, 0.0);
    let (on_gles, _, _) = gles.shoot(&mut plan);
    let (on_primary, _, _) = primary.shoot(&mut plan);
    let far_off = differing(&on_gles, &on_primary, 40);
    assert!(far_off < (W * H / 100) as usize, "{far_off} plan pixels disagree between backends");
    assert!(ink(&on_gles, 0x657678) > 500, "outlines on GLES");
}

/// Outline segments of the frame's plan with one end in front of the near
/// plane and the other behind it.
fn segments_through_the_near_plane(bench: &Bench, frame: &FrameSnapshot) -> usize {
    let Some(plan) = &frame.plan else { return 0 };
    let plans = &bench.assets.plans;
    let behind = |xz: [f32; 2], y: f32| frame.camera.view_proj.project(knz_scene::math::vec3(xz[0], y, xz[1]))[2] < 0.0;
    let floors = plan.floors.iter().map(|d| (&plans.floors[d.floor], d.y)).chain([(&plans.shell, plan.shell_y)]);
    floors.flat_map(|(floor, y)| floor.segments.iter().map(move |s| (s, y))).filter(|(s, y)| behind(s.a, *y) != behind(s.b, *y)).count()
}

#[test]
fn outlines_through_the_near_plane_hold_while_the_lens_flattens() {
    // Mid-switch from a close oblique view to the plan: once tilt enters the
    // cross-fade band, the plan draws while the lens is still perspective, so
    // outlines run behind the eye and must be clipped before the divide.
    let Some(mut primary) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let mut gles = Bench::new(&StationOptions::v1_2(), &GpuOptions::gles());
    for tilt in [TILT_3D, 1.15, 1.35] {
        let mut scene = primary.scene(ViewMode::Oblique3d, 0.0);
        scene.camera_mut().fly_to(None, None, None, Some(14.0), Some(4.0), Some(tilt));
        scene.settle();
        scene.set_mode(ViewMode::Plan2d);
        // Step until the tilt cross-fade brings the 2D plan in while the lens is still perspective.
        let mut frame = scene.snapshot();
        for _ in 0..60 {
            scene.tick(1.0 / 60.0);
            frame = scene.snapshot();
            if frame.plan.as_ref().is_some_and(|p| p.alpha >= 0.25) {
                break;
            }
        }
        let lens = scene.camera().rig().lens;
        assert!(lens > 0.25 && lens < 1.0, "tilt {tilt}: lens {lens} mid-switch");
        assert!(frame.plan.is_some(), "the plan draws during the switch");
        assert!(segments_through_the_near_plane(&primary, &frame) > 0, "tilt {tilt}: no outline reaches behind the eye");
        let render = |bench: &mut Bench, f: &FrameSnapshot| {
            bench.gpu.validated(|| render_to_rgba(&bench.gpu, &mut bench.renderer, f, &bench.target)).expect("no validation error").expect("readback").0
        };
        let rgba = render(&mut primary, &frame);
        let no_plan = FrameSnapshot { plan: None, ..frame.clone() };
        let base = render(&mut primary, &no_plan);
        // The blended plan visibly contributes without smearing twisted quads across the backdrop.
        assert!(differing(&rgba, &base, 2) > 50, "tilt {tilt}: plan did not visibly blend");
        let backdrop_smear = differing(&rgba, &base, 40);
        assert!(backdrop_smear < (W * H / 4) as usize, "tilt {tilt}: {backdrop_smear} pixels strongly shifted");
        if let Some(gles) = &mut gles {
            let far_off = differing(&render(gles, &frame), &rgba, 40);
            assert!(far_off < (W * H / 100) as usize, "tilt {tilt}: {far_off} pixels disagree between backends");
        }
    }
}

#[test]
fn dense_plan_overview_lod_skips_detail_segments_when_zoomed_out() {
    let Some(mut bench) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    // Build a dense 2D plan (> 1024 segments) with half structural and half detail segments.
    let active = bench.assets.floors.iter().position(|f| f.ordinal == 0).unwrap();
    let mut dense = bench.assets.plans.floors[active].clone();
    let base_count = dense.segments.len();
    dense.detail_segment_start = 1000;
    let sample_seg = dense.segments[0];
    dense.segments.resize(2000, sample_seg);
    assert!(base_count < 2000);
    bench.renderer.install_plan(&bench.gpu, active, dense);

    let mut scene = bench.scene(ViewMode::Plan2d, 0.0);
    // Zoomed in (mpp = 40 / 400 = 0.10 <= 0.35): draws all 2000 segments.
    scene.camera_mut().fly_to(Some(0.0), Some(0.0), None, Some(40.0), None, None);
    let (_, close_stats, _) = bench.shoot(&mut scene);

    // Zoomed out (mpp = 220 / 400 = 0.55 > 0.35): skips segments[1000..2000] = 1000 segments = 2000 triangles!
    scene.camera_mut().fly_to(Some(0.0), Some(0.0), None, Some(220.0), None, None);
    let (_, far_stats, _) = bench.shoot(&mut scene);

    assert_eq!(close_stats.triangles - far_stats.triangles, 2000, "overview LOD drops fine detail segments: close={close_stats:?}, far={far_stats:?}");
}

#[test]
fn the_next_maneuver_carries_a_white_arrowhead_ahead_and_none_behind() {
    let Some(mut bench) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let mut scene = bench.scene(ViewMode::Plan2d, 0.0);
    let route = testkit::plan_route(&bench.package, nodes::ENTRANCE, nodes::PLATFORM_3F);
    // A maneuver a few metres along the ribbon on the ground floor.
    let cue_m = route.points.iter().map(|p| p.dist_m).find(|&d| d > 6.0).expect("a ground-floor stretch");
    scene.set_route(Some(route));
    scene.frame_route();
    let (bare, bare_stats, _) = bench.shoot(&mut scene);
    scene.set_route_cue(Some(cue_m));
    let (cued, cued_stats, frame) = bench.shoot(&mut scene);
    assert_eq!(frame.route.as_ref().unwrap().cue_along_m, cue_m);
    assert_eq!(cued_stats.draw_calls, bare_stats.draw_calls, "the arrowhead is drawn in the ribbon's own pass");
    // Blue ribbon turned white: the arrowhead.
    let whitened = bare.chunks_exact(4).zip(cued.chunks_exact(4)).filter(|(a, b)| is_route_blue([a[0], a[1], a[2]]) && b[0] > 200 && b[1] > 200).count();
    assert!(whitened > 12, "{whitened} pixels of arrowhead");
    // Once walked past, the maneuver carries no arrowhead.
    scene.set_route_progress(cue_m + 30.0);
    scene.set_route_cue(None);
    let (walked_bare, _, _) = bench.shoot(&mut scene);
    scene.set_route_cue(Some(cue_m));
    let (walked_cued, _, _) = bench.shoot(&mut scene);
    assert_eq!(differing(&walked_bare, &walked_cued, 2), 0, "an arrowhead on a walked stretch");
}

#[test]
fn an_accuracy_halo_tints_the_floor_in_one_draw_and_fades_out() {
    use knz_scene::nav_camera::{halo_alpha, HALO_MAX_ALPHA};
    use knz_scene::PositionHalo;
    let Some(mut bench) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let mut scene = bench.scene(ViewMode::Plan2d, 0.0);
    let floor = scene.active_floor();
    let level = bench.assets.floors[floor].level;
    let b = bench.assets.bounds;
    let (east, north) = ((b.min.x + b.max.x) * 0.5, -(b.min.z + b.max.z) * 0.5);
    let (bare, bare_stats, _) = bench.shoot(&mut scene);
    let halo = PositionHalo { enu: [east, north, 0.0], level: Some(level), radius_m: 8.0, alpha: halo_alpha(8.0, 1), stale: false };
    assert_eq!(halo.alpha, HALO_MAX_ALPHA);
    scene.set_position_halo(Some(halo));
    let (haloed, halo_stats, frame) = bench.shoot(&mut scene);
    assert_eq!(halo_stats.draw_calls, bare_stats.draw_calls + 1, "one draw, no buffers");
    assert!(frame.halo.is_some());
    // Bluer: red falls further than blue, towards `#1A73E8`.
    let blueness = |p: &[u8]| i16::from(p[2]) - i16::from(p[0]);
    let tinted = bare.chunks_exact(4).zip(haloed.chunks_exact(4)).filter(|(a, b)| blueness(b) > blueness(a) + 6).count();
    assert!(tinted > 500, "{tinted} pixels tinted towards the route blue");
    // Its centre is projected where the raw estimate is.
    let centre = frame.camera.project(frame.halo.unwrap().center);
    let (before, after) = (pixel(&bare, centre.x as u32, centre.y as u32), pixel(&haloed, centre.x as u32, centre.y as u32));
    assert!(blueness(&after) > blueness(&before) + 6, "the centre {before:?} → {after:?}");
    // A confident fix fades it away entirely: no draw at all.
    scene.set_position_halo(Some(PositionHalo { radius_m: 1.0, alpha: halo_alpha(1.0, 3), ..halo }));
    let (confident, confident_stats, frame) = bench.shoot(&mut scene);
    assert!(frame.halo.is_none() && confident_stats.draw_calls == bare_stats.draw_calls);
    assert_eq!(differing(&bare, &confident, 1), 0);
}

#[test]
fn plan_prepass_prevents_double_darkening_on_overlapping_imdf_layers_mid_tilt() {
    let Some(mut bench) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let mut scene = bench.scene(ViewMode::Oblique3d, 0.0);
    scene.set_cutaway_mode(CutawayMode::SingleFloor);
    // Drive exact mid-tilt (tau = 0.5) where 3D massing is 100% opaque and plan cross-fades via plan_prepass + Equal.
    let target_tilt = 0.5 * TILT_3D;
    let dt = target_tilt - scene.camera().rig().tilt;
    scene.gesture(W as f32 * 0.5, H as f32 * 0.5, 0.0, 0.0, 1.0, 0.0, dt);
    let mid = scene.snapshot();
    let plan = mid.plan.as_ref().expect("plan draws during mid-tilt cross-fade");
    assert!(plan.alpha > 0.1 && plan.alpha < 0.9, "mid-tilt plan alpha {}", plan.alpha);

    let render = |bench: &mut Bench, frame: &FrameSnapshot| {
        bench.gpu.validated(|| render_to_rgba(&bench.gpu, &mut bench.renderer, frame, &bench.target)).expect("no validation error").expect("readback")
    };
    let (blended, blended_stats) = render(&mut bench, &mid);
    let (base, _) = render(&mut bench, &FrameSnapshot { plan: None, ..mid.clone() });
    let mut opaque_plan = mid.clone();
    opaque_plan.plan.as_mut().unwrap().alpha = 1.0;
    opaque_plan.opaque.clear();
    opaque_plan.opaque_clipped.clear();
    opaque_plan.props.clear();
    opaque_plan.glass.clear();
    let (pure_plan, _) = render(&mut bench, &opaque_plan);

    // Every pixel where both the 3D slab and 2D plan overlap must match single-pass alpha blending
    // (never double-blended across Venue + Building + Level + Unit + Fixture layers).
    assert!(blended_stats.draw_calls > mid.opaque.len() as u32, "plan_prepass + plan_color ran");
    let a = plan.alpha;
    let mut compared = 0usize;
    let mut double_blended = 0usize;
    for ((b, p), m) in base.chunks_exact(4).zip(pure_plan.chunks_exact(4)).zip(blended.chunks_exact(4)) {
        let (b, p, m) = ([b[0], b[1], b[2]], [p[0], p[1], p[2]], [m[0], m[1], m[2]]);
        // Skip backdrop and pixels where 3D walls stand in front of the plan (unchanged from base).
        if near(p, BACKDROP, 2) || near(b, p, 12) || near(m, b, 2) {
            continue;
        }
        compared += 1;
        // In linear-light sRGB, single-blend lies strictly between base and pure_plan at factor ~a;
        // double-darkening would overshoot past (1 - (1-a)^2).
        let single_ok = (0..3).all(|c| {
            let lo = b[c].min(p[c]);
            let hi = b[c].max(p[c]);
            let expect = f32::from(b[c]) * (1.0 - a) + f32::from(p[c]) * a;
            let got = f32::from(m[c]);
            got >= f32::from(lo) - 6.0 && got <= f32::from(hi) + 6.0 && (got - expect).abs() < 26.0
        });
        if !single_ok {
            double_blended += 1;
        }
    }
    assert!(compared > 500, "compared only {compared} overlapping slab/plan pixels");
    assert!(double_blended * 20 < compared, "{double_blended} of {compared} pixels deviated from single-pass blend");
}

#[test]
fn fs_lit_clip_cuts_upward_connector_at_head_height_and_caps_route_with_arrowhead() {
    let Some(mut bench) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let mut scene = bench.scene(ViewMode::Oblique3d, 0.0);
    scene.set_cutaway_mode(CutawayMode::SingleFloor);
    let route = knz_scene::testkit::plan_route(&bench.package, nodes::ENTRANCE, nodes::PLATFORM_3F);
    scene.set_route(Some(route));
    scene.frame_station();
    scene.settle();
    let clipped_frame = scene.snapshot();
    assert!(!clipped_frame.opaque_clipped.is_empty(), "upward connectors from 1F must use opaque_clipped");
    assert!((clipped_frame.clip_y - 1.8).abs() < 1e-4, "clip_y = {}", clipped_frame.clip_y);
    assert!(clipped_frame.route.as_ref().unwrap().upward_cut_along_m >= 0.0, "upward route cut carries arrowhead");

    // Comparing against an unclipped clip_y = 100.0 proves fs_lit_clip actively discards pixels above +1.8 m.
    let mut unclipped_frame = clipped_frame.clone();
    unclipped_frame.clip_y = 100.0;
    let render = |bench: &mut Bench, frame: &FrameSnapshot| {
        bench.gpu.validated(|| render_to_rgba(&bench.gpu, &mut bench.renderer, frame, &bench.target)).expect("no validation error").expect("readback").0
    };
    let clipped_px = render(&mut bench, &clipped_frame);
    let unclipped_px = render(&mut bench, &unclipped_frame);
    let discarded = differing(&clipped_px, &unclipped_px, 6);
    assert!(discarded > 40, "expected fs_lit_clip to discard upper connector pixels above +1.8 m, diff={discarded}");
}

fn grounded() -> StationOptions {
    StationOptions { ground: true, ..StationOptions::v1_2() }
}

/// Pixels inside `[x0, x1) × [y0, y1)` that differ by more than `threshold`.
fn differing_in(a: &[u8], b: &[u8], [x0, y0, x1, y1]: [u32; 4], threshold: u8) -> usize {
    (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|&(x, y)| !near(pixel(a, x, y), pixel(b, x, y), threshold)).count()
}

#[test]
fn the_background_plan_paints_under_the_station_and_recedes_off_street_level() {
    let Some(mut bench) = Bench::new(&grounded(), &GpuOptions::default()) else { return };
    let Some(mut plain) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let area = (W * H) as usize;
    let (rgba, stats, frame) = bench.shoot(&mut bench.scene(ViewMode::Plan2d, 0.0));
    let (base, base_stats, _) = plain.shoot(&mut plain.scene(ViewMode::Plan2d, 0.0));
    assert!(frame.opaque.is_empty(), "plan view draws the background plan, not the streetscape");
    // The underlay's fills and outlines are two more draws.
    assert_eq!(stats.draw_calls, base_stats.draw_calls + 2);
    // Around the station the open parcel replaces the backdrop...
    let parcel = 0xf3f1ec;
    assert!(ink(&rgba, parcel) * 50 > area, "open parcel covers {} pixels", ink(&rgba, parcel));
    assert_eq!(ink(&base, parcel), 0);
    // ...and under it nothing changes: the shell and the storey paint over the streets.
    let centre = [W / 2 - 80, H / 2 - 40, W / 2 + 80, H / 2 + 40];
    assert_eq!(differing_in(&rgba, &base, centre, 0), 0);

    // Below street level the background keeps 45% of its colour, blended into
    // the backdrop. The alabaster parcel sits a hair off the backdrop, so the
    // sidewalk carries the check.
    let sidewalk = 0xedeae4;
    assert!(ink(&rgba, sidewalk) * 50 > area, "sidewalk covers {} pixels", ink(&rgba, sidewalk));
    let (receded, _, _) = bench.shoot(&mut bench.scene(ViewMode::Plan2d, -6.0));
    let backdrop = Theme::STA_NAVI.backdrop;
    let faded = knz_scene::palette::Srgb(sidewalk).linear();
    let faded: [u8; 3] =
        std::array::from_fn(|i| knz_scene::palette::linear_to_srgb(backdrop[i] + (faded[i] - backdrop[i]) * knz_scene::plan::CONTEXT_RECEDED_CLARITY));
    // Exact matches: the receded deck lands a step from the full sidewalk.
    let exact = |rgba: &[u8], rgb: u32| count(rgba, |p| p == srgb(rgb));
    assert!(exact(&receded, sidewalk) * 1000 < area, "only antialiased edges match the full sidewalk");
    assert!(count(&receded, |p| near(p, faded, 1)) * 50 > area, "receded sidewalk {faded:?}");
    assert!(exact(&receded, parcel) * 1000 < area, "the parcel recedes too");

    // Dark: the twilight indigo-slate parcel, shared with Kanizu.
    let mut scene = bench.scene(ViewMode::Plan2d, 0.0);
    scene.set_theme(Theme::STA_NAVI_DARK);
    let (dark, _, _) = bench.shoot(&mut scene);
    let mut scene = plain.scene(ViewMode::Plan2d, 0.0);
    scene.set_theme(Theme::STA_NAVI_DARK);
    let (dark_base, _, _) = plain.shoot(&mut scene);
    assert!(ink(&dark, 0x1e2430) * 50 > area);
    assert_eq!(ink(&dark_base, 0x1e2430), 0);
}

#[test]
fn the_streetscape_renders_in_3d_and_never_over_a_lone_basement() {
    let Some(mut bench) = Bench::new(&grounded(), &GpuOptions::default()) else { return };
    let Some(mut plain) = Bench::new(&StationOptions::v1_2(), &GpuOptions::default()) else { return };
    let area = (W * H) as usize;
    let (rgba, stats, frame) = bench.shoot(&mut bench.scene(ViewMode::Oblique3d, 0.0));
    let (base, base_stats, _) = plain.shoot(&mut plain.scene(ViewMode::Oblique3d, 0.0));
    let ground = bench.assets.ground_meshes.clone();
    let drawn = frame.opaque.iter().filter(|d| ground.contains(&d.mesh)).count();
    assert!(drawn > 0 && stats.draw_calls as usize >= base_stats.draw_calls as usize + drawn);
    assert!(differing(&rgba, &base, 8) * 10 > area, "the streets show around the station");
    // Dark: drawn, and no daylight glare left on the streets.
    let mut scene = bench.scene(ViewMode::Oblique3d, 0.0);
    scene.set_theme(Theme::STA_NAVI_DARK);
    let (dark, _, _) = bench.shoot(&mut scene);
    assert!(count(&dark, |p| p.iter().all(|&c| c > 200)) * 200 < area, "a dark frame without bright streets");
    // B1F with the storeys above cut away: exactly the frame without background maps.
    let (lone, _, frame) = bench.shoot(&mut bench.scene(ViewMode::Oblique3d, -6.0));
    let (lone_base, _, _) = plain.shoot(&mut plain.scene(ViewMode::Oblique3d, -6.0));
    assert!(!frame.opaque.iter().any(|d| ground.contains(&d.mesh)));
    assert!(frame.buildings.is_empty());
    assert_eq!(differing(&lone, &lone_base, 0), 0);
}

#[test]
fn rising_lod1_buildings_emerge_in_light_and_dark_with_radial_distance_haze() {
    let Some(mut bench) = Bench::new(&grounded(), &GpuOptions::default()) else { return };
    // Build a matching grounded package whose context plan has no `height_m` (2D footprints only).
    let mut no_height_fixture = knz_scene::testkit::synthetic_station(&grounded());
    {
        let (_, bytes) = no_height_fixture.texts.iter_mut().find(|(n, _)| n == "context/plan.geojson").expect("context plan");
        let text = String::from_utf8(bytes.clone()).expect("utf8").replace("\"height_m\"", "\"ignored_height_m\"");
        *bytes = text.into_bytes();
    }
    let no_height_pkg =
        std::sync::Arc::new(knz_core::LoadedPackage::from_vec(no_height_fixture.build(), &knz_core::OpenOptions::default()).expect("open heightless"));
    let no_height_assets = std::sync::Arc::new(SceneAssets::from_package(&no_height_pkg, &SceneOptions::default()).expect("assets"));
    assert!(no_height_assets.building_meshes.is_empty());
    let mut no_height_renderer = Renderer::new(&bench.gpu, FORMAT, RendererOptions::default());
    no_height_renderer.upload(&bench.gpu, &no_height_assets);
    let no_height_target = Offscreen::new(&bench.gpu, W, H, FORMAT, no_height_renderer.options().sample_count);

    let shoot_no_height = |gpu: &Gpu, scene: &mut Scene, renderer: &mut Renderer| {
        let frame = scene.snapshot();
        let (rgba, stats) = gpu.validated(|| render_to_rgba(gpu, renderer, &frame, &no_height_target)).expect("no validation error").expect("readback");
        (rgba, stats, frame)
    };
    let make_no_height_scene = |mode: ViewMode, theme: Theme| {
        let mut s = Scene::new(no_height_assets.clone(), W, H);
        s.set_theme(theme);
        s.set_mode(mode);
        s.set_active_floor(no_height_assets.floor_at(0.0).unwrap());
        s.frame_station();
        s.settle();
        s
    };

    // 1. Pure 2D: buildings sit flush (building_rise == 0, 0 building draws), matching 2D-only bundle.
    let (flat_with, _, flat_frame) = bench.shoot(&mut bench.scene(ViewMode::Plan2d, 0.0));
    let (flat_without, _, _) = shoot_no_height(&bench.gpu, &mut make_no_height_scene(ViewMode::Plan2d, Theme::STA_NAVI), &mut no_height_renderer);
    assert_eq!(flat_frame.building_rise, 0.0);
    assert!(flat_frame.buildings.is_empty());
    assert_eq!(differing(&flat_with, &flat_without, 0), 0, "pure 2D must match 2D-only footprints pixel for pixel");

    // 2. Settled 3D Light & Dark: buildings rise to full height (prepass + color draws) and visibly render.
    for theme in [Theme::STA_NAVI, Theme::STA_NAVI_DARK] {
        let mut s_with = bench.scene(ViewMode::Oblique3d, 0.0);
        s_with.set_theme(theme);
        let (px_with, stats_with, frame_with) = bench.shoot(&mut s_with);
        let (px_without, stats_without, _) = shoot_no_height(&bench.gpu, &mut make_no_height_scene(ViewMode::Oblique3d, theme), &mut no_height_renderer);
        assert_eq!(frame_with.building_rise, 1.0);
        assert!(!frame_with.buildings.is_empty());
        assert!(
            stats_with.draw_calls >= stats_without.draw_calls + (frame_with.buildings.len() as u32) * 2,
            "expected prepass + color draw per building chunk: with={}, without={}, chunks={}",
            stats_with.draw_calls,
            stats_without.draw_calls,
            frame_with.buildings.len()
        );
        let changed = differing(&px_with, &px_without, 4);
        assert!(changed > 400, "{theme:?}: rising buildings should visibly shade pixels (changed={changed})");

        // Mid-tilt (`building_rise` in (0, 1)): differs from both heightless and full-height 3D.
        let mut mid_frame = frame_with.clone();
        mid_frame.building_rise = 0.45;
        let (px_mid, _) =
            bench.gpu.validated(|| render_to_rgba(&bench.gpu, &mut bench.renderer, &mid_frame, &bench.target)).expect("no validation error").expect("readback");
        assert!(differing(&px_mid, &px_with, 4) > 100, "{theme:?}: mid-rise height should differ from full height");
        assert!(differing(&px_mid, &px_without, 4) > 100, "{theme:?}: mid-rise height should differ from flat ground");
    }

    // 3. Soft radial distance haze: fades outer streetscape toward backdrop while leaving indoor station untouched.
    let mut s_haze = bench.scene(ViewMode::Oblique3d, 0.0);
    let (hazy, _, hazy_frame) = bench.shoot(&mut s_haze);
    assert!(hazy_frame.haze_outer_half[0] > 0.0 && hazy_frame.haze_outer_half[1] > 0.0);
    let mut crisp_frame = hazy_frame.clone();
    crisp_frame.haze_outer_half = [0.0, 0.0];
    let (crisp, _) =
        bench.gpu.validated(|| render_to_rgba(&bench.gpu, &mut bench.renderer, &crisp_frame, &bench.target)).expect("no validation error").expect("readback");
    // Outer margin changes smoothly toward backdrop...
    let outer_diff = differing(&hazy, &crisp, 4);
    assert!(outer_diff > 500, "radial distance haze must dissolve outer streetscape margin (diff={outer_diff})");
    // ...while the indoor station core stays 100% crisp and untouched.
    let centre = [W / 2 - 60, H / 2 - 30, W / 2 + 60, H / 2 + 30];
    assert_eq!(differing_in(&hazy, &crisp, centre, 0), 0, "radial haze must never affect indoor station massing");
}

#[test]
fn static_buildings_sightline_ghost_preserves_height_and_keeps_station_and_route_clear() {
    let Some(gpu) = acquire(&GpuOptions::default()) else { return };
    let geo = knz_core::testkit::Geo::default();
    let rect_feature = |surface_kind: &str, base_z: f64, height: f64, max_ord: Option<i32>, e0: f64, n0: f64, e1: f64, n1: f64| {
        let pt = |e: f64, n: f64| {
            let (lon, lat) = geo.lon_lat(e, n);
            format!("[{lon:.8},{lat:.8}]")
        };
        let ring = format!("[{},{},{},{},{}]", pt(e0, n0), pt(e1, n0), pt(e1, n1), pt(e0, n1), pt(e0, n0));
        let ord_prop = max_ord.map_or(String::new(), |o| format!(",\"host_floor_max_ordinal\":{o}"));
        format!(
            "{{\"type\":\"Feature\",\"properties\":{{\"surface_kind\":\"{surface_kind}\",\"base_z_m\":{base_z},\"height_m\":{height}{ord_prop}}},\"geometry\":{{\"type\":\"Polygon\",\"coordinates\":[{ring}]}}}}"
        )
    };

    // Helper to build a grounded station with custom building features replacing the defaults.
    let build_scene_gpu = |extra_features: &[String]| {
        let mut fixture = knz_scene::testkit::synthetic_station(&grounded());
        {
            let (_, bytes) = fixture.texts.iter_mut().find(|(n, _)| n == "context/plan.geojson").expect("context plan");
            // Disable default neighbor_buildings so we test exact foreground, flank & background towers cleanly.
            let mut text = String::from_utf8(bytes.clone()).expect("utf8").replace("\"height_m\"", "\"ignored_height_m\"");
            if !extra_features.is_empty() {
                let marker = "\"features\":[";
                let at = text.find(marker).expect("features array") + marker.len();
                let extra = extra_features.join(",");
                text.insert_str(at, &format!("{extra},"));
            }
            *bytes = text.into_bytes();
        }
        let pkg = std::sync::Arc::new(knz_core::LoadedPackage::from_vec(fixture.build(), &knz_core::OpenOptions::default()).expect("open"));
        let assets = std::sync::Arc::new(SceneAssets::from_package(&pkg, &SceneOptions::default()).expect("assets"));
        let mut renderer = Renderer::new(&gpu, FORMAT, RendererOptions::default());
        renderer.upload(&gpu, &assets);
        (pkg, assets, renderer)
    };

    // Mean absolute RGB channel delta inside `rect`, used to verify frosted translucency vs solid occlusion.
    let mean_rgb_delta = |a: &[u8], b: &[u8], rect: [u32; 4]| -> f64 {
        let (mut sum, mut n) = (0u64, 0u64);
        for y in rect[1]..rect[3] {
            for x in rect[0]..rect[2] {
                let pa = pixel(a, x, y);
                let pb = pixel(b, x, y);
                sum += u64::from(pa[0].abs_diff(pb[0])) + u64::from(pa[1].abs_diff(pb[1])) + u64::from(pa[2].abs_diff(pb[2]));
                n += 3;
            }
        }
        if n == 0 {
            0.0
        } else {
            sum as f64 / n as f64
        }
    };

    // Default azimuth = 0 looks North (-Z) from South (+Z):
    // - Foreground tower at south (north = -75..-45, i.e. world z = +45..+75), height 140 m:
    //   stands directly between the camera eye and the station!
    // - Background tower at north (north = +55..+95, i.e. world z = -95..-55), height 140 m:
    //   stands directly BEHIND the station!
    // - Flanking tower east-northeast (east = +55..+80, north = +55..+85), height 90 m:
    //   strictly in-viewport yet outside both station box and corridor sightline!
    // - Host crown over the station (north = -15..+15, base_z = 12 m, height = 80 m).
    let fg_tower = rect_feature("neighbor_building", 0.0, 140.0, None, -18.0, -75.0, 18.0, -45.0);
    let bg_tower = rect_feature("neighbor_building", 0.0, 140.0, None, -25.0, 55.0, 25.0, 95.0);
    let flank_tower = rect_feature("neighbor_building", 0.0, 90.0, None, 55.0, 55.0, 80.0, 85.0);
    let host_crown = rect_feature("host_building", 12.0, 80.0, Some(2), -20.0, -15.0, 20.0, 15.0);

    let (_, base_assets, mut base_renderer) = build_scene_gpu(&[]);
    let (fg_bg_pkg, fg_bg_assets, mut fg_bg_renderer) = build_scene_gpu(&[fg_tower, bg_tower.clone(), flank_tower.clone(), host_crown]);
    let (_, bg_only_assets, mut bg_only_renderer) = build_scene_gpu(&[bg_tower, flank_tower]);
    let target = Offscreen::new(&gpu, W, H, FORMAT, RendererOptions::default().sample_count);

    let shoot = |pkg: Option<&Arc<LoadedPackage>>, assets: &Arc<SceneAssets>, renderer: &mut Renderer, theme: Theme, cutaway: CutawayMode, az: f32| {
        let mut s = Scene::new(assets.clone(), W, H);
        s.set_theme(theme);
        s.set_cutaway_mode(cutaway);
        s.set_mode(ViewMode::Oblique3d);
        s.set_active_floor(assets.floor_at(0.0).unwrap());
        if let Some(pkg) = pkg {
            s.set_route(Some(knz_scene::testkit::plan_route(pkg, nodes::ENTRANCE, nodes::PLATFORM_3F)));
        }
        s.frame_station();
        s.camera_mut().fly_to(None, None, None, None, Some(az), None);
        s.settle();
        let frame = s.snapshot();
        let (rgba, stats) = gpu.validated(|| render_to_rgba(&gpu, renderer, &frame, &target)).expect("no validation error").expect("readback");
        (rgba, stats, frame)
    };

    for theme in [Theme::STA_NAVI, Theme::STA_NAVI_DARK] {
        let (px_base, _, _) = shoot(None, &base_assets, &mut base_renderer, theme, CutawayMode::SingleFloor, 0.0);
        let (px_fg_bg, _, frame_fg_bg) = shoot(Some(&fg_bg_pkg), &fg_bg_assets, &mut fg_bg_renderer, theme, CutawayMode::SingleFloor, 0.0);
        let (px_bg_only, _, _) = shoot(Some(&fg_bg_pkg), &bg_only_assets, &mut bg_only_renderer, theme, CutawayMode::SingleFloor, 0.0);

        // SingleFloor hides host_buildings completely.
        assert!(frame_fg_bg.host_buildings.is_empty(), "{theme:?}: SingleFloor must emit 0 host_buildings");

        // Positive control: disable sightline ghosting so the foreground 140 m tower renders solid in Slot A.
        let mut solid_fg = frame_fg_bg.clone();
        solid_fg.bldg_protect_box = [0.0, 0.0, -1.0, -1.0];
        solid_fg.bldg_protect_params[3] = 0.0;
        let (px_solid_fg, _) = gpu.validated(|| render_to_rgba(&gpu, &mut fg_bg_renderer, &solid_fg, &target)).expect("no validation error").expect("readback");

        // 1. Foreground 140 m tower fades cleanly to frosted glass (Slot B) over the station core + route:
        //    mean colour shift vs no-fg-tower is dramatically lower than solid Slot A occlusion, while
        //    the translucent glass itself remains subtly visible (not vanished or vertically crushed).
        let station_core = [W / 2 - 70, H / 2 - 35, W / 2 + 70, H / 2 + 35];
        let delta_ghost = mean_rgb_delta(&px_fg_bg, &px_bg_only, station_core);
        let delta_solid = mean_rgb_delta(&px_solid_fg, &px_bg_only, station_core);
        assert!(
            delta_solid > 12.0,
            "{theme:?}: positive control failed — solid 140 m foreground tower should strongly occlude station core (delta_solid={delta_solid:.2})"
        );
        assert!(
            delta_ghost < delta_solid * 0.45,
            "{theme:?}: Slot B frosted foreground tower must leave station core & route clearly legible (delta_ghost={delta_ghost:.2}, delta_solid={delta_solid:.2})"
        );
        assert!(
            delta_ghost > 0.8,
            "{theme:?}: Slot B frosted foreground tower should still render subtle architectural glass at full static height (delta_ghost={delta_ghost:.2})"
        );

        // 2. Static height invariance: the foreground 140 m tower's upper shaft stays at full static height
        //    (never ducked below the sightline!), AND rotating 180° flips roles cleanly with zero height change.
        let fg_upper_rect = [W / 2 - 30, 8, W / 2 + 30, H / 4];
        let fg_spire_pixels = differing_in(&px_fg_bg, &px_bg_only, fg_upper_rect, 2);
        assert!(
            fg_spire_pixels > 100,
            "{theme:?}: foreground 140 m tower must stay at full static height (never vertically ducked); spire pixels={fg_spire_pixels}, rect={fg_upper_rect:?}"
        );

        // 3. Background 140 m tower behind the station AND flanking 80 m tower outside the sightline
        //    both stay 100% solid at full height in Slot A (non-vacuous + bit-identical to protection OFF).
        let upper_skyline = [W / 2 - 140, 0, W / 2 + 140, H / 2 - 40];
        let bg_pixels = differing_in(&px_bg_only, &px_base, upper_skyline, 12);
        assert!(bg_pixels > 800, "{theme:?}: background 140 m tower must stay full height and solid (bg_pixels={bg_pixels})");
        let flank_pt = frame_fg_bg.camera.project(knz_scene::math::vec3(67.5, 12.0, -55.0));
        let flank_rect = [
            (flank_pt.x.floor() as i32 - 14).clamp(0, W as i32) as u32,
            (flank_pt.y.floor() as i32 - 14).clamp(0, H as i32) as u32,
            (flank_pt.x.ceil() as i32 + 14).clamp(0, W as i32) as u32,
            (flank_pt.y.ceil() as i32 + 14).clamp(0, H as i32) as u32,
        ];
        assert!(
            flank_rect[2] > flank_rect[0] + 8 && flank_rect[3] > flank_rect[1] + 8,
            "{theme:?}: flank_rect must project non-vacuously inside viewport, got {flank_rect:?}"
        );
        let flank_visible = differing_in(&px_fg_bg, &px_base, flank_rect, 8);
        assert!(flank_visible > 80, "{theme:?}: flanking tower must visibly render inside flank_rect (visible={flank_visible})");
        assert_eq!(differing_in(&px_fg_bg, &px_solid_fg, flank_rect, 1), 0, "{theme:?}: flanking tower outside sightline must stay 100% solid in Slot A");

        // Verify orbit role swap (azimuth = PI): the south tower (now BEHIND the station) renders visibly,
        // 100% solid, and bit-identical to protection-OFF!
        let (px_orbited_base, _, _) = shoot(None, &base_assets, &mut base_renderer, theme, CutawayMode::SingleFloor, std::f32::consts::PI);
        let (px_orbited, _, frame_orbited) = shoot(Some(&fg_bg_pkg), &fg_bg_assets, &mut fg_bg_renderer, theme, CutawayMode::SingleFloor, std::f32::consts::PI);
        let mut orbited_solid = frame_orbited.clone();
        orbited_solid.bldg_protect_box = [0.0, 0.0, -1.0, -1.0];
        orbited_solid.bldg_protect_params[3] = 0.0;
        let (px_orbited_solid, _) =
            gpu.validated(|| render_to_rgba(&gpu, &mut fg_bg_renderer, &orbited_solid, &target)).expect("no validation error").expect("readback");
        let south_now_bg_pt = frame_orbited.camera.project(knz_scene::math::vec3(0.0, 12.0, 45.0));
        let south_now_bg_rect = [
            (south_now_bg_pt.x.floor() as i32 - 16).clamp(0, W as i32) as u32,
            (south_now_bg_pt.y.floor() as i32 - 12).clamp(0, H as i32) as u32,
            (south_now_bg_pt.x.ceil() as i32 + 16).clamp(0, W as i32) as u32,
            (south_now_bg_pt.y.ceil() as i32 + 12).clamp(0, H as i32) as u32,
        ];
        assert!(
            south_now_bg_rect[2] > south_now_bg_rect[0] + 8 && south_now_bg_rect[3] > south_now_bg_rect[1] + 8,
            "{theme:?}: south_now_bg_rect must project non-vacuously inside viewport, got {south_now_bg_rect:?}"
        );
        let south_bg_visible = differing_in(&px_orbited, &px_orbited_base, south_now_bg_rect, 8);
        assert!(south_bg_visible > 80, "{theme:?}: after 180° orbit, south tower must visibly render inside south_now_bg_rect (visible={south_bg_visible})");
        assert_eq!(
            differing_in(&px_orbited, &px_orbited_solid, south_now_bg_rect, 1),
            0,
            "{theme:?}: after 180° orbit, south tower is behind station and must stay 100% solid at identical height"
        );

        if theme == Theme::STA_NAVI {
            // Measure peak sRGB contrast of background tower facade vs Light backdrop (#F1F0EC).
            let mut max_delta = 0u8;
            for y in upper_skyline[1]..upper_skyline[3] {
                for x in upper_skyline[0]..upper_skyline[2] {
                    let a = pixel(&px_bg_only, x, y);
                    let b = pixel(&px_base, x, y);
                    let d = a[0].abs_diff(b[0]).max(a[1].abs_diff(b[1])).max(a[2].abs_diff(b[2]));
                    max_delta = max_delta.max(d);
                }
            }
            assert!(max_delta >= 20, "Light Mode Apple Maps building contrast vs backdrop must exceed 3x PR-BG1b (~5 sRGB): got max_delta={max_delta}");
        }

        // 4. Slot B host_building crown shares Slot B prepass cleanly with foreground buildings in StackGhost.
        let (px_ghost_with, _, frame_ghost_with) = shoot(Some(&fg_bg_pkg), &fg_bg_assets, &mut fg_bg_renderer, theme, CutawayMode::StackGhost, 0.0);
        let (px_ghost_without, _, _) = shoot(Some(&fg_bg_pkg), &bg_only_assets, &mut bg_only_renderer, theme, CutawayMode::StackGhost, 0.0);
        assert_eq!(frame_ghost_with.host_buildings.len(), 1, "{theme:?}: StackGhost must draw host crown");
        let crown_diff = differing(&px_ghost_with, &px_ghost_without, 2);
        assert!(crown_diff > 200, "{theme:?}: StackGhost host crown + Slot B foreground glass must render visibly (diff={crown_diff})");
    }
}

#[test]
fn mega_station_concave_notch_keeps_low_buildings_solid_while_ghosting_tall_foreground_blockers() {
    let Some(gpu) = acquire(&GpuOptions::default()) else { return };
    let geo = knz_core::testkit::Geo::default();
    let rect_feature = |height: f64, e0: f64, n0: f64, e1: f64, n1: f64| {
        let pt = |e: f64, n: f64| {
            let (lon, lat) = geo.lon_lat(e, n);
            format!("[{lon:.8},{lat:.8}]")
        };
        let ring = format!("[{},{},{},{},{}]", pt(e0, n0), pt(e1, n0), pt(e1, n1), pt(e0, n1), pt(e0, n0));
        format!(
            "{{\"type\":\"Feature\",\"properties\":{{\"surface_kind\":\"neighbor_building\",\"base_z_m\":0.0,\"height_m\":{height}}},\"geometry\":{{\"type\":\"Polygon\",\"coordinates\":[{ring}]}}}}"
        )
    };

    let build_scene_gpu = |extra_features: &[String]| {
        let mut fixture = knz_scene::testkit::synthetic_station(&grounded());
        {
            let (_, bytes) = fixture.texts.iter_mut().find(|(n, _)| n == "context/plan.geojson").expect("context plan");
            let mut text = String::from_utf8(bytes.clone()).expect("utf8").replace("\"height_m\"", "\"ignored_height_m\"");
            if !extra_features.is_empty() {
                let marker = "\"features\":[";
                let at = text.find(marker).expect("features array") + marker.len();
                let extra = extra_features.join(",");
                text.insert_str(at, &format!("{extra},"));
            }
            *bytes = text.into_bytes();
        }
        let pkg = Arc::new(LoadedPackage::from_vec(fixture.build(), &knz_core::OpenOptions::default()).expect("open"));
        let mut assets = SceneAssets::from_package(&pkg, &SceneOptions::default()).expect("assets");
        // Simulate a wide 600 m × 600 m concave mega-station footprint & surrounding city bounds.
        let mega_box = knz_scene::math::Aabb { min: knz_scene::math::vec3(-300.0, 0.0, -300.0), max: knz_scene::math::vec3(300.0, 20.0, 300.0) };
        assets.bounds.union(&mega_box);
        if let Some(street) = assets.street_floor() {
            assets.floors[street].slab_bounds.union(&mega_box);
        }
        assets.outdoor_bounds = knz_scene::math::Aabb { min: knz_scene::math::vec3(-600.0, -10.0, -600.0), max: knz_scene::math::vec3(600.0, 200.0, 600.0) };
        let assets = Arc::new(assets);
        let mut renderer = Renderer::new(&gpu, FORMAT, RendererOptions::default());
        renderer.upload(&gpu, &assets);
        (assets, renderer)
    };

    let mean_rgb_delta = |a: &[u8], b: &[u8], rect: [u32; 4]| -> f64 {
        let (mut sum, mut n) = (0u64, 0u64);
        for y in rect[1]..rect[3] {
            for x in rect[0]..rect[2] {
                let pa = pixel(a, x, y);
                let pb = pixel(b, x, y);
                sum += u64::from(pa[0].abs_diff(pb[0])) + u64::from(pa[1].abs_diff(pb[1])) + u64::from(pa[2].abs_diff(pb[2]));
                n += 3;
            }
        }
        if n == 0 {
            0.0
        } else {
            sum as f64 / n as f64
        }
    };

    // High oblique 3D overview looking North (-Z) from South (+Z) across a wide 600 m concave station AABB:
    // 1. Low/mid-rise (25 m) foreground building inside the empty SW notch of the 600 m × 600 m AABB
    //    (east = -150..-110, north = -220..-180 -> world z = +180..+220, strictly inside |x|,|z| < 300):
    //    sits far below the oblique sightline and must stay 100% solid at full height (Slot A).
    // 2. Tall (180 m) foreground tower directly between the eye and the station core
    //    (east = -22..+22, north = -180..-130 -> world z = +130..+180):
    //    stays at static 180 m height while its upper occluding shaft fades cleanly to frosted glass in Slot B,
    //    and its lower grounded base below the sightline stays 100% solid!
    // 3. Background tower (140 m) behind the 600 m station AABB
    //    (east = -35..+35, north = +315..+365 -> world z = -365..-315):
    //    must stay 100% solid at full height in Slot A.
    let notch_low = rect_feature(25.0, -150.0, -220.0, -110.0, -180.0);
    let fg_blocker = rect_feature(180.0, -22.0, -180.0, 22.0, -130.0);
    let bg_tower = rect_feature(140.0, -35.0, 315.0, 35.0, 365.0);

    let (base_assets, mut base_renderer) = build_scene_gpu(&[]);
    let (all_assets, mut all_renderer) = build_scene_gpu(&[notch_low.clone(), fg_blocker, bg_tower.clone()]);
    let (bg_only_assets, mut bg_only_renderer) = build_scene_gpu(&[bg_tower]);
    let target = Offscreen::new(&gpu, W, H, FORMAT, RendererOptions::default().sample_count);

    let make_overview_frame = |assets: &Arc<SceneAssets>| {
        let mut s = Scene::new(assets.clone(), W, H);
        s.set_theme(Theme::STA_NAVI);
        s.set_cutaway_mode(CutawayMode::SingleFloor);
        s.set_mode(ViewMode::Oblique3d);
        s.set_active_floor(assets.floor_at(0.0).unwrap());
        s.camera_mut().fly_to(Some(0.0), Some(0.0), Some(0.0), Some(380.0), Some(0.0), Some(TILT_3D));
        s.settle();
        let mut frame = s.snapshot();
        // Disable outer radial haze so all three test buildings render at full contrast.
        frame.haze_outer_half = [0.0, 0.0];
        frame
    };

    let render = |renderer: &mut Renderer, frame: &FrameSnapshot| {
        gpu.validated(|| render_to_rgba(&gpu, renderer, frame, &target)).expect("no validation error").expect("readback").0
    };

    let frame_base = make_overview_frame(&base_assets);
    let frame_all = make_overview_frame(&all_assets);
    let frame_bg_only = make_overview_frame(&bg_only_assets);
    assert!(frame_all.camera.eye.y > 300.0 && frame_all.camera.eye.y < 550.0, "expected high oblique overview eye_y ≈ 400 m, got {}", frame_all.camera.eye.y);
    assert!(
        frame_all.bldg_protect_box[2] >= 299.0 && frame_all.bldg_protect_box[3] >= 299.0,
        "expected wide 600 m protect box enclosing the concave notch, got {:?}",
        frame_all.bldg_protect_box
    );
    assert_eq!(frame_all.buildings.len(), 3, "all three test building chunks should be in frustum");

    let mut frame_solid = frame_all.clone();
    frame_solid.bldg_protect_box = [0.0, 0.0, -1.0, -1.0];
    frame_solid.bldg_protect_params[3] = 0.0;

    let px_base = render(&mut base_renderer, &frame_base);
    let px_all = render(&mut all_renderer, &frame_all);
    let px_solid = render(&mut all_renderer, &frame_solid);
    let px_bg_only = render(&mut bg_only_renderer, &frame_bg_only);

    // Project a world-space box to a clamped screen-space [x0, y0, x1, y1] rect.
    let screen_rect = |frame: &FrameSnapshot, x0: f32, x1: f32, y0: f32, y1: f32, z0: f32, z1: f32| -> [u32; 4] {
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
        for x in [x0, x1] {
            for y in [y0, y1] {
                for z in [z0, z1] {
                    let p = frame.camera.project(knz_scene::math::vec3(x, y, z));
                    min_x = min_x.min(p.x);
                    min_y = min_y.min(p.y);
                    max_x = max_x.max(p.x);
                    max_y = max_y.max(p.y);
                }
            }
        }
        [
            (min_x.floor() as i32 - 2).clamp(0, W as i32) as u32,
            (min_y.floor() as i32 - 2).clamp(0, H as i32) as u32,
            (max_x.ceil() as i32 + 2).clamp(0, W as i32) as u32,
            (max_y.ceil() as i32 + 2).clamp(0, H as i32) as u32,
        ]
    };

    // 1. Low/mid-rise (25 m) foreground building inside the SW concave notch stays 100% solid at full height.
    let notch_rect = screen_rect(&frame_all, -150.0, -110.0, 0.0, 25.0, 180.0, 220.0);
    let notch_visible = differing_in(&px_all, &px_base, notch_rect, 6);
    assert!(
        notch_visible > 150,
        "25 m foreground building in concave AABB notch must stay visible (not ghosted/culled): visible={notch_visible}, rect={notch_rect:?}"
    );
    let notch_vs_solid = differing_in(&px_all, &px_solid, notch_rect, 1);
    assert_eq!(notch_vs_solid, 0, "25 m foreground building in concave notch must stay 100% solid (diff vs solid={notch_vs_solid})");

    // 2. Tall (180 m) foreground tower blocking the camera->station sightline fades cleanly to frosted glass
    //    over the station core while keeping its grounded lower base (0..40 m) solid and full height intact.
    let station_core = screen_rect(&frame_all, -30.0, 30.0, 0.0, 4.0, -20.0, 20.0);
    let core_delta_ghost = mean_rgb_delta(&px_all, &px_bg_only, station_core);
    let core_delta_solid = mean_rgb_delta(&px_solid, &px_bg_only, station_core);
    assert!(core_delta_solid > 6.0, "positive control: solid 180 m foreground tower must strongly occlude station core (delta={core_delta_solid:.2})");
    assert!(
        core_delta_ghost < core_delta_solid * 0.45,
        "180 m foreground blocker must ghost to frosted glass over station core (ghost={core_delta_ghost:.2}, solid={core_delta_solid:.2})"
    );
    // Front wall (`z = 180`) of the lower grounded base (0..40 m) sits far below the sightline and stays 100% solid.
    let blocker_lower = screen_rect(&frame_all, -20.0, 20.0, 2.0, 40.0, 179.0, 180.0);
    let blocker_lower_visible = differing_in(&px_all, &px_base, blocker_lower, 6);
    assert!(blocker_lower_visible > 50, "lower grounded base of 180 m tower must be visible (diff={blocker_lower_visible})");
    let blocker_lower_diff = differing_in(&px_all, &px_solid, blocker_lower, 1);
    assert_eq!(blocker_lower_diff, 0, "lower grounded base (0..40 m) of 180 m tower below sightline must stay 100% solid (diff={blocker_lower_diff})");

    // 3. Background 140 m tower behind the 600 m station AABB stays 100% solid at full height.
    let bg_rect = screen_rect(&frame_all, -35.0, 35.0, 0.0, 140.0, -365.0, -315.0);
    let bg_visible = differing_in(&px_all, &px_base, bg_rect, 10);
    assert!(bg_visible > 200, "background 140 m tower behind 600 m station must be clearly visible (diff={bg_visible}, rect={bg_rect:?})");
    let bg_vs_solid = differing_in(&px_all, &px_solid, bg_rect, 1);
    assert_eq!(bg_vs_solid, 0, "background 140 m tower behind station must stay 100% solid at full height (diff vs solid={bg_vs_solid})");

    // 4. Tall (140 m) foreground blocker strictly OUTSIDE `s_near` in front of a laterally offset
    //    East wing: `in_notch == 0` preserves exact near-edge sightline ghosting so the East wing shines through.
    let wing_blocker = rect_feature(140.0, 130.0, -370.0, 170.0, -330.0);
    let (wing_assets, mut wing_renderer) = build_scene_gpu(&[wing_blocker]);
    let make_wing_frame = |assets: &Arc<SceneAssets>| {
        let mut s = Scene::new(assets.clone(), W, H);
        s.set_theme(Theme::STA_NAVI);
        s.set_cutaway_mode(CutawayMode::SingleFloor);
        s.set_mode(ViewMode::Oblique3d);
        s.set_active_floor(assets.floor_at(0.0).unwrap());
        // Focus at (x=0, north=-200 -> world z=+200) so `bldg_corridor` stays on x=0 while the
        // south edge of the 600 m box (z=+300) and the East wing blocker (x=150, z=350) are in frame.
        s.camera_mut().fly_to(Some(0.0), Some(-200.0), Some(0.0), Some(380.0), Some(0.0), Some(TILT_3D));
        s.settle();
        let mut frame = s.snapshot();
        frame.haze_outer_half = [0.0, 0.0];
        frame
    };
    let frame_wing_base = make_wing_frame(&base_assets);
    let frame_wing = make_wing_frame(&wing_assets);
    assert_eq!(frame_wing.buildings.len(), 1, "wing near-edge blocker chunk must be in frustum");
    let mut frame_wing_solid = frame_wing.clone();
    frame_wing_solid.bldg_protect_box = [0.0, 0.0, -1.0, -1.0];
    frame_wing_solid.bldg_protect_params[3] = 0.0;

    let px_wing_base = render(&mut base_renderer, &frame_wing_base);
    let px_wing = render(&mut wing_renderer, &frame_wing);
    let px_wing_solid = render(&mut wing_renderer, &frame_wing_solid);

    // Region on the East wing surface strictly behind `z = +300` along the blocker's sightline.
    let wing_surface = screen_rect(&frame_wing, 145.0, 185.0, 0.0, 2.0, 240.0, 290.0);
    let wing_delta_ghost = mean_rgb_delta(&px_wing, &px_wing_base, wing_surface);
    let wing_delta_solid = mean_rgb_delta(&px_wing_solid, &px_wing_base, wing_surface);
    assert!(wing_delta_solid > 4.0, "positive control: solid near-edge wing blocker must occlude East wing surface (delta={wing_delta_solid:.2})");
    assert!(
        wing_delta_ghost < wing_delta_solid * 0.45,
        "tall foreground blocker strictly outside s_near must ghost to frosted glass over East wing (ghost={wing_delta_ghost:.2}, solid={wing_delta_solid:.2})"
    );
}

#[test]
fn sightline_router_handles_near_camera_perspective_and_long_corridor_conservatively() {
    let Some(gpu) = acquire(&GpuOptions::default()) else { return };
    let geo = knz_core::testkit::Geo::default();
    let rect_feature = |height: f64, e0: f64, n0: f64, e1: f64, n1: f64| {
        let pt = |e: f64, n: f64| {
            let (lon, lat) = geo.lon_lat(e, n);
            format!("[{lon:.8},{lat:.8}]")
        };
        let ring = format!("[{},{},{},{},{}]", pt(e0, n0), pt(e1, n0), pt(e1, n1), pt(e0, n1), pt(e0, n0));
        format!(
            "{{\"type\":\"Feature\",\"properties\":{{\"surface_kind\":\"neighbor_building\",\"base_z_m\":0.0,\"height_m\":{height}}},\"geometry\":{{\"type\":\"Polygon\",\"coordinates\":[{ring}]}}}}"
        )
    };

    let build_scene_gpu = |extra_features: &[String]| {
        let mut fixture = knz_scene::testkit::synthetic_station(&grounded());
        {
            let (_, bytes) = fixture.texts.iter_mut().find(|(n, _)| n == "context/plan.geojson").expect("context plan");
            let mut text = String::from_utf8(bytes.clone()).expect("utf8").replace("\"height_m\"", "\"ignored_height_m\"");
            if !extra_features.is_empty() {
                let marker = "\"features\":[";
                let at = text.find(marker).expect("features array") + marker.len();
                let extra = extra_features.join(",");
                text.insert_str(at, &format!("{extra},"));
            }
            *bytes = text.into_bytes();
        }
        let pkg = Arc::new(LoadedPackage::from_vec(fixture.build(), &knz_core::OpenOptions::default()).expect("open"));
        let mut assets = SceneAssets::from_package(&pkg, &SceneOptions::default()).expect("assets");
        let wide_bounds = knz_scene::math::Aabb { min: knz_scene::math::vec3(-400.0, -10.0, -400.0), max: knz_scene::math::vec3(400.0, 260.0, 400.0) };
        assets.bounds.union(&wide_bounds);
        assets.outdoor_bounds = knz_scene::math::Aabb { min: knz_scene::math::vec3(-600.0, -10.0, -600.0), max: knz_scene::math::vec3(600.0, 260.0, 600.0) };
        let assets = Arc::new(assets);
        let mut renderer = Renderer::new(&gpu, FORMAT, RendererOptions::default());
        renderer.upload(&gpu, &assets);
        (assets, renderer)
    };

    let mean_rgb_delta = |a: &[u8], b: &[u8], rect: [u32; 4]| -> f64 {
        let (mut sum, mut n) = (0u64, 0u64);
        for y in rect[1]..rect[3] {
            for x in rect[0]..rect[2] {
                let pa = pixel(a, x, y);
                let pb = pixel(b, x, y);
                sum += u64::from(pa[0].abs_diff(pb[0])) + u64::from(pa[1].abs_diff(pb[1])) + u64::from(pa[2].abs_diff(pb[2]));
                n += 3;
            }
        }
        if n == 0 {
            0.0
        } else {
            sum as f64 / n as f64
        }
    };

    let target = Offscreen::new(&gpu, W, H, FORMAT, RendererOptions::default().sample_count);
    let render = |renderer: &mut Renderer, frame: &FrameSnapshot| {
        gpu.validated(|| render_to_rgba(&gpu, renderer, frame, &target)).expect("no validation error").expect("readback").0
    };
    let (_, mut base_renderer) = build_scene_gpu(&[]);
    let (base_assets, _) = build_scene_gpu(&[]);

    // ── Regression 1 (B1 — perspective amplification near camera):
    // Camera at `span = 260 m` (`eye ≈ (0, 341, 508)`) looking north toward `(0, 0, 0)`.
    // Place an off-center near-camera foreground tower (`east = +24..+56`, `north = -350..-320` -> `world z = +320..+350`,
    // centroid `x = +40, z = +335`, `db ≈ 178 m`, height = 240 m) so its center ray suffers ~2.9x perspective amplification
    // at `z = 0` (`q0 ≈ 114 m >> ro + rb = 65 m`) while its inner west face (`x = +24`) cuts directly inside the capsule
    // (`corr_r = 22, feather = 20`) at `y ≈ 224 m`.
    let near_offcenter = rect_feature(240.0, 24.0, -350.0, 56.0, -320.0);
    let (b1_assets, mut b1_renderer) = build_scene_gpu(&[near_offcenter]);
    let make_b1_frame = |assets: &Arc<SceneAssets>| {
        let mut s = Scene::new(assets.clone(), W, H);
        s.set_theme(Theme::STA_NAVI_DARK);
        s.set_cutaway_mode(CutawayMode::SingleFloor);
        s.set_mode(ViewMode::Oblique3d);
        s.set_active_floor(assets.floor_at(0.0).unwrap());
        s.camera_mut().fly_to(Some(0.0), Some(0.0), Some(0.0), Some(260.0), Some(0.0), Some(TILT_3D));
        s.settle();
        let mut f = s.snapshot();
        f.haze_outer_half = [0.0, 0.0];
        // Isolate corridor capsule (`corr_r = 22, feather = 20`) with a narrow station box so perspective amplification triggers.
        f.bldg_protect_box = [0.0, 0.0, 12.0, 12.0];
        f.bldg_protect_params = [0.0, 20.0, 4.0, 22.0];
        f.bldg_corridor = [0.0, 0.0, 0.0, 0.0];
        f
    };
    let f_b1_base = make_b1_frame(&base_assets);
    let f_b1 = make_b1_frame(&b1_assets);
    assert_eq!(f_b1.buildings.len(), 1, "B1 near-camera tower must be in frustum (eye={:?})", f_b1.camera.eye);
    let mut f_b1_solid = f_b1.clone();
    f_b1_solid.bldg_protect_box = [0.0, 0.0, -1.0, -1.0];
    f_b1_solid.bldg_protect_params[3] = 0.0;

    let px_b1_base = render(&mut base_renderer, &f_b1_base);
    let px_b1 = render(&mut b1_renderer, &f_b1);
    let px_b1_solid = render(&mut b1_renderer, &f_b1_solid);

    let b1_edge_pt = f_b1.camera.project(knz_scene::math::vec3(26.0, 232.0, 335.0));
    let b1_rect = [
        (b1_edge_pt.x.floor() as i32 - 14).clamp(0, W as i32) as u32,
        (b1_edge_pt.y.floor() as i32 - 14).clamp(0, H as i32) as u32,
        (b1_edge_pt.x.ceil() as i32 + 14).clamp(0, W as i32) as u32,
        (b1_edge_pt.y.ceil() as i32 + 14).clamp(0, H as i32) as u32,
    ];
    assert!(b1_rect[2] > b1_rect[0] + 8 && b1_rect[3] > b1_rect[1] + 8, "B1 rect must lie inside viewport: {b1_rect:?}");
    let b1_solid_delta = mean_rgb_delta(&px_b1_solid, &px_b1_base, b1_rect);
    let b1_ghost_delta = mean_rgb_delta(&px_b1, &px_b1_base, b1_rect);
    assert!(b1_solid_delta > 8.0, "B1 positive control: near-camera tower must visibly render when solid (delta={b1_solid_delta:.2})");
    assert!(
        b1_ghost_delta < b1_solid_delta * 0.55,
        "B1 regression: near-camera off-center tower overlapping sightline edge must route to Slot B and ghost (ghost={b1_ghost_delta:.2}, solid={b1_solid_delta:.2})"
    );

    // ── Regression 2 (B2 — 60 m active-nav corridor height lower bound + far-end check):
    // Steep oblique camera (`span = 110 m, tilt = 0.65 rad`, `eye ≈ (0, 205, 156)`) looking at `(0, 0, 0)`
    // with a 60 m active-nav corridor `f0 = (0, +35)` -> `f1 = (0, -25)` and `bldg_protect_box` disabled.
    // A low 12 m building right in front of `f0` (`world z = +45..+65`) is explicitly verified to fail the old
    // `sm = max(l0, l1)` bound (`rl_old > threshold`) while passing the exact `s_min_corr` bound (`rl_new <= threshold`),
    // routing cleanly to Slot B and ghosting, while a matching building behind `f1` (`world z = -70..-50`) stays 100% solid.
    let low_front = rect_feature(12.0, -12.0, -65.0, 12.0, -45.0);
    let low_behind = rect_feature(12.0, -12.0, 50.0, 12.0, 70.0);
    let (b2_assets, mut b2_renderer) = build_scene_gpu(&[low_front, low_behind]);
    let make_b2_frame = |assets: &Arc<SceneAssets>| {
        let mut s = Scene::new(assets.clone(), W, H);
        s.set_theme(Theme::STA_NAVI_DARK);
        s.set_cutaway_mode(CutawayMode::SingleFloor);
        s.set_mode(ViewMode::Oblique3d);
        s.set_active_floor(assets.floor_at(0.0).unwrap());
        s.camera_mut().fly_to(Some(0.0), Some(0.0), Some(0.0), Some(110.0), Some(0.0), Some(0.65));
        s.settle();
        let mut f = s.snapshot();
        f.haze_outer_half = [0.0, 0.0];
        // Isolate 60 m corridor protector (`f0 = (0, +35)`, `f1 = (0, -25)`).
        f.bldg_protect_box = [0.0, 0.0, -1.0, -1.0];
        f.bldg_protect_params = [0.0, 16.0, 4.0, 20.0];
        f.bldg_corridor = [0.0, 35.0, 0.0, -25.0];
        f
    };
    let f_b2_base = make_b2_frame(&base_assets);
    let f_b2 = make_b2_frame(&b2_assets);
    assert_eq!(f_b2.buildings.len(), 2, "B2 front and behind buildings must both be in frustum (eye={:?})", f_b2.camera.eye);
    // Non-vacuous check: prove the old `max(l0, l1)` formula would have misrouted `low_front` to Slot A.
    let ez_b2 = f_b2.camera.eye.z;
    let ey_b2 = f_b2.camera.eye.y;
    let db_front = (ez_b2 - 55.0).abs();
    let rb_front = 12.0_f32.hypot(10.0);
    let l0 = (ez_b2 - 35.0).abs();
    let l1 = (ez_b2 - (-25.0)).abs();
    let rl_old = ey_b2 * (1.0 - ((db_front + rb_front) / l0.max(l1)).clamp(0.0, 1.0));
    let rl_new = ey_b2 * (1.0 - ((db_front + rb_front) / l0.min(l1)).clamp(0.0, 1.0));
    let b2_threshold = 12.0 + (20.0 + 16.0) + 4.0 + 12.0;
    assert!(
        rl_old > b2_threshold && rl_new <= b2_threshold,
        "B2 test must be non-vacuous (eye={:?}): rl_old={rl_old:.2} must exceed threshold={b2_threshold:.2} while rl_new={rl_new:.2} <= threshold",
        f_b2.camera.eye
    );
    let mut f_b2_solid = f_b2.clone();
    f_b2_solid.bldg_protect_params[3] = 0.0;

    let px_b2_base = render(&mut base_renderer, &f_b2_base);
    let px_b2 = render(&mut b2_renderer, &f_b2);
    let px_b2_solid = render(&mut b2_renderer, &f_b2_solid);

    let b2_front_pt = f_b2.camera.project(knz_scene::math::vec3(0.0, 12.0, 52.0));
    let b2_front_rect = [
        (b2_front_pt.x.floor() as i32 - 14).clamp(0, W as i32) as u32,
        (b2_front_pt.y.floor() as i32 - 10).clamp(0, H as i32) as u32,
        (b2_front_pt.x.ceil() as i32 + 14).clamp(0, W as i32) as u32,
        (b2_front_pt.y.ceil() as i32 + 10).clamp(0, H as i32) as u32,
    ];
    assert!(b2_front_rect[2] > b2_front_rect[0] + 8 && b2_front_rect[3] > b2_front_rect[1] + 8, "B2 front rect must lie inside viewport: {b2_front_rect:?}");
    let b2_front_solid = mean_rgb_delta(&px_b2_solid, &px_b2_base, b2_front_rect);
    let b2_front_ghost = mean_rgb_delta(&px_b2, &px_b2_base, b2_front_rect);
    assert!(b2_front_solid > 6.0, "B2 positive control: low building in front of 60 m corridor must render when solid (delta={b2_front_solid:.2})");
    assert!(
        b2_front_ghost < b2_front_solid * 0.55,
        "B2 regression: low building in front of 60 m corridor near end must route to Slot B and ghost (ghost={b2_front_ghost:.2}, solid={b2_front_solid:.2})"
    );

    let b2_back_pt = f_b2.camera.project(knz_scene::math::vec3(0.0, 12.0, -60.0));
    let b2_back_rect = [
        (b2_back_pt.x.floor() as i32 - 14).clamp(0, W as i32) as u32,
        (b2_back_pt.y.floor() as i32 - 10).clamp(0, H as i32) as u32,
        (b2_back_pt.x.ceil() as i32 + 14).clamp(0, W as i32) as u32,
        (b2_back_pt.y.ceil() as i32 + 10).clamp(0, H as i32) as u32,
    ];
    assert!(b2_back_rect[2] > b2_back_rect[0] + 8 && b2_back_rect[3] > b2_back_rect[1] + 8, "B2 back rect must lie inside viewport: {b2_back_rect:?}");
    assert!(differing_in(&px_b2, &px_b2_base, b2_back_rect, 8) > 60, "B2 positive control: building behind 60 m corridor must visibly render");
    assert_eq!(
        differing_in(&px_b2, &px_b2_solid, b2_back_rect, 1),
        0,
        "B2 regression: building strictly behind 60 m corridor far end must stay 100% solid in Slot A"
    );

    // ── Regression 3 (B3 — wedge straddling a station AABB corner while box center lies outside):
    // Isolate station box (`corr_r = 0.0`) positioned east of center (`x ∈ [50, 210], z ∈ [-140, +80]`,
    // center `(130, -30)` outside the building's wedge, SW near corner `(50, +80)` strictly inside `[ur, ul]`).
    // A tall foreground building straddling the corner sightline (`x ∈ [18, 52], z ∈ [+135, +169]`, height = 180 m)
    // must be routed cleanly to Slot B via the 4-corner loop and fade smoothly with no grazing-ray seam.
    let corner_straddler = rect_feature(180.0, 18.0, -169.0, 52.0, -135.0);
    let (b3_assets, mut b3_renderer) = build_scene_gpu(&[corner_straddler]);
    let make_b3_frame = |assets: &Arc<SceneAssets>| {
        let mut s = Scene::new(assets.clone(), W, H);
        s.set_theme(Theme::STA_NAVI_DARK);
        s.set_cutaway_mode(CutawayMode::SingleFloor);
        s.set_mode(ViewMode::Oblique3d);
        s.set_active_floor(assets.floor_at(0.0).unwrap());
        s.camera_mut().fly_to(Some(0.0), Some(0.0), Some(0.0), Some(170.0), Some(0.0), Some(TILT_3D));
        s.settle();
        let mut f = s.snapshot();
        f.haze_outer_half = [0.0, 0.0];
        f.bldg_protect_box = [130.0, -30.0, 80.0, 110.0];
        f.bldg_protect_params = [0.0, 18.0, 4.0, 0.0];
        f.bldg_corridor = [0.0; 4];
        f
    };
    let f_b3_base = make_b3_frame(&base_assets);
    let f_b3 = make_b3_frame(&b3_assets);
    assert_eq!(f_b3.buildings.len(), 1, "B3 corner-straddling tower must be in frustum (eye={:?})", f_b3.camera.eye);
    let mut f_b3_solid = f_b3.clone();
    f_b3_solid.bldg_protect_box = [0.0, 0.0, -1.0, -1.0];

    let px_b3_base = render(&mut base_renderer, &f_b3_base);
    let px_b3 = render(&mut b3_renderer, &f_b3);
    let px_b3_solid = render(&mut b3_renderer, &f_b3_solid);

    let b3_pt = f_b3.camera.project(knz_scene::math::vec3(46.0, 130.0, 152.0));
    let b3_rect = [
        (b3_pt.x.floor() as i32 - 14).clamp(0, W as i32) as u32,
        (b3_pt.y.floor() as i32 - 14).clamp(0, H as i32) as u32,
        (b3_pt.x.ceil() as i32 + 14).clamp(0, W as i32) as u32,
        (b3_pt.y.ceil() as i32 + 14).clamp(0, H as i32) as u32,
    ];
    assert!(b3_rect[2] > b3_rect[0] + 8 && b3_rect[3] > b3_rect[1] + 8, "B3 rect must lie inside viewport: {b3_rect:?}");
    let b3_solid_delta = mean_rgb_delta(&px_b3_solid, &px_b3_base, b3_rect);
    let b3_ghost_delta = mean_rgb_delta(&px_b3, &px_b3_base, b3_rect);
    assert!(b3_solid_delta > 8.0, "B3 positive control: corner-straddling tower must render when solid (delta={b3_solid_delta:.2})");
    assert!(
        b3_ghost_delta < b3_solid_delta * 0.55,
        "B3 regression: tower whose wedge straddles a station AABB corner must route to Slot B and ghost cleanly (ghost={b3_ghost_delta:.2}, solid={b3_solid_delta:.2})"
    );
}

#[test]
fn outdoor_context_props_render_in_3d_light_and_dark_with_night_lamp_glow_and_hide_underground_or_2d() {
    let Some(mut bench) = Bench::new(&grounded(), &GpuOptions::default()) else { return };
    // Identical grounded bundle stripped of `context/props.json` as baseline.
    let mut no_props_fixture = knz_scene::testkit::synthetic_station(&grounded());
    no_props_fixture.manifest["entries"].as_object_mut().expect("entries").remove("context_props");
    no_props_fixture.texts.retain(|(name, _)| name != "context/props.json");
    let no_props_pkg = Arc::new(knz_core::LoadedPackage::from_vec(no_props_fixture.build(), &knz_core::OpenOptions::default()).expect("open no-props"));
    let no_props_assets = Arc::new(SceneAssets::from_package(&no_props_pkg, &SceneOptions::default()).expect("assets"));
    assert!(no_props_assets.outdoor_props.is_empty());
    let mut no_props_renderer = Renderer::new(&bench.gpu, FORMAT, RendererOptions::default());
    no_props_renderer.upload(&bench.gpu, &no_props_assets);
    let no_props_target = Offscreen::new(&bench.gpu, W, H, FORMAT, no_props_renderer.options().sample_count);

    let make_scene = |assets: &Arc<SceneAssets>, mode: ViewMode, floor_y: f32, theme: Theme| {
        let mut s = Scene::new(assets.clone(), W, H);
        s.set_theme(theme);
        s.set_cutaway_mode(CutawayMode::SingleFloor);
        s.set_mode(mode);
        s.set_active_floor(assets.floor_at(floor_y).expect("floor"));
        // Aim at the south sidewalk & west plaza where trees, lamps, shelter, signal & statue sit.
        s.camera_mut().fly_to(Some(-55.0), Some(-50.0), Some(0.0), Some(75.0), Some(0.15), Some(if mode == ViewMode::Oblique3d { 0.85 } else { 0.0 }));
        s.settle();
        s
    };
    let shoot_base = |gpu: &Gpu, scene: &mut Scene, renderer: &mut Renderer| {
        let frame = scene.snapshot();
        let (rgba, stats) = gpu.validated(|| render_to_rgba(gpu, renderer, &frame, &no_props_target)).expect("no validation error").expect("readback");
        (rgba, stats, frame)
    };

    // 1. 3D Light mode: outdoor props visibly render (trees, shelter, lamps, signal).
    let (light_with, _, light_frame) = bench.shoot(&mut make_scene(&bench.assets, ViewMode::Oblique3d, 0.0, Theme::STA_NAVI));
    let (light_base, _, _) = shoot_base(&bench.gpu, &mut make_scene(&no_props_assets, ViewMode::Oblique3d, 0.0, Theme::STA_NAVI), &mut no_props_renderer);
    assert!(!light_frame.outdoor_props.is_empty());
    let light_diff = differing(&light_with, &light_base, 8);
    assert!(light_diff > 400, "3D Light outdoor props must visibly render (diff={light_diff})");

    // 2. 3D Dark mode: outdoor props visibly render AND street lamps emit warm amber-gold glow.
    let (dark_with, _, dark_frame) = bench.shoot(&mut make_scene(&bench.assets, ViewMode::Oblique3d, 0.0, Theme::STA_NAVI_DARK));
    let (dark_base, _, _) = shoot_base(&bench.gpu, &mut make_scene(&no_props_assets, ViewMode::Oblique3d, 0.0, Theme::STA_NAVI_DARK), &mut no_props_renderer);
    assert!(!dark_frame.outdoor_props.is_empty());
    let dark_diff = differing(&dark_with, &dark_base, 8);
    assert!(dark_diff > 400, "3D Dark outdoor props must visibly render (diff={dark_diff})");
    let warm_amber = |rgba: &[u8]| count(rgba, |p| p[0] > 110 && p[1] > 75 && p[0] > p[1] + 15 && p[1] > p[2] + 20);
    let warm_dark_with = warm_amber(&dark_with);
    let warm_dark_base = warm_amber(&dark_base);
    assert!(
        warm_dark_with > warm_dark_base + 100,
        "Dark mode street lamps must emit warm amber glow + ground pool (with={warm_dark_with}, base={warm_dark_base})"
    );

    // 3. Underground B1F in 3D: outdoor props hidden completely (0 differing pixels).
    let (b1_with, _, b1_frame) = bench.shoot(&mut make_scene(&bench.assets, ViewMode::Oblique3d, -6.0, Theme::STA_NAVI_DARK));
    let (b1_base, _, _) = shoot_base(&bench.gpu, &mut make_scene(&no_props_assets, ViewMode::Oblique3d, -6.0, Theme::STA_NAVI_DARK), &mut no_props_renderer);
    assert!(b1_frame.outdoor_props.is_empty());
    assert_eq!(differing(&b1_with, &b1_base, 0), 0, "underground B1F must hide outdoor props completely");

    // 4. Pure 2D Plan: outdoor props hidden completely (0 differing pixels).
    let (plan_with, _, plan_frame) = bench.shoot(&mut make_scene(&bench.assets, ViewMode::Plan2d, 0.0, Theme::STA_NAVI));
    let (plan_base, _, _) = shoot_base(&bench.gpu, &mut make_scene(&no_props_assets, ViewMode::Plan2d, 0.0, Theme::STA_NAVI), &mut no_props_renderer);
    assert!(plan_frame.outdoor_props.is_empty());
    assert_eq!(differing(&plan_with, &plan_base, 0), 0, "pure 2D plan must hide outdoor props completely");
}

/// Builds a single 20 m × 20 m quad `MeshChunk` centered at the origin with
/// uniform vertex normal, linear RGBA `COLOR_0`, and `MaterialClass`.
fn synthetic_quad_chunk(corners: [[f32; 3]; 4], normal: [f32; 3], color: [u8; 4], material: knz_scene::mesh::MaterialClass) -> knz_scene::mesh::MeshChunk {
    use knz_scene::math::{vec3, Aabb, Mat4};
    use knz_scene::mesh::{quantize_normal, quantize_snorm16, IndexGroup, MeshChunk, Vertex, NO_FEATURE};

    let qn = quantize_normal(vec3(normal[0], normal[1], normal[2]));
    let vertices: Vec<Vertex> = corners
        .iter()
        .map(|&[x, y, z]| Vertex {
            position: [quantize_snorm16(x), quantize_snorm16(y), quantize_snorm16(z), 0],
            normal: qn,
            color,
            feature: [NO_FEATURE, material as u16],
        })
        .collect();
    let indices = vec![0, 1, 2, 0, 2, 3];
    let scale = 10.0;
    let mut chunk = MeshChunk::default();
    chunk.vertices = vertices;
    chunk.indices = indices;
    chunk.groups = vec![IndexGroup { layer: material.layer(), band: None, start: 0, count: 6 }];
    chunk.model = Mat4::scale(vec3(scale, scale, scale));
    chunk.bounds = Aabb { min: vec3(-scale, -scale, -scale), max: vec3(scale, scale, scale) };
    chunk
}

fn synthetic_quad_draw(mesh: u32, opacity: f32) -> knz_scene::scene::DrawItem {
    use knz_scene::math::{vec3, Mat4};
    use knz_scene::scene::{DrawItem, NO_HIGHLIGHT, NO_SLAB};

    let scale = 10.0;
    DrawItem {
        mesh,
        first_index: 0,
        index_count: 6,
        model: Mat4::scale(vec3(scale, scale, scale)),
        normal_matrix: Mat4::IDENTITY,
        opacity,
        highlight_feature: NO_HIGHLIGHT,
        recede: 0.0,
        rail: false,
        slab_y: NO_SLAB,
    }
}

fn linear_luminance(rgb: [u8; 3]) -> f32 {
    let r = knz_scene::palette::srgb_to_linear(rgb[0]);
    let g = knz_scene::palette::srgb_to_linear(rgb[1]);
    let b = knz_scene::palette::srgb_to_linear(rgb[2]);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

#[test]
fn vertex_ao_darkens_monotonically_in_light_and_dark_modes() {
    use knz_scene::camera::Camera;
    use knz_scene::mesh::MaterialClass;

    let Some(gpu) = acquire(&GpuOptions::default()) else { return };
    const SZ: u32 = 128;
    let horiz = [[-1.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 0.0, -1.0], [-1.0, 0.0, -1.0]];
    let up = [0.0, 1.0, 0.0];

    // Low-saturation architectural albedos so `dark_remap` actively remaps luminance in Dark mode.
    let matte_rgb = [210u8, 205, 196];
    let paper_rgb = [245u8, 240, 232];
    let assets = SceneAssets {
        meshes: vec![
            synthetic_quad_chunk(horiz, up, [matte_rgb[0], matte_rgb[1], matte_rgb[2], 0], MaterialClass::Matte),
            synthetic_quad_chunk(horiz, up, [matte_rgb[0], matte_rgb[1], matte_rgb[2], 128], MaterialClass::Matte),
            synthetic_quad_chunk(horiz, up, [matte_rgb[0], matte_rgb[1], matte_rgb[2], 255], MaterialClass::Matte),
            synthetic_quad_chunk(horiz, up, [paper_rgb[0], paper_rgb[1], paper_rgb[2], 0], MaterialClass::Paper),
            synthetic_quad_chunk(horiz, up, [paper_rgb[0], paper_rgb[1], paper_rgb[2], 255], MaterialClass::Paper),
        ],
        ..SceneAssets::default()
    };

    let mut renderer = Renderer::new(&gpu, FORMAT, RendererOptions::default());
    renderer.upload(&gpu, &assets);
    let target = Offscreen::new(&gpu, SZ, SZ, FORMAT, renderer.options().sample_count);

    let mut cam = Camera::new(SZ, SZ);
    cam.set_mode(ViewMode::Oblique3d);
    cam.fly_to(Some(0.0), Some(0.0), Some(0.0), Some(12.0), Some(0.0), Some(0.4));
    cam.snap();
    let cam_snap = cam.snapshot(1.0);

    let mut shoot_mesh = |mesh: u32, theme: Theme| -> [u8; 3] {
        let frame = FrameSnapshot {
            camera: cam_snap,
            mode: ViewMode::Oblique3d,
            clear_color: [theme.backdrop[0], theme.backdrop[1], theme.backdrop[2], 1.0],
            light: theme.light,
            dark_remap: theme.dark_remap,
            opaque: vec![synthetic_quad_draw(mesh, 1.0)],
            ..FrameSnapshot::default()
        };
        let (rgba, _) = gpu.validated(|| render_to_rgba(&gpu, &mut renderer, &frame, &target)).expect("no validation error").expect("readback");
        let at = (((SZ / 2) * SZ + (SZ / 2)) * 4) as usize;
        [rgba[at], rgba[at + 1], rgba[at + 2]]
    };

    for (theme_name, theme) in [("light", Theme::STA_NAVI), ("dark", Theme::STA_NAVI_DARK)] {
        // Matte: a=0 < a=128 < a=255 monotonically, with a=0 / a=255 consistent with 0.42.
        let lum_0 = linear_luminance(shoot_mesh(0, theme));
        let lum_128 = linear_luminance(shoot_mesh(1, theme));
        let lum_255 = linear_luminance(shoot_mesh(2, theme));
        assert!(
            lum_0 < lum_128 && lum_128 < lum_255,
            "{theme_name} matte AO must darken monotonically (no Dark-mode inversion): lum(0)={lum_0:.5}, lum(128)={lum_128:.5}, lum(255)={lum_255:.5}"
        );
        let ratio = lum_0 / lum_255;
        assert!(
            (ratio - 0.42).abs() < 0.03,
            "{theme_name} matte AO ratio lum(0)/lum(255) = {ratio:.4}, expected ~0.42 (lum_0={lum_0:.5}, lum_255={lum_255:.5})"
        );

        // Paper wall: a=0 < a=255 monotonically, with ratio consistent with 0.42.
        let paper_0 = linear_luminance(shoot_mesh(3, theme));
        let paper_255 = linear_luminance(shoot_mesh(4, theme));
        assert!(paper_0 < paper_255, "{theme_name} paper AO must darken monotonically: lum(0)={paper_0:.5}, lum(255)={paper_255:.5}");
        let paper_ratio = paper_0 / paper_255;
        assert!((paper_ratio - 0.42).abs() < 0.03, "{theme_name} paper AO ratio lum(0)/lum(255) = {paper_ratio:.4}, expected ~0.42");
    }
}

#[test]
fn glass_alpha_preserved_without_vertex_ao_darkening() {
    use knz_scene::camera::Camera;
    use knz_scene::mesh::MaterialClass;

    let Some(gpu) = acquire(&GpuOptions::default()) else { return };
    const SZ: u32 = 128;
    let horiz = [[-1.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 0.0, -1.0], [-1.0, 0.0, -1.0]];
    let up = [0.0, 1.0, 0.0];
    let glass_rgb = [200u8, 220, 240];

    let assets = SceneAssets {
        meshes: vec![
            synthetic_quad_chunk(horiz, up, [glass_rgb[0], glass_rgb[1], glass_rgb[2], 255], MaterialClass::Glass),
            synthetic_quad_chunk(horiz, up, [glass_rgb[0], glass_rgb[1], glass_rgb[2], 128], MaterialClass::Glass),
            synthetic_quad_chunk(horiz, up, [glass_rgb[0], glass_rgb[1], glass_rgb[2], 0], MaterialClass::Glass),
        ],
        ..SceneAssets::default()
    };

    let mut renderer = Renderer::new(&gpu, FORMAT, RendererOptions::default());
    renderer.upload(&gpu, &assets);
    let target = Offscreen::new(&gpu, SZ, SZ, FORMAT, renderer.options().sample_count);

    let mut cam = Camera::new(SZ, SZ);
    cam.set_mode(ViewMode::Oblique3d);
    cam.fly_to(Some(0.0), Some(0.0), Some(0.0), Some(12.0), Some(0.0), Some(0.4));
    cam.snap();
    let cam_snap = cam.snapshot(1.0);

    let mut shoot_glass = |mesh: u32, clear: [f32; 4]| -> [u8; 3] {
        let frame = FrameSnapshot {
            camera: cam_snap,
            mode: ViewMode::Oblique3d,
            clear_color: clear,
            light: Theme::STA_NAVI.light,
            dark_remap: 0.0,
            glass: vec![synthetic_quad_draw(mesh, 1.0)],
            ..FrameSnapshot::default()
        };
        let (rgba, _) = gpu.validated(|| render_to_rgba(&gpu, &mut renderer, &frame, &target)).expect("no validation error").expect("readback");
        let at = (((SZ / 2) * SZ + (SZ / 2)) * 4) as usize;
        [rgba[at], rgba[at + 1], rgba[at + 2]]
    };

    // Over a black backdrop, linear output equals `lit_rgb * alpha`.
    // Without AO double-darkening, `a=128` vs `a=255` must scale by `128/255 ≈ 0.502`
    // (double-darkening by `mix(0.42, 1.0, 0.502) ≈ 0.711` would drop the ratio to `~0.357`).
    let lum_full = linear_luminance(shoot_glass(0, [0.0, 0.0, 0.0, 1.0]));
    let lum_half = linear_luminance(shoot_glass(1, [0.0, 0.0, 0.0, 1.0]));
    let expected_alpha = 128.0 / 255.0;
    let ratio = lum_half / lum_full;
    assert!(
        (ratio - expected_alpha).abs() < 0.02,
        "CLASS_GLASS RGB must not be double-darkened by vertex AO: ratio={ratio:.4}, expected alpha={expected_alpha:.4}"
    );

    // At `color.a == 0`, glass must be completely transparent over the backdrop.
    let backdrop = Theme::STA_NAVI.backdrop;
    let zero_px = shoot_glass(2, [backdrop[0], backdrop[1], backdrop[2], 1.0]);
    assert!(near(zero_px, BACKDROP, 1), "CLASS_GLASS at color.a=0 must leave backdrop untouched, got {zero_px:?}");
}

#[test]
fn ghost_fresnel_boosts_grazing_silhouette_and_leaves_opaque_unaffected() {
    use knz_scene::camera::Camera;
    use knz_scene::mesh::MaterialClass;

    let Some(gpu) = acquire(&GpuOptions::default()) else { return };
    const SZ: u32 = 128;
    // Flat horizontal face (+Y normal) and vertical wall (+Z normal facing the south camera).
    let horiz = [[-1.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 0.0, -1.0], [-1.0, 0.0, -1.0]];
    let vert = [[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0]];
    let white_matte = [230u8, 230, 230, 255];

    let assets = SceneAssets {
        meshes: vec![
            synthetic_quad_chunk(horiz, [0.0, 1.0, 0.0], white_matte, MaterialClass::Matte),
            synthetic_quad_chunk(vert, [0.0, 0.0, 1.0], white_matte, MaterialClass::Matte),
        ],
        ..SceneAssets::default()
    };

    let mut renderer = Renderer::new(&gpu, FORMAT, RendererOptions::default());
    renderer.upload(&gpu, &assets);
    let target = Offscreen::new(&gpu, SZ, SZ, FORMAT, renderer.options().sample_count);

    // Steep look-down (tilt = 0.15 rad): view ray is nearly +Y so the horizontal face has
    // `ndotv ≈ cos(0.15) ≈ 0.989` while the vertical wall is grazing (`ndotv ≈ sin(0.15) ≈ 0.149`).
    let mut cam = Camera::new(SZ, SZ);
    cam.set_mode(ViewMode::Oblique3d);
    cam.fly_to(Some(0.0), Some(0.0), Some(0.0), Some(12.0), Some(0.0), Some(0.15));
    cam.snap();
    let cam_snap = cam.snapshot(1.0);

    let shoot_ghost = |renderer: &mut Renderer, mesh: u32, opacity: f32, clear: [f32; 4]| -> f32 {
        let frame = FrameSnapshot {
            camera: cam_snap,
            mode: ViewMode::Oblique3d,
            clear_color: clear,
            light: Theme::STA_NAVI.light,
            dark_remap: 0.0,
            ghost: vec![synthetic_quad_draw(mesh, opacity)],
            ..FrameSnapshot::default()
        };
        let (rgba, _) = gpu.validated(|| render_to_rgba(&gpu, renderer, &frame, &target)).expect("no validation error").expect("readback");
        let at = (((SZ / 2) * SZ + (SZ / 2)) * 4) as usize;
        linear_luminance([rgba[at], rgba[at + 1], rgba[at + 2]])
    };

    // Recover exact composited alpha independent of surface shading:
    //   C0 = alpha * S (over black), C1 = alpha * S + (1 - alpha) * B (over bright B=0.8)
    //   => alpha = 1 - (C1 - C0) / B.
    let measure_alpha = |renderer: &mut Renderer, mesh: u32, opacity: f32| -> f32 {
        let c0 = shoot_ghost(renderer, mesh, opacity, [0.0, 0.0, 0.0, 1.0]);
        let c1 = shoot_ghost(renderer, mesh, opacity, [0.8, 0.8, 0.8, 1.0]);
        1.0 - (c1 - c0) / 0.8
    };

    // 1. At ghost opacity = 0.20, grazing vertical wall must have visibly higher effective opacity
    //    than the face-on horizontal slab (`~0.343` vs `~0.140`).
    let alpha_flat_20 = measure_alpha(&mut renderer, 0, 0.20);
    let alpha_grazing_20 = measure_alpha(&mut renderer, 1, 0.20);
    assert!(
        alpha_grazing_20 > alpha_flat_20 + 0.15,
        "grazing ghost wall must boost silhouette opacity vs flat face at opacity=0.20: grazing={alpha_grazing_20:.4}, flat={alpha_flat_20:.4}"
    );
    assert!((alpha_flat_20 - 0.14).abs() < 0.02, "flat face at opacity=0.20 should attenuate to ~0.140 (0.20 * 0.70), got {alpha_flat_20:.4}");
    assert!(
        alpha_grazing_20 > 0.30 && alpha_grazing_20 <= 0.48,
        "grazing wall at opacity=0.20 should boost near ~0.343 (capped at 0.48), got {alpha_grazing_20:.4}"
    );

    // Also verify directly against a dark backdrop: grazing wall produces a visibly brighter silhouette.
    let dark_clear = [Theme::STA_NAVI_DARK.backdrop[0], Theme::STA_NAVI_DARK.backdrop[1], Theme::STA_NAVI_DARK.backdrop[2], 1.0];
    let flat_over_dark = shoot_ghost(&mut renderer, 0, 0.20, dark_clear);
    let grazing_over_dark = shoot_ghost(&mut renderer, 1, 0.20, dark_clear);
    assert!(
        grazing_over_dark > flat_over_dark * 1.4,
        "grazing ghost wall should composite with visibly higher silhouette contrast over dark backdrop: grazing={grazing_over_dark:.4}, flat={flat_over_dark:.4}"
    );

    // 2. Smooth C¹ blend across [0.35, 0.70]: at midpoint opacity=0.525 (`ghost_weight = 0.5`),
    //    both flat and grazing alpha lie smoothly between pure `in.opacity` and `fresnel_alpha`.
    let alpha_flat_mid = measure_alpha(&mut renderer, 0, 0.525);
    let alpha_grazing_mid = measure_alpha(&mut renderer, 1, 0.525);
    assert!(
        alpha_flat_mid > 0.40 && alpha_flat_mid < 0.52 && alpha_grazing_mid < 0.53 && alpha_grazing_mid > alpha_flat_mid,
        "midpoint opacity=0.525 should blend smoothly without popping: flat={alpha_flat_mid:.4}, grazing={alpha_grazing_mid:.4}"
    );

    // 3. Opaque / near-opaque floors (`opacity >= 0.70`) are 100% unaffected (zero clamping or pop).
    for op in [0.70_f32, 0.85_f32] {
        let a_flat = measure_alpha(&mut renderer, 0, op);
        let a_grazing = measure_alpha(&mut renderer, 1, op);
        assert!((a_flat - op).abs() < 0.015, "flat face at opacity={op} must be unaffected: got {a_flat:.4}");
        assert!((a_grazing - op).abs() < 0.015, "grazing wall at opacity={op} must be unaffected: got {a_grazing:.4}");
    }
}

#[test]
fn landing_ghost_3d_going_up_radial_portal_inside_vs_outside() {
    use knz_scene::camera::Camera;
    use knz_scene::mesh::MaterialClass;
    use knz_scene::LandingGhostFrame;

    let Some(gpu) = acquire(&GpuOptions::default()) else { return };
    const SZ: u32 = 256;
    let slab = |y: f32| [[-40.0, y, 40.0], [40.0, y, 40.0], [40.0, y, -40.0], [-40.0, y, -40.0]];
    let active_col = [70u8, 80, 95, 255];
    let dest_col = [250u8, 220, 110, 255];

    let assets = SceneAssets {
        meshes: vec![
            synthetic_quad_chunk(slab(0.0), [0.0, 1.0, 0.0], active_col, MaterialClass::Matte),
            synthetic_quad_chunk(slab(5.0), [0.0, 1.0, 0.0], dest_col, MaterialClass::Matte),
        ],
        ..SceneAssets::default()
    };

    let mut renderer = Renderer::new(&gpu, FORMAT, RendererOptions::default());
    renderer.upload(&gpu, &assets);
    let target = Offscreen::new(&gpu, SZ, SZ, FORMAT, renderer.options().sample_count);

    // Steep look-down covering ~80 m across X so center = 0 m (< 18 m) and edge ≈ 32 m (> 26 m).
    let mut cam = Camera::new(SZ, SZ);
    cam.set_mode(ViewMode::Oblique3d);
    cam.fly_to(Some(0.0), Some(0.0), Some(0.0), Some(105.0), Some(0.0), Some(0.08));
    cam.snap();
    let cam_snap = cam.snapshot(1.0);

    let clear = [0.2, 0.2, 0.2, 1.0];
    let base_frame = FrameSnapshot {
        camera: cam_snap,
        mode: ViewMode::Oblique3d,
        clear_color: clear,
        light: Theme::STA_NAVI.light,
        opaque: vec![synthetic_quad_draw(0, 1.0)],
        ..FrameSnapshot::default()
    };
    let (base_rgba, _) = gpu.validated(|| render_to_rgba(&gpu, &mut renderer, &base_frame, &target)).expect("no validation error").expect("readback");

    let up_frame = FrameSnapshot {
        camera: cam_snap,
        mode: ViewMode::Oblique3d,
        clear_color: clear,
        light: Theme::STA_NAVI.light,
        opaque: vec![synthetic_quad_draw(0, 1.0)],
        landing_ghost: vec![synthetic_quad_draw(1, 0.30)],
        landing: LandingGhostFrame {
            to_floor: Some(1),
            landing_xz: [0.0, 0.0],
            inner_radius_m: 18.0,
            outer_radius_m: 26.0,
            strength: 1.0,
            xray_window_dip: 0.0,
            going_down: false,
            continuation_start_m: -1.0,
            continuation_end_m: -1.0,
        },
        ..FrameSnapshot::default()
    };
    let (up_rgba, _) = gpu.validated(|| render_to_rgba(&gpu, &mut renderer, &up_frame, &target)).expect("no validation error").expect("readback");

    let px = |buf: &[u8], x: u32, y: u32| -> [u8; 3] {
        let i = ((y * SZ + x) * 4) as usize;
        [buf[i], buf[i + 1], buf[i + 2]]
    };
    let center_base = linear_luminance(px(&base_rgba, SZ / 2, SZ / 2));
    let center_up = linear_luminance(px(&up_rgba, SZ / 2, SZ / 2));
    assert!(
        center_up > center_base + 0.04,
        "Going UP upper landing ghost must tint pixels inside 18 m: center_up={center_up:.4}, center_base={center_base:.4}"
    );

    // Near the right edge (x = 240/256 -> ~32 m > 26 m outer radius): portal must fade to 0.
    let outer_base = px(&base_rgba, 240, SZ / 2);
    let outer_up = px(&up_rgba, 240, SZ / 2);
    let max_diff = (0..3).map(|c| outer_base[c].abs_diff(outer_up[c])).max().unwrap_or(0);
    assert!(max_diff <= 1, "Going UP portal must be invisible outside 26 m: base={outer_base:?}, up={outer_up:?}");
}

#[test]
fn landing_ghost_3d_going_down_xray_window_reveals_lower_landing() {
    use knz_scene::camera::Camera;
    use knz_scene::mesh::MaterialClass;
    use knz_scene::LandingGhostFrame;

    let Some(gpu) = acquire(&GpuOptions::default()) else { return };
    const SZ: u32 = 256;
    let slab = |y: f32| [[-40.0, y, 40.0], [40.0, y, 40.0], [40.0, y, -40.0], [-40.0, y, -40.0]];
    let active_col = [50u8, 60, 80, 255];
    let lower_col = [250u8, 210, 75, 255];

    let assets = SceneAssets {
        meshes: vec![
            synthetic_quad_chunk(slab(0.0), [0.0, 1.0, 0.0], active_col, MaterialClass::Matte),
            synthetic_quad_chunk(slab(-5.0), [0.0, 1.0, 0.0], lower_col, MaterialClass::Matte),
        ],
        ..SceneAssets::default()
    };

    let mut renderer = Renderer::new(&gpu, FORMAT, RendererOptions::default());
    renderer.upload(&gpu, &assets);
    let target = Offscreen::new(&gpu, SZ, SZ, FORMAT, renderer.options().sample_count);

    let mut cam = Camera::new(SZ, SZ);
    cam.set_mode(ViewMode::Oblique3d);
    cam.fly_to(Some(0.0), Some(0.0), Some(0.0), Some(105.0), Some(0.0), Some(0.08));
    cam.snap();
    let cam_snap = cam.snapshot(1.0);

    let clear = [0.2, 0.2, 0.2, 1.0];
    let base_frame = FrameSnapshot {
        camera: cam_snap,
        mode: ViewMode::Oblique3d,
        clear_color: clear,
        light: Theme::STA_NAVI.light,
        opaque: vec![synthetic_quad_draw(0, 1.0)],
        ..FrameSnapshot::default()
    };
    let (base_rgba, _) = gpu.validated(|| render_to_rgba(&gpu, &mut renderer, &base_frame, &target)).expect("no validation error").expect("readback");

    let down_frame = FrameSnapshot {
        camera: cam_snap,
        mode: ViewMode::Oblique3d,
        clear_color: clear,
        light: Theme::STA_NAVI.light,
        landing_ghost: vec![synthetic_quad_draw(1, 0.30)],
        landing_active: vec![synthetic_quad_draw(0, 1.0)],
        landing: LandingGhostFrame {
            to_floor: Some(1),
            landing_xz: [0.0, 0.0],
            inner_radius_m: 18.0,
            outer_radius_m: 26.0,
            strength: 1.0,
            xray_window_dip: 0.60,
            going_down: true,
            continuation_start_m: -1.0,
            continuation_end_m: -1.0,
        },
        ..FrameSnapshot::default()
    };
    let (down_rgba, _) = gpu.validated(|| render_to_rgba(&gpu, &mut renderer, &down_frame, &target)).expect("no validation error").expect("readback");

    let px = |buf: &[u8], x: u32, y: u32| -> [u8; 3] {
        let i = ((y * SZ + x) * 4) as usize;
        [buf[i], buf[i + 1], buf[i + 2]]
    };
    let center_base = linear_luminance(px(&base_rgba, SZ / 2, SZ / 2));
    let center_down = linear_luminance(px(&down_rgba, SZ / 2, SZ / 2));
    assert!(
        center_down > center_base + 0.03,
        "Going DOWN X-Ray window inside 18 m must reveal lower landing underneath: center_down={center_down:.4}, center_base={center_base:.4}"
    );

    // Outside 18 m (x = 240/256 -> ~32 m): active floor stays solid and matches baseline.
    let outer_base = px(&base_rgba, 240, SZ / 2);
    let outer_down = px(&down_rgba, 240, SZ / 2);
    let max_diff = (0..3).map(|c| outer_base[c].abs_diff(outer_down[c])).max().unwrap_or(0);
    assert!(max_diff <= 1, "Going DOWN active floor must stay solid outside 18 m: base={outer_base:?}, down={outer_down:?}");
}

#[test]
fn landing_ghost_2d_onion_skin_inside_vs_outside() {
    use knz_scene::camera::Camera;
    use knz_scene::plan::{FloorPlan, PlanDraw, PlanFrame, PlanLandingGhost, PlanSet, PlanVertex, INK_SLOTS, NO_UNIT};
    use knz_scene::LandingGhostFrame;

    let Some(gpu) = acquire(&GpuOptions::default()) else { return };
    const SZ: u32 = 256;
    let make_plan = |ink: u16| {
        let mut p = FloorPlan::default();
        p.vertices = vec![
            PlanVertex { position: [-40.0, -40.0], ink, unit: NO_UNIT },
            PlanVertex { position: [40.0, -40.0], ink, unit: NO_UNIT },
            PlanVertex { position: [40.0, 40.0], ink, unit: NO_UNIT },
            PlanVertex { position: [-40.0, 40.0], ink, unit: NO_UNIT },
        ];
        p.indices = vec![0, 1, 2, 0, 2, 3];
        p
    };

    let assets = SceneAssets { plans: PlanSet { shell: FloorPlan::default(), floors: vec![make_plan(0), make_plan(1)] }, ..SceneAssets::default() };

    let mut renderer = Renderer::new(&gpu, FORMAT, RendererOptions::default());
    renderer.upload(&gpu, &assets);
    let target = Offscreen::new(&gpu, SZ, SZ, FORMAT, renderer.options().sample_count);

    let mut cam = Camera::new(SZ, SZ);
    cam.set_mode(ViewMode::Plan2d);
    cam.fly_to(Some(0.0), Some(0.0), Some(0.0), Some(105.0), Some(0.0), Some(0.0));
    cam.snap();
    let cam_snap = cam.snapshot(1.0);

    let mut inks = [[0.2, 0.2, 0.25, 1.0]; INK_SLOTS];
    inks[0] = [0.15, 0.18, 0.22, 1.0]; // active floor dark slate
    inks[1] = [0.95, 0.78, 0.20, 1.0]; // destination floor bright amber

    let base_plan = PlanFrame {
        shell_y: 0.0,
        draw_shell: false,
        floors: vec![PlanDraw { floor: 0, y: 0.0, highlight_unit: NO_UNIT }],
        inks,
        outline_pt: 1.0,
        alpha: 1.0,
        context_clarity: 1.0,
        landing_ghost: None,
    };
    let base_frame = FrameSnapshot {
        camera: cam_snap,
        mode: ViewMode::Plan2d,
        clear_color: [0.1, 0.1, 0.1, 1.0],
        light: Theme::STA_NAVI.light,
        plan: Some(base_plan.clone()),
        ..FrameSnapshot::default()
    };
    let (base_rgba, _) = gpu.validated(|| render_to_rgba(&gpu, &mut renderer, &base_frame, &target)).expect("no validation error").expect("readback");

    let ghost_plan = PlanFrame { landing_ghost: Some(PlanLandingGhost { floor: 1, opacity: 0.30, going_down: false }), ..base_plan };
    let ghost_frame = FrameSnapshot {
        camera: cam_snap,
        mode: ViewMode::Plan2d,
        clear_color: [0.1, 0.1, 0.1, 1.0],
        light: Theme::STA_NAVI.light,
        plan: Some(ghost_plan),
        landing: LandingGhostFrame {
            to_floor: Some(1),
            landing_xz: [0.0, 0.0],
            inner_radius_m: 18.0,
            outer_radius_m: 26.0,
            strength: 1.0,
            xray_window_dip: 0.0,
            going_down: false,
            continuation_start_m: -1.0,
            continuation_end_m: -1.0,
        },
        ..FrameSnapshot::default()
    };
    let (ghost_rgba, _) = gpu.validated(|| render_to_rgba(&gpu, &mut renderer, &ghost_frame, &target)).expect("no validation error").expect("readback");

    let px = |buf: &[u8], x: u32, y: u32| -> [u8; 3] {
        let i = ((y * SZ + x) * 4) as usize;
        [buf[i], buf[i + 1], buf[i + 2]]
    };
    let center_base = linear_luminance(px(&base_rgba, SZ / 2, SZ / 2));
    let center_ghost = linear_luminance(px(&ghost_rgba, SZ / 2, SZ / 2));
    assert!(
        center_ghost > center_base + 0.05,
        "2D onion-skin ghost must tint pixels inside 18 m: center_ghost={center_ghost:.4}, center_base={center_base:.4}"
    );

    // Outside 26 m (x = 244/256): onion-skin ghost must fade to 0.
    let outer_base = px(&base_rgba, 244, SZ / 2);
    let outer_ghost = px(&ghost_rgba, 244, SZ / 2);
    let max_diff = (0..3).map(|c| outer_base[c].abs_diff(outer_ghost[c])).max().unwrap_or(0);
    assert!(max_diff <= 1, "2D onion-skin ghost must be invisible outside 26 m: base={outer_base:?}, ghost={outer_ghost:?}");
}
