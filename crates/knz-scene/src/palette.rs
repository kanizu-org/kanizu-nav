//! `Palette::StaNavi` — the colours synthesised geometry is built in.
//!
//! Kanizu's massing palette, written as vertex colours by everything
//! `knz-scene` builds itself. The renderer's own colours (backdrop, light,
//! selection, route) are a [`Theme`](crate::theme::Theme).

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

/// The colours geometry is built in: what `knz-scene` synthesises
/// (circulation from `circulation_spec.json`, the prop catalog, the testkit
/// station) writes these as vertex colours. A package's own floor meshes
/// carry theirs baked in; what the renderer colours by itself is a
/// [`Theme`](crate::theme::Theme).
///
/// Values are Kanizu's massing palette, `Palette::StaNavi` and its `trim()`
/// in `crates/kanizu-3d/src/massing/palette.rs` (`dev`), so a synthesised
/// stair or prop sits beside an exported floor without a seam. Fields with
/// no Kanizu counterpart say so.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    /// Underside and cut edges of a floor slab (`Area::Restricted`, Kanizu's neutral).
    pub slab_side: Srgb,
    pub platform_side: Srgb,
    pub coping: Srgb,
    pub wall: Srgb,
    /// `wall_top`.
    pub wall_cap: Srgb,
    pub wall_line: Srgb,
    /// Balustrade and fence metal (`fence_post`).
    pub rail: Srgb,
    /// `stair_tread`.
    pub stair: Srgb,
    pub stair_side: Srgb,
    /// `esc_step`.
    pub escalator_tread: Srgb,
    /// `esc_body`.
    pub escalator_side: Srgb,
    pub handrail: Srgb,
    /// `elevator_wall`.
    pub shaft: Srgb,
    /// `elevator_door`.
    pub shaft_door: Srgb,
    /// `elevator_reveal`.
    pub shaft_reveal: Srgb,
    /// `shaft_cap`.
    pub shaft_cap_base: Srgb,
    /// Sta.Navi only: the teal lid that marks a lift from above.
    pub shaft_cap: Srgb,
    /// Sta.Navi only: the lid of a lift out of service.
    pub shaft_cap_blocked: Srgb,
    pub gate_body: Srgb,
    /// `reader`.
    pub gate_reader: Srgb,
    /// `jr_green`.
    pub gate_green: Srgb,
    /// The yellow tactile strip along a platform edge.
    pub tactile: Srgb,
    pub ballast: Srgb,
    pub sleeper: Srgb,
    /// Running rail on a track bed (`rail_head`).
    pub rail_head: Srgb,
    /// Dark steel: train underframes.
    pub steel_rail: Srgb,
    /// `esc_rubber` family: a moving walkway's belt.
    pub walkway_belt: Srgb,
    /// `Area::Free`: outside the gates.
    pub zone_free: Srgb,
    /// `Area::Paid`: inside the gates.
    pub zone_paid: Srgb,
    /// `platform_floor`: the rose-beige platform.
    pub zone_platform: Srgb,
    /// `Area::Circulation`.
    pub zone_outdoor: Srgb,
    /// `Area::Facilities`: shops, restrooms, ticket offices, clinics.
    pub zone_facilities: Srgb,
    /// `Area::Restricted`: information desks, waiting rooms, back of house.
    pub zone_restricted: Srgb,
    /// `locker_body`.
    pub unit_locker: Srgb,
    /// Sta.Navi only: a bench's seat.
    pub bench_seat: Srgb,
    pub glass: Srgb,
    /// Sta.Navi only: rolling stock.
    pub train_body: Srgb,
    pub train_stripe: Srgb,
}

impl Palette {
    /// Kanizu's calibrated daylight massing palette.
    pub const STA_NAVI: Self = Self {
        slab_side: Srgb(0xdfdeda),
        platform_side: Srgb(0xb8bcbf),
        coping: Srgb(0xe4e4e0),
        wall: Srgb(0xfbf7ef),
        wall_cap: Srgb(0xece8df),
        wall_line: Srgb(0x868b8f),
        rail: Srgb(0xc2c9ce),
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
        gate_body: Srgb(0xe4e2dc),
        gate_reader: Srgb(0x1fb6da),
        gate_green: Srgb(0x1b9e4b),
        tactile: Srgb(0xf5c518),
        ballast: Srgb(0x5e5d5a),
        sleeper: Srgb(0x8c867c),
        rail_head: Srgb(0xd6dbe0),
        steel_rail: Srgb(0x2f3236),
        walkway_belt: Srgb(0x3c4046),
        zone_free: Srgb(0xeeeae0),
        zone_paid: Srgb(0xcfe2f2),
        zone_platform: Srgb(0xf2dcd8),
        zone_outdoor: Srgb(0xe8e5dd),
        zone_facilities: Srgb(0xcde5e6),
        zone_restricted: Srgb(0xdfdeda),
        unit_locker: Srgb(0xccd7e0),
        bench_seat: Srgb(0xeaddd3),
        glass: Srgb(0xc8e4f0),
        train_body: Srgb(0xe9ecee),
        train_stripe: Srgb(0x1b9e4b),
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

    /// Kanizu's `stanavi_walls_separate_from_every_floor_fill`: a wall reads apart from any floor.
    #[test]
    fn walls_separate_from_every_floor_fill() {
        let p = Palette::STA_NAVI;
        let luminance = |c: Srgb| {
            let [r, g, b] = c.linear();
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        for floor in [p.zone_free, p.zone_paid, p.zone_platform, p.zone_outdoor, p.zone_facilities, p.zone_restricted] {
            assert!(luminance(p.wall) - luminance(floor) >= 0.08, "{floor:?}");
        }
    }
}
