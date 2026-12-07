//! Stepped stack recession, on the CPU.
//!
//! The exact arithmetic `mesh.wgsl`'s `fs_lit` applies to a storey drawn
//! [`recession`](crate::scene::recession) ranks below the active one, for
//! tests and gates that check what a receded floor looks like without a GPU.
//! The active storey (`r = 0`) is untouched.

use crate::palette::Srgb;

/// What a receded storey veils towards in the light scheme.
pub const VEIL_LIGHT: Srgb = Srgb(0xD8DCE0);
/// What a receded storey veils towards in the dark scheme.
pub const VEIL_DARK: Srgb = Srgb(0x242A30);
/// Recession from which railway context drops every accent.
pub const RAIL_TAME_FROM: f32 = 0.5;

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

fn luminance(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// `(max − min) / max` of a linear colour.
pub fn saturation(c: [f32; 3]) -> f32 {
    let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    (hi - lo) / hi.max(1e-5)
}

/// How much of a wayfinding accent's chroma a receded storey keeps: `1` for
/// high-chroma albedo (`sat ≥ 0.55`), `0` for railway context past
/// [`RAIL_TAME_FROM`].
pub fn accent_keep(albedo: [f32; 3], r: f32, rail: bool) -> f32 {
    if rail && r >= RAIL_TAME_FROM {
        0.0
    } else {
        smoothstep(0.35, 0.55, saturation(albedo))
    }
}

/// A receded albedo: its chroma drained towards its own luminance.
pub fn recede_albedo(albedo: [f32; 3], r: f32, rail: bool) -> [f32; 3] {
    let keep = accent_keep(albedo, r, rail);
    let mut k = r * (1.0 + (0.45 - 1.0) * keep);
    if rail && r >= RAIL_TAME_FROM {
        k = (r + 0.25).min(1.0);
    }
    let y = luminance(albedo);
    mix(albedo, [y; 3], k)
}

/// A lit, receded colour veiled towards cool slate; `scheme` is `0` light .. `1` dark.
pub fn veil(color: [f32; 3], r: f32, keep: f32, scheme: f32) -> [f32; 3] {
    let slate = mix(VEIL_LIGHT.linear(), VEIL_DARK.linear(), scheme);
    mix(color, slate, r * (0.75 + (0.35 - 0.75) * keep))
}

/// An upward face of linear `albedo` under `up_light` (what `shade` multiplies
/// it by), as `fs_lit` draws it on a storey receded by `r`.
pub fn recede_up_face(albedo: [f32; 3], up_light: [f32; 3], r: f32, rail: bool, scheme: f32) -> [f32; 3] {
    let keep = accent_keep(albedo, r, rail);
    let a = recede_albedo(albedo, r, rail);
    let lit = [0, 1, 2].map(|i| (a[i] * up_light[i]).clamp(0.0, 1.0));
    veil(lit, r, keep, scheme)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_active_storey_is_untouched() {
        let c = [0.31, 0.52, 0.12];
        assert_eq!(recede_up_face(c, [1.0; 3], 0.0, false, 0.0), c);
        assert_eq!(recede_up_face(c, [1.0; 3], 0.0, true, 1.0), c);
    }

    #[test]
    fn accents_keep_more_chroma_than_plain_fills() {
        let accent = [0.9, 0.7, 0.02];
        let plain = [0.6, 0.55, 0.5];
        let r = 0.616;
        let chroma = |c: [f32; 3]| c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
        let kept = |c: [f32; 3], rail| chroma(recede_up_face(c, [1.0; 3], r, rail, 0.0)) / chroma(c);
        assert!(kept(accent, false) > 0.4 && kept(accent, false) > 2.0 * kept(plain, false));
        assert!(kept(accent, true) < 0.2, "railway accents are tamed: {}", kept(accent, true));
    }
}
