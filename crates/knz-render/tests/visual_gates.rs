//! Visual gates: golden frames, and contrast after shading.
//!
//! Three checks, each recording today's look so a later change to the theme,
//! the light or the shaders is a reviewed decision and not an accident:
//!
//! 1. **Contrast model** (no GPU, runs everywhere): the exposure-normalised
//!    light rig of [`Theme`] applied to the massing [`Palette`] exactly as
//!    `mesh.wgsl` shades an upward face (including `dark_remap` in dark mode),
//!    then the luminance gap between the wall and every floor fill, and the
//!    WCAG contrast of the route core and rim on every floor fill.
//! 2. **Contrast as rendered** (GPU): the same numbers read back from a
//!    rendered three-quarter frame, by finding the pixels each floor fill and
//!    the route core turned into. The model and the frame must agree.
//! 3. **Golden frames** (GPU): `{light, dark} × {2D plan, 3D oblique stack,
//!    3D single floor}` of the synthetic station against PNGs under
//!    `tests/golden/`, compared in CIEDE2000.
//! 4. **Stack recession** (no GPU, then GPU): the storeys below the active
//!    one, receded by rank through [`knz_scene::recede`] exactly as
//!    `mesh.wgsl` draws them, keep the route at `≥ 4.5:1`, leave the active
//!    storey `≥ 1.35×` the wall/floor relief of the one below it, and drain
//!    railway context to `≤ 0.5×` its chroma; the rendered stack agrees.
//!
//! Strict mode ([`STRICT`]) is enabled as of `PR-V1`: up-facing exposure is
//! normalised so the wall (`Palette::wall`) keeps its `≥ 0.08` luminance lead
//! over every floor fill after shading, the blue route core holds `≥ 3.0:1`
//! (`#1A73E8` light, `#5B9BFF` dark) and its outer rim holds `≥ 5.4:1` on
//! light 3D floors (`#0F4FB8`, `~5.6:1` on paid, `~6.1:1` on free), and
//! `dark_remap` matches the dark plan fills while preserving high-chroma
//! accents (`sat > 0.35`).
//!
//! GPU tests skip when no adapter is usable (as in `render.rs`); set
//! `KNZ_REQUIRE_GPU=1` to make that a failure. Rewrite the goldens after an
//! intended change with `KNZ_UPDATE_GOLDENS=1`; a failing comparison leaves
//! the frame it got and a difference mask under the cargo target's
//! integration-test scratch directory.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use knz_render::{png, render_to_rgba, Gpu, GpuOptions, Offscreen, Renderer, RendererOptions};
use knz_scene::palette::{srgb_to_linear, PlanPalette, Srgb};
use knz_scene::recede::{recede_up_face, VEIL_DARK, VEIL_LIGHT};
use knz_scene::scene::{recession, RECEDE_MAX};
use knz_scene::testkit::{self, nodes, StationOptions};
use knz_scene::theme::dark_remap;
use knz_scene::{CutawayMode, Palette, Scene, SceneAssets, SceneOptions, Theme, ViewMode};

/// Strict visual gates (enabled in `PR-V1`): the wall (`Palette::wall`) ≥ 0.08
/// luminance over every floor fill after shading, route core ≥ 3.0:1 on every
/// floor fill (both themes), light route rim ≥ 5.4:1 on every floor fill, and
/// dark_remap parity + high-chroma accent passthrough.
const STRICT: bool = true;
const WALL_GAP_MIN: f32 = 0.08;
const ROUTE_CONTRAST_MIN: f32 = 3.0;
const ROUTE_RIM_CONTRAST_MIN: f32 = 5.4;
const DARK_ROUTE_CONTRAST_MIN: f32 = 4.5;
/// The route on any receded storey (rim in light, core in dark).
const RECEDED_ROUTE_CONTRAST_MIN: f32 = 4.5;
/// The active storey's wall/floor relief over the storey one rank below it.
const ACTIVE_DOMINANCE_MIN: f32 = 1.35;
/// Railway context past `r = 0.5` keeps at most this share of its chroma.
const RAIL_CHROMA_MAX: f64 = 0.5;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// Golden comparison: at most this share of pixels more than ΔE00 2 off, and
/// at most this share more than ΔE00 12 off (antialiased edges differ a
/// little between adapters).
const GOLDEN_SHARE_OVER_2: f64 = 0.005;
const GOLDEN_SHARE_OVER_12: f64 = 0.001;

fn strict() -> bool {
    STRICT || std::env::var_os("KNZ_STRICT_VISUAL_GATES").is_some()
}

fn acquire() -> Option<Gpu> {
    match Gpu::headless(&GpuOptions::default()) {
        Ok(gpu) => Some(gpu),
        Err(error) => {
            assert!(std::env::var_os("KNZ_REQUIRE_GPU").is_none(), "KNZ_REQUIRE_GPU is set but no adapter is usable: {error}");
            eprintln!("skipped: {error}");
            None
        }
    }
}

// ── Colour science ──────────────────────────────────────────────────────────

fn linear_to_srgb8(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let e = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (e * 255.0 + 0.5) as u8
}

