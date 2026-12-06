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
//! Values are Kanizu's (`dev`), cited per field:
//!
//! | Kanizu file | What |
//! |---|---|
//! | `crates/kanizu/src/map/view3d/gpu.rs` (`render_frame`, `pack_uniforms`) | clear colour, sun, sky, ground, ambient, light and dark |
//! | `crates/kanizu/src/map/view3d/shader.wgsl` (`shade_color`) | sun and back-light weights |
//! | `crates/kanizu/src/map/view3d/scene.rs` (`rebuild_highlight`) | selection pine; its soft variant, which kanizu-nav borrows for the walked route |
//! | `crates/kanizu/src/map/network.rs` (`ROUTE`) | route pine |
//! | `crates/kanizu/src/map/view/interactive_3d.rs` (`assembly_ghost_alphas`) | ghost alphas |

use crate::math::{vec3, Vec3};
use crate::palette::{PlanPalette, Srgb};

/// Kanizu's shadowless hemisphere light. A face lit by it is
/// `albedo * (mix(ground, sky, n.up * 0.5 + 0.5) * ambient + sun * max(n·s, 0) + back * |n·s|)`,
/// clamped to `0..1`: there is no shadow map and no ambient occlusion term.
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
}

/// Everything the renderer colours by itself, in one place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    /// Linear RGB of the backdrop (the clear colour).
    pub backdrop: [f32; 3],
    pub light: LightRig,
    /// Tint of the selected unit.
    pub selection: Srgb,
    /// How far the selected unit's albedo moves towards [`selection`](Self::selection).
    pub selection_strength: f32,
    /// Core of the route ribbon still to walk.
    pub route: Srgb,
    /// Core of the route ribbon already walked.
    pub route_done: Srgb,
    /// Halo either side of the ribbon core.
    pub route_casing: Srgb,
    /// The puck where the route starts.
    pub route_origin: Srgb,
    /// The puck where the route ends.
    pub route_destination: Srgb,
    /// Opacity of the occluded (x-ray) route pass.
    pub route_xray_alpha: f32,
    /// Opacity of a ghosted floor: the storeys above the active one in ghost mode.
    pub ghost_alpha: f32,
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
        // view3d/scene.rs: `pine = srgb_hex_to_linear(0x144A3F)`.
        selection: Srgb(0x144a3f),
        selection_strength: 0.42,
        // network.rs: `ROUTE = Rgba(0x144a3fff)`, the deep pine.
        route: Srgb(0x144a3f),
        // kanizu-nav's own choice: Kanizu has no walked-route colour. It borrows
        // `pine_soft` (0x6E978C), which view3d/scene.rs uses for the highlight
        // boxes of items that are not selected.
        route_done: Srgb(0x6e978c),
        route_casing: Srgb(0xffffff),
        route_origin: Srgb(0x17803f),
        route_destination: Srgb(0xd63826),
        route_xray_alpha: 0.32,
        // view/interactive_3d.rs `assembly_ghost_alphas`: floors above drop to 0.10.
        ghost_alpha: 0.10,
        plan: PlanPalette::LIGHT,
        // map/paint.rs `OUTLINE_WIDTH`: one logical pixel at every zoom.
        plan_outline_pt: 1.0,
    };

    /// Kanizu's Sta.Navi 3D look on a dark canvas.
    pub const STA_NAVI_DARK: Self = Self {
        // view3d/gpu.rs `render_frame`: `wgpu::Color { r: 0.012, g: 0.015, b: 0.019 }`.
        backdrop: [0.012, 0.015, 0.019],
        light: LightRig { sky_color: [0.92, 0.95, 1.0], ground_color: [0.55, 0.56, 0.60], ambient: 0.62, ..Self::STA_NAVI.light },
        plan: PlanPalette::DARK,
        ..Self::STA_NAVI
    };
}

impl Default for Theme {
    fn default() -> Self {
        Self::STA_NAVI
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kanizu_values() {
        let t = Theme::STA_NAVI;
        assert_eq!(t.route.rgb8(), [0x14, 0x4a, 0x3f]);
        assert_eq!(t.selection, t.route);
        assert_eq!(t.ghost_alpha, 0.10);
        assert_eq!(Theme::STA_NAVI_DARK.light.sun_enu, t.light.sun_enu);
    }

    #[test]
    fn the_sun_is_high_in_the_south_west() {
        let s = Theme::STA_NAVI.light.sun_direction();
        assert!((s.length() - 1.0).abs() < 1e-5);
        // West (-x), south (+z is south), and high.
        assert!(s.x < 0.0 && s.z > 0.0 && s.y > 0.8, "{s:?}");
    }
}
