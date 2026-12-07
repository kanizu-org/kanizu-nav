//! CI Visibility & Caching Gates for PR-F19 Live 2.5D/3D Cutaway PiP.
//!
//! 1. **Analytical sightline visibility gate (runs unconditionally without a GPU):**
//!    On the synthetic 4-storey station's stair, escalator, and elevator transitions,
//!    verifies that `fs_lit_pip`'s camera-side upper-slab cutback keeps `>= 85%` of
//!    the projected route ribbon inside the PiP unobstructed by overhanging upper slabs.
//! 2. **Headless GPU single-submit dual-pass gate (runs when an adapter is available):**
//!    Renders a 2D main view with an active 3D cutaway PiP in a single submit, verifies
//!    distinct `route_main` / `route_pip` buffers, `>= 85%` visible (unoccluded) route
//!    ribbon pixels inside the PiP, Pass 1 cache reuse (`pip_cached_hit`), and the 30 Hz
//!    redraw rate cap with frozen chevrons.

use std::sync::Arc;

use knz_core::{guidance::Labels, NavSession, Profile, RouteRequest};
use knz_render::{render_to_rgba, Gpu, GpuOptions, Offscreen, Renderer, RendererOptions};
use knz_scene::math::{vec3, Vec3};
use knz_scene::pip::{compute_cutback_plane, is_occluded_by_upper_slab, PipConfig, PIP_MAX_HEIGHT_PX, PIP_MAX_WIDTH_PX, PIP_MIN_REDRAW_INTERVAL_S};
use knz_scene::route::RoutePath;
use knz_scene::testkit::{self, nodes, StationOptions};
use knz_scene::{Scene, SceneAssets, SceneOptions, ViewMode};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const VISIBILITY_MIN_SHARE: f64 = 0.85;

fn plan_guided(pkg: &Arc<knz_core::LoadedPackage>, from_id: u64, to_id: u64, profile: Profile) -> (knz_core::routing::Route, knz_core::guidance::GuidedRoute) {
    let from = pkg.graph().node_index(from_id as u32).expect("from node");
    let to = pkg.graph().node_index(to_id as u32).expect("to node");
    let mut session = NavSession::new(pkg.clone());
    let outcome = session.route(&RouteRequest::new(from, to, profile), 0).expect("route");
    let route = outcome.route().expect("expected valid route").clone();
    let guided = session.guide(&route, &Labels::default());
    (route, guided)
}

#[test]
fn pip_cutback_keeps_at_least_85_percent_of_route_ribbon_unobstructed_analytically() {
    let pkg = testkit::open_station(&StationOptions::v1_2());
    let assets = Arc::new(SceneAssets::from_package(&pkg, &SceneOptions::default()).expect("assets"));
    let mut scene = Scene::new(assets.clone(), 390, 844);

    let mut checked_transitions = 0usize;
    for profile in [Profile::Shortest, Profile::StepFree] {
        let (route, guided) = plan_guided(&pkg, nodes::ENTRANCE, nodes::PLATFORM_3F, profile);
        assert!(!guided.transitions.is_empty(), "{profile:?} route should have vertical transitions");
        scene.set_route(Some(RoutePath::from_route(&route, &pkg)));

        for ti in 0..guided.transitions.len() {
            let plan = scene.plan_transition(&pkg, &guided, ti).expect("transition plan");
            let (cut_plane, cut_origin) = compute_cutback_plane(&plan);
            let tr = &guided.transitions[ti];
            let (p0, p1) = (tr.point_range.0 as usize, (tr.point_range.1 as usize).min(guided.points.len().saturating_sub(1)));
            assert!(p0 <= p1);

            let aspect = 148.0 / 112.0;
            let cam_snap = plan.inset_snapshot(148 * 2, 112 * 2);

            // Collect all slabs strictly above `lower_y_m` up to `upper_y_m`.
            let upper_slabs: Vec<(f32, [f32; 2], [f32; 2])> = assets
                .floors
                .iter()
                .filter(|f| f.y > plan.anchors.lower_y_m + 0.1 && f.y <= plan.anchors.upper_y_m + 0.1)
                .map(|f| {
                    let b = f.slab_bounds();
                    (f.y, [b.min.x, b.min.z], [b.max.x, b.max.z])
                })
                .collect();

            // Sample 16 points per segment across the transition's route polyline (at ribbon lift +0.35 m).
            let mut total = 0usize;
            let mut visible = 0usize;
            for seg in guided.points[p0..=p1].windows(2) {
                let a = Vec3::from_enu(seg[0].xyz) + vec3(0.0, 0.35, 0.0);
                let b = Vec3::from_enu(seg[1].xyz) + vec3(0.0, 0.35, 0.0);
                for s in 0..16 {
                    let t = (s as f32 + 0.5) / 16.0;
                    let pt = a + (b - a) * t;
                    let proj = cam_snap.project(pt);
                    if !proj.in_depth_range {
                        continue;
                    }
                    total += 1;
                    let blocked =
                        upper_slabs.iter().any(|&(sy, smin, smax)| is_occluded_by_upper_slab(&plan.camera, aspect, pt, sy, smin, smax, cut_plane, cut_origin));
                    if !blocked {
                        visible += 1;
                    }
                }
            }
            assert!(total > 0, "transition {ti} produced no projected samples");
            let share = visible as f64 / total as f64;
            assert!(share >= VISIBILITY_MIN_SHARE, "{profile:?} transition {ti} ({:?}): only {:.1}% unobstructed (need >= 85%)", plan.key.kind, share * 100.0);
            checked_transitions += 1;
        }
    }
    assert!(checked_transitions >= 2, "expected multiple transitions verified, got {checked_transitions}");
}

