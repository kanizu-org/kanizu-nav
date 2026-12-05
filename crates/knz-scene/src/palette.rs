//! `Palette::StaNavi` — the sunlit architectural-maquette colours.
//!
//! One table shared by geometry synthesis (`knz-scene` writes these as vertex
//! colours) and by every GPU backend (`knz-render`, or Metal / Filament under
//! Plan B), so the three stay visually identical. Values match the web
//! workbench's `scene/palette.ts`.

/// An sRGB colour as `0xRRGGBB`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Srgb(pub u32);

impl Srgb {
    pub fn rgb8(self) -> [u8; 3] {
        [(self.0 >> 16) as u8, (self.0 >> 8) as u8, self.0 as u8]
    }

    /// Linear-light RGB in `0..1`.
    pub fn linear(self) -> [f32; 3] {
        self.rgb8().map(srgb_to_linear)
    }

    /// Linear-light 8-bit RGBA, the encoding of glTF `COLOR_0` and of
    /// [`Vertex::color`](crate::vertex::Vertex::color).
    pub fn vertex(self) -> [u8; 4] {
        let [r, g, b] = self.linear();
        [quantize(r), quantize(g), quantize(b), 255]
    }

    pub fn vertex_alpha(self, alpha: u8) -> [u8; 4] {
        let [r, g, b, _] = self.vertex();
        [r, g, b, alpha]
    }
}

fn quantize(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

pub fn srgb_to_linear(c: u8) -> f32 {
    let c = f32::from(c) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub fn linear_to_srgb(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0 + 0.5) as u8
}

/// Daylight rig: a warm sun that leads and a cool sky that only fills.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightRig {
    /// Unit vector from the scene towards the sun (world space).
    pub sun_direction: [f32; 3],
    /// Linear RGB radiance of the key light.
    pub sun_color: [f32; 3],
    /// Hemisphere ambient: colour arriving from straight up.
    pub sky_color: [f32; 3],
    /// Hemisphere ambient: colour bounced from below.
    pub ground_color: [f32; 3],
    /// Opacity of the contact shadow the model drops on the studio floor.
    pub ground_shadow: f32,
    /// How dark a wall foot gets from soft elevation AO (`0` = off).
    pub elevation_ao: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub backdrop: Srgb,
    pub slab_side: Srgb,
    pub platform_side: Srgb,
    pub coping: Srgb,
    pub wall: Srgb,
    pub wall_cap: Srgb,
    pub wall_line: Srgb,
    pub rail: Srgb,
    pub stair: Srgb,
    pub stair_side: Srgb,
    pub escalator_tread: Srgb,
    pub escalator_side: Srgb,
    pub handrail: Srgb,
    pub shaft: Srgb,
    pub shaft_door: Srgb,
    pub shaft_reveal: Srgb,
    pub shaft_cap_base: Srgb,
    pub shaft_cap: Srgb,
    pub shaft_cap_blocked: Srgb,
    pub gate_body: Srgb,
    pub gate_reader: Srgb,
    pub gate_green: Srgb,
    pub tactile: Srgb,
    pub ballast: Srgb,
    pub sleeper: Srgb,
    pub steel_rail: Srgb,
    pub selected: Srgb,
    pub walkway_belt: Srgb,
    pub zone_free: Srgb,
    pub zone_paid: Srgb,
    pub zone_platform: Srgb,
    pub zone_outdoor: Srgb,
    pub unit_food: Srgb,
    pub unit_shop: Srgb,
    pub unit_restroom: Srgb,
    pub unit_locker: Srgb,
    pub unit_info: Srgb,
    pub unit_service: Srgb,
    pub glass: Srgb,
    pub train_body: Srgb,
    pub train_stripe: Srgb,
    pub route: Srgb,
    pub route_done: Srgb,
    pub route_casing: Srgb,
    /// The puck where the route starts.
    pub route_origin: Srgb,
    /// The puck where the route ends.
    pub route_destination: Srgb,
    /// Opacity of the occluded (x-ray) route pass.
    pub route_xray_alpha: f32,
    /// Opacity of a ghosted upper floor.
    pub ghost_alpha: f32,
    pub light: LightRig,
}

