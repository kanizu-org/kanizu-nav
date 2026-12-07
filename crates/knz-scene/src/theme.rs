//! The colours and light the renderer itself chooses: Kanizu's Sta.Navi theme.
//!
//! Geometry carries its own colours (baked `COLOR_0` in a package, or
//! [`Palette`](crate::palette::Palette) for what this crate synthesises).
//! Everything else on screen — the backdrop, the light, the selection, the
//! route, how faint a ghosted floor is — comes from one [`Theme`]. A
//! [`Scene`](crate::Scene) reads it through
//! [`Scene::theme`](crate::Scene::theme) and nothing else, so a theme
//! exported by Kanizu can later be parsed into this struct and handed to
//! [`Scene::set_theme`](crate::Scene::set_theme) without touching a call site.
//!
//! Values are Kanizu's (`dev`), cited per field, with the Arena 1 route blue
//! (`#1A73E8` light / `#5B9BFF` dark) aligned to all three shells while keeping
//! deep pine (`#144A3F` / `#7FC8B8`) strictly for unit selection:
//!
//! | Kanizu file | What |
//! |---|---|
//! | `crates/kanizu/src/map/view3d/gpu.rs` (`render_frame`, `pack_uniforms`) | clear colour, sun, sky, ground, ambient, light and dark |
//! | `crates/kanizu/src/map/view3d/shader.wgsl` (`shade_color`) | sun and back-light weights |
//! | `crates/kanizu/src/map/view3d/scene.rs` (`rebuild_highlight`) | selection pine |
//! | `crates/kanizu/src/map/view/interactive_3d.rs` (`assembly_ghost_alphas`) | ghost alphas |

use crate::math::{vec3, Vec3};
use crate::palette::{PlanPalette, Srgb};

/// Light or dark appearance for the map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ColorScheme {
    #[default]
    Light,
    Dark,
}

impl ColorScheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }
}

/// Kanizu's shadowless hemisphere light, exposure-normalised so an upward face
/// reaches at most `1.0` on its brightest channel and never clips the baked
/// wall-vs-floor luminance gap.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightRig {
    /// Towards the sun as `(east, north, up)`, not necessarily unit length.
    pub sun_enu: [f32; 3],
    /// Linear RGB arriving from straight up.
    pub sky_color: [f32; 3],
    /// Linear RGB arriving from straight down.
    pub ground_color: [f32; 3],
    /// Weight of the sky / ground hemisphere.
    pub ambient: f32,
    /// Weight of the sun on faces turned towards it.
    pub sun: f32,
    /// Weight of the sun on faces turned towards it or away from it, so no face goes flat.
    pub back: f32,
}

impl LightRig {
    /// Unit vector towards the sun in world space (`+Y` up, `-Z` north).
    pub fn sun_direction(&self) -> Vec3 {
        let [east, north, up] = self.sun_enu;
        vec3(east, up, -north).normalize_or(vec3(0.0, 1.0, 0.0))
    }

    /// Raw (unnormalised) linear RGB arriving on a horizontal up-facing surface.
    pub fn raw_up_light(&self) -> [f32; 3] {
        let sun = self.sun_direction().y;
        let direct = sun.max(0.0) * self.sun + sun.abs() * self.back;
        self.sky_color.map(|c| c * self.ambient + direct)
    }

    /// Exposure scale applied in `mesh.wgsl::shade` so an up-facing face's
    /// brightest channel is at most `1.0`.
    pub fn exposure_scale(&self) -> f32 {
        let up = self.raw_up_light();
        let peak = up[0].max(up[1]).max(up[2]);
        if peak > 1.0 {
            1.0 / peak
        } else {
            1.0
        }
    }