#[test]
fn pip_config_clamps_vram_target_size_and_freezes_chevrons() {
    let cfg = PipConfig {
        enabled: true,
        rect_pt: [16.0, 400.0, 276.0, 600.0], // 260×200 pt expanded
        corner_radius_pt: 14.0,
        expanded: true,
        transition_index: Some(0),
    };
    let px_3x = cfg.target_px(3.0);
    assert!(px_3x[0] <= PIP_MAX_WIDTH_PX && px_3x[1] <= PIP_MAX_HEIGHT_PX, "clamped to VRAM cap: {px_3x:?}");
    let aspect_in = 260.0 / 200.0;
    let aspect_out = px_3x[0] as f32 / px_3x[1] as f32;
    assert!((aspect_in - aspect_out).abs() < 0.02, "aspect preserved: {aspect_in} vs {aspect_out}");

    // Verify frozen chevrons and separate PiP route frame inside FrameSnapshot.
    let pkg = testkit::open_station(&StationOptions::v1_2());
    let assets = Arc::new(SceneAssets::from_package(&pkg, &SceneOptions::default()).expect("assets"));
    let mut scene = Scene::new(assets, 390, 844);
    let (route, guided) = plan_guided(&pkg, nodes::ENTRANCE, nodes::PLATFORM_3F, Profile::Shortest);
    scene.set_route(Some(RoutePath::from_route(&route, &pkg)));
    let plan = scene.plan_transition(&pkg, &guided, 0).expect("plan");
    scene.set_pip_config(cfg);
    scene.set_pip_plan(Some(plan));
    let snap = scene.snapshot();
    assert!(snap.pip.active && snap.pip.ready);
    let pip_route = snap.pip.route.as_ref().expect("PiP route");
    assert_eq!(pip_route.mesh.chevron_speed_mps, 0.0, "PiP chevrons must be frozen");
}