fn luminance_linear([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn luminance8(p: [u8; 3]) -> f32 {
    luminance_linear(p.map(srgb_to_linear))
}

/// WCAG 2 contrast ratio of two relative luminances.
fn contrast(a: f32, b: f32) -> f32 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// sRGB8 → CIE L*a*b* (D65).
fn lab(p: [u8; 3]) -> [f64; 3] {
    let [r, g, b] = p.map(|c| f64::from(srgb_to_linear(c)));
    let x = (0.412_456_4 * r + 0.357_576_1 * g + 0.180_437_5 * b) / 0.950_47;
    let y = 0.212_672_9 * r + 0.715_152_2 * g + 0.072_175_0 * b;
    let z = (0.019_333_9 * r + 0.119_192 * g + 0.950_304_1 * b) / 1.088_83;
    let f = |t: f64| if t > 216.0 / 24_389.0 { t.cbrt() } else { (24_389.0 / 27.0 * t + 16.0) / 116.0 };
    let (fx, fy, fz) = (f(x), f(y), f(z));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// CIEDE2000 colour difference of two sRGB8 pixels.
fn delta_e00(a: [u8; 3], b: [u8; 3]) -> f64 {
    if a == b {
        return 0.0;
    }
    delta_e00_lab(lab(a), lab(b))
}

/// CIEDE2000 colour difference (Sharma, Wu & Dalal 2005), unit weights.
fn delta_e00_lab([l1, a1, b1]: [f64; 3], [l2, a2, b2]: [f64; 3]) -> f64 {
    let c_bar = (a1.hypot(b1) + a2.hypot(b2)) * 0.5;
    let c7 = c_bar.powi(7);
    let g = 0.5 * (1.0 - (c7 / (c7 + 25f64.powi(7))).sqrt());
    let (a1p, a2p) = (a1 * (1.0 + g), a2 * (1.0 + g));
    let (c1p, c2p) = (a1p.hypot(b1), a2p.hypot(b2));
    let hue = |b: f64, a: f64| if b == 0.0 && a == 0.0 { 0.0 } else { b.atan2(a).to_degrees().rem_euclid(360.0) };
    let (h1p, h2p) = (hue(b1, a1p), hue(b2, a2p));
    let dl = l2 - l1;
    let dc = c2p - c1p;
    let dh = if c1p * c2p == 0.0 {
        0.0
    } else if (h2p - h1p).abs() <= 180.0 {
        h2p - h1p
    } else if h2p <= h1p {
        h2p - h1p + 360.0
    } else {
        h2p - h1p - 360.0
    };
    let dh_big = 2.0 * (c1p * c2p).sqrt() * (dh.to_radians() * 0.5).sin();
    let l_bar = (l1 + l2) * 0.5;
    let c_bar_p = (c1p + c2p) * 0.5;
    let h_bar = if c1p * c2p == 0.0 {
        h1p + h2p
    } else if (h1p - h2p).abs() <= 180.0 {
        (h1p + h2p) * 0.5
    } else if h1p + h2p < 360.0 {
        (h1p + h2p + 360.0) * 0.5
    } else {
        (h1p + h2p - 360.0) * 0.5
    };
    let t = 1.0 - 0.17 * (h_bar - 30.0).to_radians().cos() + 0.24 * (2.0 * h_bar).to_radians().cos() + 0.32 * (3.0 * h_bar + 6.0).to_radians().cos()
        - 0.20 * (4.0 * h_bar - 63.0).to_radians().cos();
    let d_theta = 30.0 * (-((h_bar - 275.0) / 25.0).powi(2)).exp();
    let c7p = c_bar_p.powi(7);
    let r_c = 2.0 * (c7p / (c7p + 25f64.powi(7))).sqrt();
    let s_l = 1.0 + 0.015 * (l_bar - 50.0).powi(2) / (20.0 + (l_bar - 50.0).powi(2)).sqrt();
    let s_c = 1.0 + 0.045 * c_bar_p;
    let s_h = 1.0 + 0.015 * c_bar_p * t;
    let r_t = -(2.0 * d_theta).to_radians().sin() * r_c;
    let (l, c, h) = (dl / s_l, dc / s_c, dh_big / s_h);
    (l * l + c * c + h * h + r_t * c * h).sqrt()
}

#[test]
fn ciede2000_matches_the_published_reference_pairs() {
    // Sharma, Wu & Dalal (2005), table 1: pairs 1, 7, 17 and 25.
    for (a, b, want) in [
        ([50.0, 2.6772, -79.7751], [50.0, 0.0, -82.7485], 2.0425),
        ([50.0, 0.0, 0.0], [50.0, -1.0, 2.0], 2.3669),
        ([50.0, 2.5, 0.0], [73.0, 25.0, -18.0], 27.1492),
        ([60.2574, -34.0099, 36.2677], [60.4626, -34.1751, 39.4387], 1.2644),
    ] {
        let got = delta_e00_lab(a, b);
        assert!((got - want).abs() < 1e-4, "{a:?} {b:?}: {got:.4}, want {want}");
        assert!((delta_e00_lab(b, a) - got).abs() < 1e-9, "symmetric");
    }
    // Through sRGB: one 8-bit step of grey is well under the threshold of 2; black to white is 100.
    assert!(delta_e00([128, 128, 128], [129, 129, 129]) < 0.6);
    assert!((delta_e00([0, 0, 0], [255, 255, 255]) - 100.0).abs() < 0.5);
}

// ── Contrast model ──────────────────────────────────────────────────────────

/// What `mesh.wgsl`'s `shade` multiplies an upward face's albedo by
/// (exposure-normalised so the brightest channel is at most 1.0).
fn up_light(theme: &Theme) -> [f32; 3] {
    theme.light.up_light()
}

/// An upward face of `albedo` as the sRGB8 pixel it renders to: the vertex
/// colour quantised to linear 8-bit (as `Srgb::vertex` bakes it), optionally
/// dark-remapped, lit, clamped and encoded.
fn shaded_up(albedo: Srgb, theme: &Theme, is_paper: bool) -> [u8; 3] {
    receded_up(albedo, theme, is_paper, 0.0, false)
}

/// [`shaded_up`] on a storey receded by `r` (`rail` for railway context).
fn receded_up(albedo: Srgb, theme: &Theme, is_paper: bool, r: f32, rail: bool) -> [u8; 3] {
    let light = up_light(theme);
    let v = albedo.vertex();
    let mut lin = [0, 1, 2].map(|i| f32::from(v[i]) / 255.0);
    let scheme = theme.dark_remap.clamp(0.0, 1.0);
    if theme.dark_remap > 0.0 {
        let remapped = dark_remap(lin, is_paper);
        lin = [0, 1, 2].map(|i| lin[i] + (remapped[i] - lin[i]) * scheme);
    }
    recede_up_face(lin, light, r, rail, scheme).map(linear_to_srgb8)
}

fn floor_fills(p: &Palette) -> [(&'static str, Srgb); 6] {
    [
        ("free", p.zone_free),
        ("paid", p.zone_paid),
        ("platform", p.zone_platform),
        ("outdoor", p.zone_outdoor),
        ("facilities", p.zone_facilities),
        ("restricted", p.zone_restricted),
    ]
}

#[test]
fn contrast_after_shading_is_recorded_and_held_in_strict_mode() {
    let (theme, palette) = (Theme::STA_NAVI, Palette::STA_NAVI);
    let light = up_light(&theme);
    // Exposure-normalised daylight rig: brightest channel is 1.000 (no 1.18x clip).
    assert!((light[0] - 1.000).abs() < 0.005 && (light[1] - 0.994).abs() < 0.005 && (light[2] - 0.976).abs() < 0.005, "{light:?}");
    let wall = luminance8(shaded_up(palette.wall, &theme, true));
    let wall_top = luminance8(shaded_up(palette.wall_cap, &theme, true));
    let route = luminance8(theme.route.rgb8());
    let rim = luminance8(theme.route_rim.rgb8());
    println!();
    println!(
        "Up-face light {:.3} / {:.3} / {:.3}; wall #{:06x} → L {:.4}; wall top #{:06x} → L {:.4}",
        light[0], light[1], light[2], palette.wall.0, wall, palette.wall_cap.0, wall_top
    );
    println!(
        "| floor fill | albedo | shaded L | albedo L | wall − floor (shaded) | wall − floor (albedo) | route #{:06x} | rim #{:06x} |",
        theme.route.0, theme.route_rim.0
    );
    println!("|---|---|---|---|---|---|---|---|");
    let mut misses = Vec::new();
    for (name, fill) in floor_fills(&palette) {
        let shaded = luminance8(shaded_up(fill, &theme, false));
        let albedo = luminance_linear(fill.linear());
        let gap = wall - shaded;
        let ratio = contrast(route, shaded);
        let rim_ratio = contrast(rim, shaded);
        println!(
            "| {name} | #{:06x} | {shaded:.4} | {albedo:.4} | {gap:+.4} | {:+.4} | {ratio:.2}:1 | {rim_ratio:.2}:1 |",
            fill.0,
            luminance_linear(palette.wall.linear()) - albedo
        );
        assert!(shaded.is_finite() && (0.0..=1.0).contains(&shaded));
        if gap < WALL_GAP_MIN {
            misses.push(format!("wall − {name} floor = {gap:.4} after shading (needs ≥ {WALL_GAP_MIN})"));
        }
        if ratio < ROUTE_CONTRAST_MIN {
            misses.push(format!("route on {name} floor = {ratio:.2}:1 (needs ≥ {ROUTE_CONTRAST_MIN}:1)"));
        }
        if rim_ratio < ROUTE_RIM_CONTRAST_MIN {
            misses.push(format!("route rim on {name} floor = {rim_ratio:.2}:1 (needs ≥ {ROUTE_RIM_CONTRAST_MIN}:1)"));
        }
    }

    // Dark theme: dark_remap + exposure-normalised dark rig + vivid high-chroma accents.
    let dark = Theme::STA_NAVI_DARK;
    let dark_wall = luminance8(shaded_up(palette.wall, &dark, true));
    let dark_route = luminance8(dark.route.rgb8());
    for (name, fill) in floor_fills(&palette) {
        let shaded = luminance8(shaded_up(fill, &dark, false));
        let ratio = contrast(dark_route, shaded);
        if dark_wall <= shaded + 0.04 {
            misses.push(format!("dark wall L {dark_wall:.4} did not separate from dark {name} floor L {shaded:.4}"));
        }
        if ratio < DARK_ROUTE_CONTRAST_MIN {
            misses.push(format!("dark route on {name} floor = {ratio:.2}:1 (needs ≥ {DARK_ROUTE_CONTRAST_MIN}:1)"));
        }
    }
    // dark_remap floors agree with Kanizu's dark plan fills within ΔE00 6.
    for (name, baked, plan_dark) in [("free", palette.zone_free, PlanPalette::DARK.free), ("paid", palette.zone_paid, PlanPalette::DARK.paid)] {
        let remapped = dark_remap(baked.linear(), false).map(linear_to_srgb8);
        let de = delta_e00(remapped, plan_dark.rgb8());
        if de > 6.0 {
            misses.push(format!("dark_remap {name} ΔE00 = {de:.2} against PlanPalette::DARK (needs ≤ 6.0)"));
        }
    }
    // High-chroma accents (sat > 0.35) pass through dark_remap untouched.
    for (name, accent) in [("tactile", palette.tactile), ("shaft_cap", palette.shaft_cap), ("gate_green", palette.gate_green)] {
        let remapped = dark_remap(accent.linear(), false).map(linear_to_srgb8);
        let de = delta_e00(remapped, accent.rgb8());
        if de > 1.0 {
            misses.push(format!("dark_remap crushed high-chroma accent {name} #{:06x} → {remapped:?} (ΔE00 {de:.2})", accent.0));
        }
    }

    println!("strict-mode misses today: {}", misses.len());
    misses.iter().for_each(|m| println!("  {m}"));
    if strict() {
        assert!(misses.is_empty(), "contrast after shading: {misses:#?}");
    }
}

// ── Stack recession ─────────────────────────────────────────────────────────

/// Chroma (CIE C*ab) of an sRGB8 pixel.
fn chroma(p: [u8; 3]) -> f64 {
    let [_, a, b] = lab(p);
    a.hypot(b)
}

/// Chroma of `p` of its own: its distance in `a*b*` from the slate `veil`, which is not quite neutral.
fn chroma_beyond(p: [u8; 3], veil: Srgb) -> f64 {
    let ([_, a, b], [_, va, vb]) = (lab(p), lab(veil.rgb8()));
    (a - va).hypot(b - vb)
}

#[test]
fn the_shader_recedes_with_the_cpu_mirror_constants() {
    let shader = knz_render::SHADERS.iter().find(|(name, _)| *name == "mesh.wgsl").expect("mesh.wgsl").1;
    for (name, veil) in [("VEIL_LIGHT", VEIL_LIGHT), ("VEIL_DARK", VEIL_DARK)] {
        let line = shader.lines().find(|l| l.starts_with(&format!("const {name}"))).expect(name);
        for v in veil.linear() {
            assert!(line.contains(&format!("{v:.4}")), "{name}: `{line}` does not hold {v:.4}");
        }
    }
    // r_i = clamp(1 − 0.62^Δs, 0, 0.82): the active storey is untouched, a full window is capped.
    assert_eq!(recession(0), 0.0);
    assert!((recession(1) - 0.38).abs() < 1e-6 && (recession(2) - 0.6156).abs() < 1e-4);
    assert_eq!(recession(4), RECEDE_MAX);
    assert_eq!(recession(9), RECEDE_MAX);
}

#[test]
fn receded_storeys_keep_the_route_legible_the_active_storey_dominant_and_the_rails_quiet() {
    let palette = Palette::STA_NAVI;
    println!();
    println!("| theme | Δs | r | min route contrast | min dominance (Δs = 1) | max rail chroma share |");
    println!("|---|---|---|---|---|---|");
    let mut misses = Vec::new();
    for (theme_name, theme) in [("light", Theme::STA_NAVI), ("dark", Theme::STA_NAVI_DARK)] {
        let dark = theme.dark_remap > 0.0;
        let veil = if dark { VEIL_DARK } else { VEIL_LIGHT };
        // The route reads by its rim on light floors and by its core on dark ones.
        let route = luminance8(if dark { theme.route.rgb8() } else { theme.route_rim.rgb8() });
        let relief = |r: f32| -> Vec<f32> {
            let wall = luminance8(receded_up(palette.wall, &theme, true, r, false));
            floor_fills(&palette).iter().map(|(_, fill)| (wall - luminance8(receded_up(*fill, &theme, false, r, false))).abs()).collect()
        };
        let active = relief(0.0);
        for steps in 1..=4u32 {
            let r = recession(steps);
            let worst_route = floor_fills(&palette)
                .iter()
                .map(|(_, fill)| contrast(route, luminance8(receded_up(*fill, &theme, false, r, false))))
                .fold(f32::INFINITY, f32::min);
            if worst_route < RECEDED_ROUTE_CONTRAST_MIN {
                misses.push(format!("{theme_name} Δs {steps}: route at {worst_route:.2}:1 on a receded floor (needs ≥ {RECEDED_ROUTE_CONTRAST_MIN}:1)"));
            }
            let dominance = active.iter().zip(relief(r)).map(|(a, b)| a / b.max(1e-4)).fold(f32::INFINITY, f32::min);
            if steps == 1 && dominance < ACTIVE_DOMINANCE_MIN {
                misses.push(format!("{theme_name}: active storey only {dominance:.2}× the relief of the one below (needs ≥ {ACTIVE_DOMINANCE_MIN}×)"));
            }
            // Track beds, and the line colours a railway context carries on its trains (stood in for by the
            // palette's accents): whatever of them has chroma to speak of.
            let rail_share = [palette.ballast, palette.sleeper, palette.rail_head, palette.steel_rail, palette.gate_green, palette.shaft_cap, palette.tactile]
                .iter()
                .filter(|c| chroma(receded_up(**c, &theme, false, 0.0, true)) > 8.0)
                .map(|c| chroma_beyond(receded_up(*c, &theme, false, r, true), veil) / chroma(receded_up(*c, &theme, false, 0.0, true)))
                .fold(0.0f64, f64::max);
            if r >= 0.5 && rail_share > RAIL_CHROMA_MAX {
                misses.push(format!("{theme_name} Δs {steps}: railway context keeps {:.0}% of its chroma (needs ≤ 50%)", rail_share * 100.0));
            }
            println!(
                "| {theme_name} | {steps} | {r:.3} | {worst_route:.2}:1 | {} | {rail_share:.2} |",
                if steps == 1 { format!("{dominance:.2}×") } else { "–".into() }
            );
        }
        // Without recession (every storey drawn as the active one) nothing dominates.
        let flat = active.iter().zip(relief(0.0)).map(|(a, b)| a / b.max(1e-4)).fold(f32::INFINITY, f32::min);
        assert!(flat < ACTIVE_DOMINANCE_MIN, "the dominance gate means something: {flat:.2}× with no recession");
    }
    // Wayfinding accents keep about half their chroma one rank down, where plain fills lose most of theirs.
    let theme = Theme::STA_NAVI;
    for accent in [palette.tactile, palette.shaft_cap, palette.gate_green] {
        let share = chroma(receded_up(accent, &theme, false, recession(1), false)) / chroma(receded_up(accent, &theme, false, 0.0, false));
        assert!(share > 0.5, "accent #{:06x} keeps only {:.0}% of its chroma", accent.0, share * 100.0);
    }
    misses.iter().for_each(|m| println!("  {m}"));
    assert!(misses.is_empty(), "stack recession: {misses:#?}");
}

// ── Rendering ───────────────────────────────────────────────────────────────

struct Station {
    gpu: Gpu,
    package: Arc<knz_core::LoadedPackage>,
    assets: Arc<SceneAssets>,
    renderer: Renderer,
}

impl Station {
    fn new() -> Option<Self> {
        let gpu = acquire()?;
        let package = testkit::open_station(&StationOptions::v1_2());
        let assets = Arc::new(SceneAssets::from_package(&package, &SceneOptions::default()).expect("decode"));
        let renderer = gpu
            .validated(|| {
                let mut renderer = Renderer::new(&gpu, FORMAT, RendererOptions::default());
                renderer.upload(&gpu, &assets);
                renderer
            })
            .expect("pipelines and upload are valid under WebGL2 limits");
        Some(Self { gpu, package, assets, renderer })
    }

    /// The fixed views of the matrix: the concourse plan, and the hero three-quarter view
    /// of the upper platform, every storey stacked ("All floors") and spread or the
    /// platform alone (`single`); all with the long route.
    fn scene(&self, mode: ViewMode, theme: Theme, width: u32, height: u32) -> Scene {
        self.scene_with(mode, CutawayMode::Stack, theme, width, height)
    }

    fn scene_with(&self, mode: ViewMode, cutaway: CutawayMode, theme: Theme, width: u32, height: u32) -> Scene {
        let mut scene = Scene::new(self.assets.clone(), width, height);
        scene.set_theme(theme);
        scene.set_cutaway_mode(cutaway);
        scene.set_mode(mode);
        let (y, explode) = match mode {
            ViewMode::Plan2d => (0.0, 1.0),
            ViewMode::Oblique3d => (11.0, 1.8),
        };
        scene.set_active_floor(self.assets.floor_at(y).expect("floor"));
        scene.frame_station();
        scene.settle();
        scene.set_explode(explode);
        scene.set_route(Some(testkit::plan_route(&self.package, nodes::ENTRANCE, nodes::PLATFORM_3F)));
        scene.frame_station();
        scene.settle();
        scene
    }

    /// The ground-floor concourse alone in 3D, framed on its slab, with the long route.
    fn concourse(&self, theme: Theme, width: u32, height: u32) -> Scene {
        let mut scene = self.scene_with(ViewMode::Oblique3d, CutawayMode::SingleFloor, theme, width, height);
        scene.set_active_floor(self.assets.floor_at(0.0).expect("1F"));
        scene.frame_station();
        scene.settle();
        scene
    }

    fn shoot(&mut self, scene: &mut Scene, width: u32, height: u32) -> Vec<u8> {
        scene.settle();
        let frame = scene.snapshot();
        let target = Offscreen::new(&self.gpu, width, height, FORMAT, self.renderer.options().sample_count);
        let (rgba, _) = self.gpu.validated(|| render_to_rgba(&self.gpu, &mut self.renderer, &frame, &target)).expect("no validation error").expect("readback");
        rgba
    }
}

fn rgb(p: &[u8]) -> [u8; 3] {
    [p[0], p[1], p[2]]
}

/// The pixels within one 8-bit step per channel of `want`: how many, and their mean luminance.
fn cluster(rgba: &[u8], want: [u8; 3]) -> (usize, f32) {
    let hits: Vec<f32> = rgba.chunks_exact(4).map(rgb).filter(|p| p.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 1)).map(luminance8).collect();
    (hits.len(), hits.iter().sum::<f32>() / hits.len().max(1) as f32)
}

#[test]
fn contrast_as_rendered_matches_the_model() {
    const W: u32 = 640;
    const H: u32 = 400;
    let Some(mut station) = Station::new() else { return };
    let theme = Theme::STA_NAVI;
    let palette = station.assets.palette;
    let total = (W * H) as usize;
    // The floors: the concourse alone in 3D, where every fill shows at r = 0.
    let mut scene = station.concourse(theme, W, H);
    let overview = station.shoot(&mut scene, W, H);
    // The route: framed whole its ribbon is a few pixels wide and its core
    // never resolves, so close up on the middle of its run on the active storey.
    let route = scene.route().expect("a route").clone();
    let active_y = station.assets.floors[scene.active_floor()].y;
    let on_active: Vec<_> = route.points.iter().filter(|p| p.hop_floor_y.iter().all(|y| (y - active_y).abs() < 0.5)).collect();
    let middle = on_active[on_active.len() / 2].enu;
    scene.camera_mut().fly_to(Some(middle[0]), Some(middle[1]), Some(middle[2]), Some(16.0), None, None);
    let close = station.shoot(&mut scene, W, H);

    let (route_px, route_l) = cluster(&close, theme.route.rgb8());
    let (top_px, top_l) = cluster(&overview, shaded_up(palette.wall_cap, &theme, true));
    println!();
    println!("Rendered 3D oblique {W}x{H}, light theme: route core {route_px} px at L {route_l:.4} (close-up); wall tops {top_px} px at L {top_l:.4}");
    println!("| floor fill | model pixel | rendered px | rendered L | model L | wall top − floor | route core on it |");
    println!("|---|---|---|---|---|---|---|");
    let mut seen = 0;
    for (name, fill) in floor_fills(&palette) {
        let want = shaded_up(fill, &theme, false);
        let (n, l) = cluster(&overview, want);
        let model = luminance8(want);
        let shown = n * 1000 > total;
        println!(
            "| {name} | #{:02x}{:02x}{:02x} | {n} | {} | {model:.4} | {} | {} |",
            want[0],
            want[1],
            want[2],
            if shown { format!("{l:.4}") } else { "–".into() },
            if shown && top_px > 0 { format!("{:+.4}", top_l - l) } else { "–".into() },
            if shown && route_px > 0 { format!("{:.2}:1", contrast(route_l, l)) } else { "–".into() }
        );
        if shown {
            seen += 1;
            // The frame is the model, to within the step of rounding the cluster allows.
            assert!((l - model).abs() < 0.01, "{name}: rendered L {l:.4}, model {model:.4}");
        }
    }
    assert!(route_px > 200, "the route core resolves in the close-up: {route_px} px");
    assert!((route_l - luminance8(theme.route.rgb8())).abs() < 0.005, "the route core is drawn unlit: L {route_l:.4}");
    assert!(seen >= 4, "most floor fills are found in the frame");
    let (free_px, _) = cluster(&overview, shaded_up(palette.zone_free, &theme, false));
    let (paid_px, _) = cluster(&overview, shaded_up(palette.zone_paid, &theme, false));
    assert!(free_px * 50 > total && paid_px * 200 > total, "free {free_px} px, paid {paid_px} px");

    // Dark theme 3D oblique: remapped floors match the model and dark route core resolves.
    let dark = Theme::STA_NAVI_DARK;
    let mut dark_scene = station.concourse(dark, W, H);
    let dark_overview = station.shoot(&mut dark_scene, W, H);
    let (dark_free_px, dark_free_l) = cluster(&dark_overview, shaded_up(palette.zone_free, &dark, false));
    let (dark_paid_px, dark_paid_l) = cluster(&dark_overview, shaded_up(palette.zone_paid, &dark, false));
    assert!(dark_free_px * 50 > total && dark_paid_px * 200 > total, "dark free {dark_free_px} px, dark paid {dark_paid_px} px");
    assert!((dark_free_l - luminance8(shaded_up(palette.zone_free, &dark, false))).abs() < 0.01);
    assert!((dark_paid_l - luminance8(shaded_up(palette.zone_paid, &dark, false))).abs() < 0.01);
    dark_scene.camera_mut().fly_to(Some(middle[0]), Some(middle[1]), Some(middle[2]), Some(16.0), None, None);
    let dark_close = station.shoot(&mut dark_scene, W, H);
    let (dark_route_px, dark_route_l) = cluster(&dark_close, dark.route.rgb8());
    assert!(dark_route_px > 200, "dark route core resolves in close-up: {dark_route_px} px");
    assert!((dark_route_l - luminance8(dark.route.rgb8())).abs() < 0.005, "dark route core is unlit: L {dark_route_l:.4}");
}

#[test]
fn the_rendered_stack_recedes_as_the_model_does() {
    const W: u32 = 640;
    const H: u32 = 400;
    let Some(mut station) = Station::new() else { return };
    let total = (W * H) as usize;
    let palette = station.assets.palette;
    for theme in [Theme::STA_NAVI, Theme::STA_NAVI_DARK] {
        // 3F active over 2F, 1F and B1F: one, two and three ranks down.
        let mut scene = station.scene(ViewMode::Oblique3d, theme, W, H);
        let frame = station.shoot(&mut scene, W, H);
        let mut found = 0;
        for steps in 1..=3u32 {
            for (name, fill) in floor_fills(&palette) {
                let want = receded_up(fill, &theme, false, recession(steps), false);
                let (n, l) = cluster(&frame, want);
                if n * 1000 > total {
                    found += 1;
                    let model = luminance8(want);
                    assert!((l - model).abs() < 0.01, "Δs {steps} {name}: rendered L {l:.4}, model {model:.4}");
                }
            }
        }
        assert!(found >= 2, "receded floor fills are found in the frame as the model draws them ({found})");
        // The active platform keeps its unreceded fill.
        let (platform, _) = cluster(&frame, shaded_up(palette.zone_platform, &theme, false));
        assert!(platform * 1000 > total, "the active platform is drawn unreceded: {platform} px");
    }
}

// ── Golden frames ───────────────────────────────────────────────────────────

const GOLDEN_W: u32 = 320;
const GOLDEN_H: u32 = 200;

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

/// Decodes an 8-bit RGBA, non-interlaced PNG, the kind [`png::encode_rgba`] writes.
fn decode_png(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "not a PNG");
    let (mut at, mut idat, mut size) = (8, Vec::new(), (0, 0));
    while at + 8 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let kind = &bytes[at + 4..at + 8];
        let data = &bytes[at + 8..at + 8 + len];
        match kind {
            b"IHDR" => {
                size = (u32::from_be_bytes(data[0..4].try_into().unwrap()), u32::from_be_bytes(data[4..8].try_into().unwrap()));
                assert_eq!((data[8], data[9], data[12]), (8, 6, 0), "8-bit RGBA, not interlaced");
            }
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => break,
            _ => {}
        }
        at += 12 + len;
    }
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&idat).expect("zlib stream");
    let (w, h) = size;
    let row = w as usize * 4;
    let mut out = vec![0u8; row * h as usize];
    for y in 0..h as usize {
        let filter = raw[y * (row + 1)];
        let line = &raw[y * (row + 1) + 1..(y + 1) * (row + 1)];
        for x in 0..row {
            let a = if x >= 4 { out[y * row + x - 4] } else { 0 };
            let b = if y > 0 { out[(y - 1) * row + x] } else { 0 };
            let c = if x >= 4 && y > 0 { out[(y - 1) * row + x - 4] } else { 0 };
            let predicted = match filter {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                4 => {
                    let p = i16::from(a) + i16::from(b) - i16::from(c);
                    let (pa, pb, pc) = ((p - i16::from(a)).abs(), (p - i16::from(b)).abs(), (p - i16::from(c)).abs());
                    if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        c
                    }
                }
                other => panic!("PNG filter {other}"),
            };
            out[y * row + x] = line[x].wrapping_add(predicted);
        }
    }
    (w, h, out)
}