    /// Exposure-normalised linear RGB arriving on an up-facing surface,
    /// matching `mesh.wgsl::shade`.
    pub fn up_light(&self) -> [f32; 3] {
        let scale = self.exposure_scale();
        self.raw_up_light().map(|c| c * scale)
    }
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Maps a baked daylight linear RGB albedo to dark mode without re-exporting
/// station GLBs, mirroring `mesh.wgsl::dark_remap` exactly.
///
/// Architectural surfaces (`sat <= 0.35`) invert lightness while keeping hue,
/// with paper walls lifted `+0.055` so walls stay lighter than floors.
/// High-chroma semantic accents (`sat > 0.35`, smoothstep to `0.55`) pass
/// through so yellow tactile strips, teal lift lids, and green fare gates stay
/// vivid instead of turning olive or brown.
pub fn dark_remap(albedo: [f32; 3], is_paper: bool) -> [f32; 3] {
    let y = 0.2126 * albedo[0] + 0.7152 * albedo[1] + 0.0722 * albedo[2];
    let mut yd = 0.20 + (0.028 - 0.20) * smoothstep(0.1, 0.8, y);
    if is_paper {
        yd += 0.055;
    }
    let chroma_scale = (yd / y.max(0.05)) * 1.8;
    let remapped = albedo.map(|c| (yd + (c - y) * chroma_scale).max(0.0));
    let cmax = albedo[0].max(albedo[1]).max(albedo[2]);
    let cmin = albedo[0].min(albedo[1]).min(albedo[2]);
    let sat = (cmax - cmin) / cmax.max(1e-5);
    let keep = smoothstep(0.35, 0.55, sat);
    [0, 1, 2].map(|i| remapped[i] + (albedo[i] - remapped[i]) * keep)
}

/// Everything the renderer colours by itself, in one place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    /// Linear RGB of the backdrop (the clear colour).
    pub backdrop: [f32; 3],
    pub light: LightRig,
    /// Tint of the selected unit (pine in light mode, soft pine in dark mode).
    pub selection: Srgb,
    /// How far the selected unit's albedo moves towards [`selection`](Self::selection).
    pub selection_strength: f32,
    /// Core of the route ribbon still to walk.
    pub route: Srgb,
    /// Muted slate ink for stale/degraded position halos (aligned with `--sn-color-ink-3`).
    pub ink3: Srgb,
    /// Crisp outer rim around the route core (`>= 5.5:1` on light floors).
    pub route_rim: Srgb,
    /// Core of the route ribbon already walked.
    pub route_done: Srgb,
    /// Halo either side of the ribbon rim.
    pub route_casing: Srgb,
    /// The puck where the route starts.
    pub route_origin: Srgb,
    /// The puck where the route ends.
    pub route_destination: Srgb,
    /// Opacity of the occluded (x-ray) route pass.
    pub route_xray_alpha: f32,
    /// Opacity of a ghosted floor: the storeys above the active one in ghost mode.
    pub ghost_alpha: f32,
    /// `0.0` for daylight baked albedos, `1.0` to apply [`dark_remap`] in `mesh.wgsl`.
    pub dark_remap: f32,
    /// The flat colours of the 2D plan.
    pub plan: PlanPalette,
    /// Width of every plan outline, in logical points.
    pub plan_outline_pt: f32,
}

impl Theme {
    /// Kanizu's Sta.Navi 3D look in daylight.
    pub const STA_NAVI: Self = Self {
        // view3d/gpu.rs `render_frame`: `wgpu::Color { r: 0.88, g: 0.87, b: 0.84 }` on an sRGB target.
        backdrop: [0.88, 0.87, 0.84],
        light: LightRig {
            // view3d/gpu.rs `pack_uniforms`: `sun = [-0.35, -0.45, 0.82]` in Kanizu's (east, north, up).
            sun_enu: [-0.35, -0.45, 0.82],
            sky_color: [1.0, 0.99, 0.96],
            ground_color: [0.86, 0.82, 0.74],
            ambient: 0.72,
            // view3d/shader.wgsl `shade_color`: `sun_dot * 0.42 + back_dot * 0.14`.
            sun: 0.42,
            back: 0.14,
        },
        // view3d/scene.rs: `pine = srgb_hex_to_linear(0x144A3F)`, reserved for selection only.
        selection: Srgb(0x144a3f),
        selection_strength: 0.42,
        // Aligned with all three shells (`--sn-color-route: #1a73e8`).
        route: Srgb(0x1a73e8),
        // Aligned with all three shells (`--sn-color-ink-3: #68707a`).
        ink3: Srgb(0x68707a),
        route_rim: Srgb(0x0f4fb8),
        route_done: Srgb(0x9abef2),
        route_casing: Srgb(0xffffff),
        route_origin: Srgb(0x17803f),
        route_destination: Srgb(0xd63826),
        route_xray_alpha: 0.40,
        // view/interactive_3d.rs `assembly_ghost_alphas`: floors above drop to 0.10.
        ghost_alpha: 0.10,
        dark_remap: 0.0,
        plan: PlanPalette::LIGHT,
        // map/paint.rs `OUTLINE_WIDTH`: one logical pixel at every zoom.
        plan_outline_pt: 1.0,
    };

    /// Kanizu's Sta.Navi 3D look on a dark canvas.
    pub const STA_NAVI_DARK: Self = Self {
        // view3d/gpu.rs `render_frame`: `wgpu::Color { r: 0.012, g: 0.015, b: 0.019 }`.
        backdrop: [0.012, 0.015, 0.019],
        light: LightRig { sky_color: [0.92, 0.95, 1.0], ground_color: [0.55, 0.56, 0.60], ambient: 0.62, ..Self::STA_NAVI.light },
        selection: Srgb(0x7fc8b8),
        route: Srgb(0x5b9bff),
        ink3: Srgb(0x8c949e),
        route_rim: Srgb(0x2e6fd6),
        route_done: Srgb(0x3d5f94),
        route_casing: Srgb(0x0e1418),
        route_xray_alpha: 0.45,
        dark_remap: 1.0,
        plan: PlanPalette::DARK,
        ..Self::STA_NAVI
    };