#[test]
fn headless_gpu_dual_pass_pip_renders_caches_caps_at_30hz_and_passes_visibility_gate() {
    let Ok(gpu) = Gpu::headless(&GpuOptions::default()) else {
        assert!(std::env::var_os("KNZ_REQUIRE_GPU").is_none(), "KNZ_REQUIRE_GPU set without adapter");
        return;
    };
    let pkg = testkit::open_station(&StationOptions::v1_2());
    let assets = Arc::new(SceneAssets::from_package(&pkg, &SceneOptions::default()).expect("assets"));
    let mut renderer = gpu
        .validated(|| {
            let mut r = Renderer::new(&gpu, FORMAT, RendererOptions::default());
            r.upload(&gpu, &assets);
            r
        })
        .expect("renderer init");

    let (w, h) = (480u32, 360u32);
    let target = Offscreen::new(&gpu, w, h, FORMAT, renderer.options().sample_count);
    let mut scene = Scene::new(assets.clone(), w, h);
    scene.set_mode(ViewMode::Plan2d);
    let (route, guided) = plan_guided(&pkg, nodes::ENTRANCE, nodes::PLATFORM_3F, Profile::Shortest);
    scene.set_route(Some(RoutePath::from_route(&route, &pkg)));
    scene.frame_station();
    scene.settle();

    let plan = scene.plan_transition(&pkg, &guided, 0).expect("transition 0");
    let rect_pt = [16.0, 140.0, 276.0, 340.0]; // 260×200 pt expanded PiP
    scene.set_pip_config(PipConfig { enabled: true, rect_pt, corner_radius_pt: 14.0, expanded: true, transition_index: Some(0) });
    scene.set_pip_plan(Some(plan.clone()));
    scene.set_route_progress(plan.start_m as f32 + 2.0);

    // Frame 1: Pass 1 renders PiP + Pass 2 composites onto 2D main map in a single submit.
    let mut frame = scene.snapshot();
    let (rgba_with_pip, stats1) = gpu.validated(|| render_to_rgba(&gpu, &mut renderer, &frame, &target)).expect("valid").expect("readback");
    assert!(stats1.pip_rendered && !stats1.pip_cached_hit, "frame 1 should render Pass 1");

    // Frame 2 (static): Pass 1 skipped, cached resolve texture reused!
    scene.tick(0.01);
    scene.snapshot_into(&mut frame);
    let stats2 = gpu.validated(|| renderer.render(&gpu, &frame, &target.attachments)).expect("valid");
    assert!(!stats2.pip_rendered && stats2.pip_cached_hit, "static frame must hit PiP cache");

    // Frame 3 (progress changed, elapsed 0.02 s < 1/30 s): 30 Hz rate cap skips Pass 1!
    scene.set_route_progress(plan.start_m as f32 + 4.0);
    scene.tick(0.01);
    scene.snapshot_into(&mut frame);
    let stats3 = gpu.validated(|| renderer.render(&gpu, &frame, &target.attachments)).expect("valid");
    assert!(!stats3.pip_rendered && stats3.pip_cached_hit, "30 Hz rate cap must skip Pass 1 before 1/30 s");

    // Frame 4 (dt advances past 1/30 s): Pass 1 redraws!
    scene.tick(PIP_MIN_REDRAW_INTERVAL_S + 0.01);
    scene.snapshot_into(&mut frame);
    let stats4 = gpu.validated(|| renderer.render(&gpu, &frame, &target.attachments)).expect("valid");
    assert!(stats4.pip_rendered && !stats4.pip_cached_hit, "dirty frame past 1/30 s must redraw Pass 1");

    // Verify rendered PiP actually shows strong unobstructed route-blue pixels inside `rect_pt`.
    // Count route-blue pixels (high B relative to R, matching Sta.Navi route blue `#1A73E8` / rim `#0F4FB8`)
    // inside the PiP interior, and compare with the exact same PiP rendered without any floor slabs.
    let count_route_blue = |rgba: &[u8]| -> usize {
        let mut n = 0usize;
        for y in (rect_pt[1] as u32 + 12)..(rect_pt[3] as u32 - 12) {
            for x in (rect_pt[0] as u32 + 12)..(rect_pt[2] as u32 - 12) {
                let i = ((y * w + x) * 4) as usize;
                let (r, g, b) = (rgba[i], rgba[i + 1], rgba[i + 2]);
                // Route core (#1A73E8) / rim (#0F4FB8) / beacon has B >> R and noticeable blue chroma.
                if b >= 140 && b > r.saturating_add(45) && b > g.saturating_add(15) {
                    n += 1;
                }
            }
        }
        n
    };

    let with_slabs_blue = count_route_blue(&rgba_with_pip);
    // Render reference frame with floor cutback slabs stripped out (100% unobstructed ribbon baseline).
    let mut no_slabs = frame.clone();
    no_slabs.pip.opaque_cutback.clear();
    no_slabs.pip.cache_key.floors_3d_mask = 0; // force Pass 1 redraw
    no_slabs.pip.clock_s += 1.0;
    let (rgba_no_slabs, stats_ref) = gpu.validated(|| render_to_rgba(&gpu, &mut renderer, &no_slabs, &target)).expect("valid").expect("readback");
    assert!(stats_ref.pip_rendered);
    let baseline_blue = count_route_blue(&rgba_no_slabs);
    assert!(baseline_blue > 50, "expected route ribbon pixels in PiP baseline, got {baseline_blue}");
    let visible_ratio = with_slabs_blue as f64 / baseline_blue as f64;
    assert!(
        visible_ratio >= VISIBILITY_MIN_SHARE,
        "GPU PiP unobstructed ribbon pixel share {:.1}% ({with_slabs_blue}/{baseline_blue}) below 85% gate",
        visible_ratio * 100.0
    );
}

/// A 2D scene with an expanded PiP on transition 0, the traveller 2 m into it.
fn pip_scene(pkg: &Arc<knz_core::LoadedPackage>, assets: &Arc<SceneAssets>, w: u32, h: u32) -> (Scene, f32) {
    let mut scene = Scene::new(assets.clone(), w, h);
    scene.set_mode(ViewMode::Plan2d);
    let (route, guided) = plan_guided(pkg, nodes::ENTRANCE, nodes::PLATFORM_3F, Profile::Shortest);
    scene.set_route(Some(RoutePath::from_route(&route, pkg)));
    scene.frame_station();
    scene.settle();
    let plan = scene.plan_transition(pkg, &guided, 0).expect("transition 0");
    let start_m = plan.start_m as f32;
    scene.set_pip_config(PipConfig { enabled: true, rect_pt: [16.0, 140.0, 276.0, 340.0], corner_radius_pt: 14.0, expanded: true, transition_index: Some(0) });
    scene.set_pip_plan(Some(plan));
    scene.set_route_progress(start_m + 2.0);
    (scene, start_m)
}