#[test]
fn the_png_decoder_reads_what_the_encoder_writes() {
    let rgba: Vec<u8> = (0..7 * 5 * 4).map(|i| (i * 37 % 251) as u8).collect();
    assert_eq!(decode_png(&png::encode_rgba(7, 5, &rgba)), (7, 5, rgba));
}

struct Comparison {
    over_2: f64,
    over_12: f64,
    max: f64,
}

fn compare(golden: &[u8], frame: &[u8]) -> (Comparison, Vec<u8>) {
    let (mut over_2, mut over_12, mut max) = (0usize, 0usize, 0f64);
    let mut mask = Vec::with_capacity(frame.len());
    for (g, f) in golden.chunks_exact(4).zip(frame.chunks_exact(4)) {
        let d = delta_e00(rgb(g), rgb(f));
        over_2 += usize::from(d > 2.0);
        over_12 += usize::from(d > 12.0);
        max = max.max(d);
        let v = (d * 20.0).min(255.0) as u8;
        mask.extend_from_slice(&[v, v, v, 255]);
    }
    let n = (golden.len() / 4).max(1) as f64;
    (Comparison { over_2: over_2 as f64 / n, over_12: over_12 as f64 / n, max }, mask)
}

#[test]
fn world_reference_frames() {
    use knz_core::world::{WorldBase, WorldIndex};
    use knz_scene::testkit::TransitFixture;
    use knz_scene::world::{World, WorldPass};

    let Some(gpu) = acquire() else { return };
    let mut renderer = Renderer::new(&gpu, FORMAT, RendererOptions::default());
    let target = Offscreen::new(&gpu, GOLDEN_W, GOLDEN_H, FORMAT, renderer.options().sample_count);
    let files = testkit::synthetic_world();
    let package = testkit::open_station(&StationOptions { transit: Some(TransitFixture::A), ..StationOptions::v1_2() });
    let assets = Arc::new(SceneAssets::from_package(&package, &SceneOptions::default()).unwrap());
    let index = Arc::new(WorldIndex::from_json_bytes(&files["world-index.v1.json"]).unwrap());
    for (theme_name, theme) in [("light", Theme::STA_NAVI), ("dark", Theme::STA_NAVI_DARK)] {
        let mut scene = Scene::empty(GOLDEN_W, GOLDEN_H);
        scene.set_theme(theme);
        let mut world = World::new(index.clone(), scene.camera_mut());
        world.set_base(WorldBase::from_json_bytes(&files["world-base.v1.json"]).unwrap());
        for view in ["overview", "corridor", "station", "flight"] {
            match view {
                "corridor" => {
                    scene.camera_mut().fly_to(None, None, None, Some(2500.), Some(-0.25), Some(0.75));
                    scene.settle();
                    world.tick(scene.camera_mut(), 0.);
                    for x in 30037..=30040 {
                        for y in 13518..=13520 {
                            world.tile([x, y], &files[&format!("tiles/15/{x}/{y}.glb")]).unwrap();
                        }
                    }
                }
                "station" => {
                    world.mount(scene.camera_mut(), 0, package.manifest().anchor, false);
                    scene.mount_station(assets.clone());
                    scene.camera_mut().fly_to(Some(0.), Some(0.), None, Some(290.), None, None);
                    scene.settle();
                    renderer.upload(&gpu, &assets);
                }
                "flight" => {
                    world.fly_to(scene.camera_mut(), 1, 120., false);
                    for _ in 0..27 {
                        world.tick(scene.camera_mut(), 0.033);
                        if world.should_unmount() {
                            scene.unmount_station();
                            world.unmount(scene.camera_mut());
                            renderer.unmount_station();
                        }
                    }
                    assert!(world.flying() && world.mounted.is_none());
                }
                _ => {}
            }
            let drawn = scene.assets().clone();
            world.prepare(scene.camera_mut(), &drawn);
            let mut snapshot = scene.snapshot();
            world.decorate(&mut snapshot, &drawn);
            let mut render = |frame: &knz_scene::FrameSnapshot| render_to_rgba(&gpu, &mut renderer, frame, &target).unwrap().0;
            let pixels = render(&snapshot);
            if view == "corridor" {
                let (blue, _) = cluster(&pixels, [0, 121, 194]);
                // Isolate tile occlusion from station shells. With the same
                // geometry and no buildings, x-ray opacity must do nothing.
                let mut probe = snapshot.clone();
                probe.world.meshes.retain(|m| m.pass == WorldPass::Building);
                let mut xray_diff = |frame: &mut knz_scene::FrameSnapshot| {
                    frame.route.as_mut().unwrap().xray_alpha = 0.;
                    let off = render(frame);
                    frame.route.as_mut().unwrap().xray_alpha = 1.;
                    let on = render(frame);
                    off.chunks_exact(4).zip(on.chunks_exact(4)).filter(|(a, b)| a != b).count()
                };
                let covered = xray_diff(&mut probe);
                probe.world.meshes.clear();
                let clear = xray_diff(&mut probe);
                println!("{theme_name} corridor: {covered} x-ray pixels, {clear} without tiles, {blue} saturated Demo Line pixels");
                assert_eq!(clear, 0);
                assert!(covered > 0, "buildings must reveal the tinted hidden line");
                assert!(blue > 100, "visible Demo Line must keep its saturated blue");
            }
            if view == "station" {
                // The shader excludes entire buildings by their centroid, not individual vertices.
                assert!((1..=9).contains(&snapshot.world.meshes.len()));
                snapshot.world.context = [-5000., -5000., 5000., 5000.];
                let culled = render(&snapshot);
                assert!(culled != pixels, "tile buildings visible outside station context");
                snapshot.world.meshes.retain(|m| m.pass != WorldPass::Building);
                assert!(culled == render(&snapshot), "context rectangle hides every tile building");
            }
            let name = format!("world-{view}-{theme_name}");
            let path = golden_dir().join(format!("{name}.png"));
            if std::env::var_os("KNZ_UPDATE_GOLDENS").is_some() {
                std::fs::write(path, png::encode_rgba(GOLDEN_W, GOLDEN_H, &pixels)).unwrap();
            } else {
                let (w, h, golden) = decode_png(&std::fs::read(path).unwrap());
                assert_eq!((w, h), (GOLDEN_W, GOLDEN_H));
                let (c, _) = compare(&golden, &pixels);
                assert!(c.over_2 <= GOLDEN_SHARE_OVER_2 && c.over_12 <= GOLDEN_SHARE_OVER_12, "{name}: ΔE00 > 2: {}, > 12: {}", c.over_2, c.over_12);
            }
        }
    }
}