    /// Built-in theme for `scheme`.
    pub const fn for_scheme(scheme: ColorScheme) -> Self {
        match scheme {
            ColorScheme::Light => Self::STA_NAVI,
            ColorScheme::Dark => Self::STA_NAVI_DARK,
        }
    }

    /// Whether this theme remaps baked light geometry to dark mode.
    pub fn scheme(&self) -> ColorScheme {
        if self.dark_remap >= 0.5 {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::STA_NAVI
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::{linear_to_srgb, Palette};

    #[test]
    fn stanavi_theme_values() {
        let light = Theme::STA_NAVI;
        assert_eq!(light.route.rgb8(), [0x1a, 0x73, 0xe8]);
        assert_eq!(light.ink3.rgb8(), [0x68, 0x70, 0x7a]);
        assert_ne!(light.ink3, light.route, "stale slate halo is distinct from route blue");
        assert_eq!(light.route_rim.rgb8(), [0x0f, 0x4f, 0xb8]);
        assert_eq!(light.route_done.rgb8(), [0x9a, 0xbe, 0xf2]);
        assert_eq!(light.selection.rgb8(), [0x14, 0x4a, 0x3f]);
        assert_ne!(light.selection, light.route, "pine is reserved for selection; route is blue");
        assert_eq!(light.ghost_alpha, 0.10);
        assert_eq!(light.dark_remap, 0.0);
        assert_eq!(light.scheme(), ColorScheme::Light);

        let dark = Theme::STA_NAVI_DARK;
        assert_eq!(dark.route.rgb8(), [0x5b, 0x9b, 0xff]);
        assert_eq!(dark.route_rim.rgb8(), [0x2e, 0x6f, 0xd6]);
        assert_eq!(dark.route_done.rgb8(), [0x3d, 0x5f, 0x94]);
        assert_eq!(dark.route_casing.rgb8(), [0x0e, 0x14, 0x18]);
        assert_eq!(dark.selection.rgb8(), [0x7f, 0xc8, 0xb8]);
        assert_eq!(dark.dark_remap, 1.0);
        assert_eq!(dark.scheme(), ColorScheme::Dark);
        assert_eq!(dark.light.sun_enu, light.light.sun_enu);
        assert_eq!(Theme::for_scheme(ColorScheme::Light), light);
        assert_eq!(Theme::for_scheme(ColorScheme::Dark), dark);
    }

    #[test]
    fn the_sun_is_high_in_the_south_west() {
        let s = Theme::STA_NAVI.light.sun_direction();
        assert!((s.length() - 1.0).abs() < 1e-5);
        // West (-x), south (+z is south), and high.
        assert!(s.x < 0.0 && s.z > 0.0 && s.y > 0.8, "{s:?}");
    }

    #[test]
    fn exposure_normalization_caps_upward_light_at_one() {
        for theme in [Theme::STA_NAVI, Theme::STA_NAVI_DARK] {
            let up = theme.light.up_light();
            let peak = up[0].max(up[1]).max(up[2]);
            assert!((peak - 1.0).abs() < 1e-5, "up light peak {peak} ({up:?})");
            assert!(up.iter().all(|&c| c > 0.9 && c <= 1.0 + 1e-6), "{up:?}");
        }
    }

    #[test]
    fn dark_remap_matches_dark_plan_and_preserves_high_chroma_accents() {
        let p = Palette::STA_NAVI;
        let to_rgb8 = |c: [f32; 3]| c.map(linear_to_srgb);

        // Floors remap near Kanizu's dark plan fills (#2a302e free, #26323b paid).
        let free = to_rgb8(dark_remap(p.zone_free.linear(), false));
        let paid = to_rgb8(dark_remap(p.zone_paid.linear(), false));
        for (got, want) in [(free, PlanPalette::DARK.free.rgb8()), (paid, PlanPalette::DARK.paid.rgb8())] {
            for i in 0..3 {
                assert!(got[i].abs_diff(want[i]) <= 12, "got {got:?}, want {want:?}");
            }
        }
        // Paper walls stay clearly lighter than floors in dark mode.
        let wall = dark_remap(p.wall.linear(), true);
        let floor = dark_remap(p.zone_free.linear(), false);
        let lum = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        assert!(lum(wall) > lum(floor) + 0.04, "wall L {} vs floor L {}", lum(wall), lum(floor));

        // High-chroma accents (sat > 0.35) pass through vivid, never crushed to olive/brown.
        for accent in [p.tactile, p.shaft_cap, p.shaft_cap_blocked, p.gate_green, p.gate_reader] {
            assert_eq!(to_rgb8(dark_remap(accent.linear(), false)), accent.rgb8(), "accent #{:06x}", accent.0);
        }
    }
}