#[test]
fn pip_clock_advances_under_reduced_motion_while_chevron_clock_stands_still() {
    let pkg = testkit::open_station(&StationOptions::v1_2());
    let assets = Arc::new(SceneAssets::from_package(&pkg, &SceneOptions::default()).expect("assets"));
    let (mut scene, _) = pip_scene(&pkg, &assets, 480, 360);
    scene.set_reduced_motion(true);
    let before = scene.snapshot();
    scene.tick(PIP_MIN_REDRAW_INTERVAL_S + 0.01);
    let after = scene.snapshot();
    assert_eq!(after.time_s, before.time_s, "reduced motion freezes the chevron clock");
    assert!(
        after.pip.clock_s - before.pip.clock_s >= PIP_MIN_REDRAW_INTERVAL_S,
        "the PiP clock must keep running: {} -> {}",
        before.pip.clock_s,
        after.pip.clock_s
    );
}

#[test]
fn headless_gpu_pip_redraws_dirty_keys_under_reduced_motion_and_reports_deferrals() {
    let Ok(gpu) = Gpu::headless(&GpuOptions::default()) else {
        assert!(std::env::var_os("KNZ_REQUIRE_GPU").is_none(), "KNZ_REQUIRE_GPU set without adapter");
        return;
    };
    let pkg = testkit::open_station(&StationOptions::v1_2());
    let assets = Arc::new(SceneAssets::from_package(&pkg, &SceneOptions::default()).expect("assets"));
    let mut renderer = gpu
        .validated(|| {
            let mut r = Renderer::new(&gpu, FORMAT, RendererOptions::default());
            r.upload(&gpu, &assets);
            r
        })
        .expect("renderer init");
    let (w, h) = (480u32, 360u32);
    let target = Offscreen::new(&gpu, w, h, FORMAT, renderer.options().sample_count);
    let (mut scene, start_m) = pip_scene(&pkg, &assets, w, h);
    scene.set_reduced_motion(true);

    let mut frame = scene.snapshot();
    let first = gpu.validated(|| renderer.render(&gpu, &frame, &target.attachments)).expect("valid");
    assert!(first.pip_rendered && !first.pip_deferred, "frame 1 renders Pass 1");

    // A dirty key inside 1/30 s is held back, and the frame says a redraw is still owed.
    scene.set_route_progress(start_m + 4.0);
    scene.tick(0.01);
    scene.snapshot_into(&mut frame);
    let held = gpu.validated(|| renderer.render(&gpu, &frame, &target.attachments)).expect("valid");
    assert!(!held.pip_rendered && held.pip_cached_hit && held.pip_deferred, "dirty key within 1/30 s is deferred: {held:?}");

    // Past 1/30 s the deferred key renders, though reduced motion froze `time_s` at frame 1.
    scene.tick(PIP_MIN_REDRAW_INTERVAL_S);
    scene.snapshot_into(&mut frame);
    assert_eq!(frame.time_s, 0.0, "reduced motion keeps the chevron clock at 0");
    let caught_up = gpu.validated(|| renderer.render(&gpu, &frame, &target.attachments)).expect("valid");
    assert!(caught_up.pip_rendered && !caught_up.pip_deferred, "deferred key renders once 1/30 s passed: {caught_up:?}");

    // Static afterwards: cached, nothing owed.
    scene.tick(PIP_MIN_REDRAW_INTERVAL_S);
    scene.snapshot_into(&mut frame);
    let idle = gpu.validated(|| renderer.render(&gpu, &frame, &target.attachments)).expect("valid");
    assert!(!idle.pip_rendered && idle.pip_cached_hit && !idle.pip_deferred, "static key reuses the cache: {idle:?}");

    // Another floor-range key change (progress) under reduced motion renders again, not stuck on frame 1.
    scene.set_route_progress(start_m + 8.0);
    scene.tick(PIP_MIN_REDRAW_INTERVAL_S);
    scene.snapshot_into(&mut frame);
    let again = gpu.validated(|| renderer.render(&gpu, &frame, &target.attachments)).expect("valid");
    assert!(again.pip_rendered, "every later dirty key renders under reduced motion: {again:?}");
}