impl Palette {
    /// The locked Sta.Navi look (ADR-03).
    pub const STA_NAVI: Self = Self {
        backdrop: Srgb(0xf4f4f0),
        slab_side: Srgb(0xdfdeda),
        platform_side: Srgb(0xb8bcbf),
        coping: Srgb(0xe4e4e0),
        wall: Srgb(0xfbf7ef),
        wall_cap: Srgb(0xece8df),
        wall_line: Srgb(0x868b8f),
        rail: Srgb(0xc6ced4),
        stair: Srgb(0xf2f0ea),
        stair_side: Srgb(0xdcd8d0),
        escalator_tread: Srgb(0x5c646e),
        escalator_side: Srgb(0xeaecea),
        handrail: Srgb(0x2c3135),
        shaft: Srgb(0xf7f7f4),
        shaft_door: Srgb(0xc6ced4),
        shaft_reveal: Srgb(0x6a727a),
        shaft_cap_base: Srgb(0xe6e8ea),
        shaft_cap: Srgb(0x0f6d72),
        shaft_cap_blocked: Srgb(0xc8321f),
        gate_body: Srgb(0xdce1e5),
        gate_reader: Srgb(0x2e8fd6),
        gate_green: Srgb(0x1b9e4b),
        tactile: Srgb(0xf5c518),
        ballast: Srgb(0x4f4e4b),
        sleeper: Srgb(0x8a847a),
        steel_rail: Srgb(0x2f3236),
        selected: Srgb(0x0f6d72),
        walkway_belt: Srgb(0x3c4046),
        zone_free: Srgb(0xeeeae0),
        zone_paid: Srgb(0xcfe2f2),
        zone_platform: Srgb(0xf2dcd8),
        zone_outdoor: Srgb(0xe8e5dd),
        unit_food: Srgb(0xeaddd3),
        unit_shop: Srgb(0xe9dde3),
        unit_restroom: Srgb(0xd3dfe0),
        unit_locker: Srgb(0xd1d7db),
        unit_info: Srgb(0xd9e2db),
        unit_service: Srgb(0xdedddb),
        glass: Srgb(0xb9dcea),
        train_body: Srgb(0xe9ecee),
        train_stripe: Srgb(0x1b9e4b),
        route: Srgb(0x1d5fe0),
        route_done: Srgb(0x9db6e8),
        route_casing: Srgb(0xffffff),
        route_origin: Srgb(0x17803f),
        route_destination: Srgb(0xd63826),
        route_xray_alpha: 0.32,
        ghost_alpha: 0.2,
        light: LightRig {
            // The web rig's sun offset (-170, 260, 150), normalised: from the south-west, high.
            sun_direction: [-0.492_7, 0.753_6, 0.434_8],
            // Sun and sky add up to ~1.0 on level ground, so a lit slab keeps its authored value.
            sun_color: [0.93, 0.86, 0.74],
            sky_color: [0.33, 0.37, 0.43],
            ground_color: [0.30, 0.28, 0.25],
            ground_shadow: 0.24,
            elevation_ao: 0.16,
        },
    };
}

impl Default for Palette {
    fn default() -> Self {
        Self::STA_NAVI
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locked_reference_colours() {
        let p = Palette::STA_NAVI;
        assert_eq!(p.backdrop.rgb8(), [0xf4, 0xf4, 0xf0]);
        assert_eq!(p.wall.rgb8(), [0xfb, 0xf7, 0xef]);
        // The exporter's linear vertex colour for a warm-ivory wall.
        assert_eq!(p.wall.vertex(), [246, 237, 220, 255]);
        assert_eq!(p.wall_line.vertex(), [61, 66, 70, 255]);
    }

    #[test]
    fn srgb_round_trip() {
        for c in [0u8, 1, 17, 128, 200, 255] {
            assert_eq!(linear_to_srgb(srgb_to_linear(c)), c);
        }
    }

    #[test]
    fn sun_direction_is_unit_and_above_the_horizon() {
        let [x, y, z] = Palette::STA_NAVI.light.sun_direction;
        assert!(((x * x + y * y + z * z).sqrt() - 1.0).abs() < 1e-3 && y > 0.5);
    }
}