#[test]
fn golden_frames_match_light_dark_plan_and_oblique() {
    let Some(mut station) = Station::new() else { return };
    let update = std::env::var_os("KNZ_UPDATE_GOLDENS").is_some();
    let out_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("visual-gates");
    println!();
    println!("Adapter: {}", station.gpu.describe());
    println!("| golden | ΔE00 > 2 | ΔE00 > 12 | max ΔE00 | verdict |");
    println!("|---|---|---|---|---|");
    let mut failures = Vec::new();
    for (theme_name, theme) in [("light", Theme::STA_NAVI), ("dark", Theme::STA_NAVI_DARK)] {
        for (mode_name, mode, cutaway) in [
            ("plan", ViewMode::Plan2d, CutawayMode::Stack),
            ("oblique", ViewMode::Oblique3d, CutawayMode::Stack),
            ("single_floor", ViewMode::Oblique3d, CutawayMode::SingleFloor),
        ] {
            let name = format!("{theme_name}-{mode_name}");
            let mut scene = station.scene_with(mode, cutaway, theme, GOLDEN_W, GOLDEN_H);
            let frame = station.shoot(&mut scene, GOLDEN_W, GOLDEN_H);
            let path = golden_dir().join(format!("{name}.png"));
            if update {
                std::fs::create_dir_all(golden_dir()).expect("golden dir");
                std::fs::write(&path, png::encode_rgba(GOLDEN_W, GOLDEN_H, &frame)).expect("write golden");
                println!("| {name} | – | – | – | written |");
                continue;
            }
            let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}; record it with KNZ_UPDATE_GOLDENS=1", path.display()));
            let (w, h, golden) = decode_png(&bytes);
            assert_eq!((w, h), (GOLDEN_W, GOLDEN_H), "{name}: golden size");
            let (c, mask) = compare(&golden, &frame);
            let pass = c.over_2 <= GOLDEN_SHARE_OVER_2 && c.over_12 <= GOLDEN_SHARE_OVER_12;
            println!("| {name} | {:.3}% | {:.3}% | {:.2} | {} |", c.over_2 * 100.0, c.over_12 * 100.0, c.max, if pass { "PASS" } else { "FAIL" });
            if !pass {
                std::fs::create_dir_all(&out_dir).expect("scratch dir");
                std::fs::write(out_dir.join(format!("{name}.actual.png")), png::encode_rgba(GOLDEN_W, GOLDEN_H, &frame)).expect("write actual");
                std::fs::write(out_dir.join(format!("{name}.diff.png")), png::encode_rgba(GOLDEN_W, GOLDEN_H, &mask)).expect("write diff");
                failures.push(format!(
                    "{name}: {:.3}% of pixels over ΔE00 2 (max {:.1}%), {:.3}% over 12 (max {:.1}%); frame and mask in {}",
                    c.over_2 * 100.0,
                    GOLDEN_SHARE_OVER_2 * 100.0,
                    c.over_12 * 100.0,
                    GOLDEN_SHARE_OVER_12 * 100.0,
                    out_dir.display()
                ));
            }
        }
    }
    assert!(failures.is_empty(), "golden frames differ (rewrite with KNZ_UPDATE_GOLDENS=1 if intended): {failures:#?}");
}
