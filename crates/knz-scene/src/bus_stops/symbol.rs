//! Procedural low-poly 3D bus-stop signs and painted ground bays.
//!
//! World coordinates follow glTF 2.0: `+X` east, `+Y` up, `-Z` north, metres.
//! Signs tilt toward the overhead south camera (`normal = (0, 0.80, 0.60)`),
//! and bays lie flat on level ground with upward (`+Y`) faces.

use std::f32::consts::{FRAC_PI_2, TAU};

use crate::math::{vec3, Vec3};
use crate::mesh::{MaterialClass, TriSoup};
use crate::palette::Srgb;

// Wayfinding palette for signs and painted bays.
const DEEP: Srgb = Srgb(0x093946);
const TEAL: Srgb = Srgb(0x007782);
const GOLD: Srgb = Srgb(0xFFB229);
const WHITE: Srgb = Srgb(0xFFFFFF);
const BLUE: Srgb = Srgb(0x11495A);
const BAY_EDGE: Srgb = Srgb(0x708793);
const BAY_FILL: Srgb = Srgb(0x7AA6AB);

// Tilted sign head basis: +X east, up-plane tilted north & skyward, front normal toward +Z and +Y.
const SIGN_U: Vec3 = vec3(1.0, 0.0, 0.0);
const SIGN_V: Vec3 = vec3(0.0, 0.60, -0.80);
const SIGN_N: Vec3 = vec3(0.0, 0.80, 0.60);

const MAX_CODE_LEN: usize = 4;

// Vector glyph design space: 14 x 24 half-units, stroke width 4 (half-width 2).
const GLYPH_W: f32 = 14.0;
const GLYPH_H: f32 = 24.0;
const GLYPH_GAP: f32 = 3.5;
const GLYPH_HW: f32 = 2.0;

#[inline]
fn col(c: Srgb) -> [u8; 4] {
    c.vertex()
}

/// Normalizes an optional stop code to at most 4 uppercase ASCII `[A-Z0-9]` bytes.
fn clean_code(code: &str) -> ([u8; MAX_CODE_LEN], usize) {
    let mut out = [0u8; MAX_CODE_LEN];
    let mut len = 0;
    for b in code.bytes() {
        let up = b.to_ascii_uppercase();
        if up.is_ascii_uppercase() || up.is_ascii_digit() {
            out[len] = up;
            len += 1;
            if len == MAX_CODE_LEN {
                break;
            }
        }
    }
    (out, len)
}

/// Orthonormal 2D drawing plane embedded in world space (`normal = u x v`).
#[derive(Clone, Copy)]
struct Plane {
    origin: Vec3,
    u: Vec3,
    v: Vec3,
    normal: Vec3,
}

impl Plane {
    fn at(&self, x: f32, y: f32) -> Vec3 {
        self.origin + self.u * x + self.v * y
    }

    fn shifted(&self, h: f32, x: f32, y: f32) -> Self {
        Self { origin: self.origin + self.normal * h + self.u * x + self.v * y, ..*self }
    }

    /// Flat front-facing convex polygon (`pts` in CCW 2D order).
    fn fill_convex(&self, mesh: &mut TriSoup, pts: &[(f32, f32)], color: [u8; 4]) {
        if pts.len() < 3 {
            return;
        }
        let p0 = self.at(pts[0].0, pts[0].1);
        for w in pts[1..].windows(2) {
            mesh.tri(p0, self.at(w[0].0, w[0].1), self.at(w[1].0, w[1].1), color, MaterialClass::Matte);
        }
    }

    /// Convex polygon extruded backward along `-normal` by `depth` (front at `origin`).
    fn extrude_convex(&self, mesh: &mut TriSoup, pts: &[(f32, f32)], depth: f32, front: [u8; 4], side: [u8; 4]) {
        let n = pts.len();
        if n < 3 {
            return;
        }
        self.fill_convex(mesh, pts, front);
        if depth <= 1e-6 {
            return;
        }
        let back = -self.normal * depth;
        let q0 = self.at(pts[0].0, pts[0].1) + back;
        for w in pts[1..].windows(2) {
            mesh.tri(q0, self.at(w[1].0, w[1].1) + back, self.at(w[0].0, w[0].1) + back, side, MaterialClass::Matte);
        }
        for i in 0..n {
            let j = (i + 1) % n;
            let pi = self.at(pts[i].0, pts[i].1);
            let pj = self.at(pts[j].0, pts[j].1);
            mesh.quad(pi + back, pj + back, pj, pi, side, MaterialClass::Matte);
        }
    }

    /// Rounded rectangle centered at `(0, 0)` on this plane.
    fn rounded_rect(&self, mesh: &mut TriSoup, size: [f32; 2], r: f32, arc_segs: usize, depth: f32, color: [u8; 4]) {
        let pts = rounded_rect_pts(size[0], size[1], r, arc_segs);
        self.extrude_convex(mesh, &pts, depth, color, color);
    }

    /// Axis-aligned rectangle centered at `(0, 0)` on this plane.
    fn rect(&self, mesh: &mut TriSoup, w: f32, h: f32, color: [u8; 4]) {
        let (hw, hh) = (w * 0.5, h * 0.5);
        mesh.quad(self.at(-hw, -hh), self.at(hw, -hh), self.at(hw, hh), self.at(-hw, hh), color, MaterialClass::Matte);
    }
}

/// CCW 2D perimeter of a rounded rectangle centered at the origin.
fn rounded_rect_pts(w: f32, h: f32, r: f32, arc_segs: usize) -> Vec<(f32, f32)> {
    let r = r.clamp(0.0, 0.5 * w.min(h));
    if r <= 1e-5 || arc_segs == 0 {
        let (hw, hh) = (w * 0.5, h * 0.5);
        return vec![(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)];
    }
    let ix = (w * 0.5 - r).max(0.0);
    let iy = (h * 0.5 - r).max(0.0);
    let centers = [(ix, -iy), (ix, iy), (-ix, iy), (-ix, -iy)];
    let mut pts: Vec<(f32, f32)> = Vec::with_capacity(4 * (arc_segs + 1));
    for (c, &(cx, cy)) in centers.iter().enumerate() {
        let start = (c as f32 - 1.0) * FRAC_PI_2;
        for s in 0..=arc_segs {
            let a = start + (s as f32 / arc_segs as f32) * FRAC_PI_2;
            let (sin, cos) = a.sin_cos();
            let p = (cx + r * cos, cy + r * sin);
            if pts.last().is_none_or(|&(lx, ly)| (p.0 - lx).hypot(p.1 - ly) > 1e-5) {
                pts.push(p);
            }
        }
    }
    if pts.len() > 2 && (pts[0].0 - pts[pts.len() - 1].0).hypot(pts[0].1 - pts[pts.len() - 1].1) <= 1e-5 {
        pts.pop();
    }
    pts
}

/// Vertical cylindrical prism centered at `(base.x, base.z)` spanning `base.y + y[0] .. base.y + y[1]`.
fn disk(mesh: &mut TriSoup, base: Vec3, y: [f32; 2], radius: f32, sides: usize, side: [u8; 4], top: [u8; 4]) {
    let ring: Vec<[f32; 2]> = (0..sides)
        .map(|i| {
            let (sin, cos) = (i as f32 / sides as f32 * TAU).sin_cos();
            [base.x + radius * cos, base.z + radius * sin]
        })
        .collect();
    mesh.prism(&ring, base.y + y[0], base.y + y[1], side, top, MaterialClass::Matte);
}

/// Appends a low-poly 3D bus-stop sign standing on `base` (world Y up).
///
/// The teal plaque faces `+Z` and the sky (`normal = (0, 0.80, 0.60)`), carrying a
/// white front-facing bus pictogram, amber base collar and lower accent bar, dark
/// pole/backing, and up to four uppercase ASCII `[A-Z0-9]` characters when `code`
/// is non-empty. Leaves `mesh.feature` unchanged.
pub(super) fn sign(mesh: &mut TriSoup, base: Vec3, code: &str) {
    if !base.x.is_finite() || !base.y.is_finite() || !base.z.is_finite() {
        return;
    }
    let (deep, teal, gold, white) = (col(DEEP), col(TEAL), col(GOLD), col(WHITE));

    // Base plinth, amber collar and slender pole standing on `base.y`.
    disk(mesh, base, [0.0, 0.12], 0.52, 16, deep, deep);
    disk(mesh, base, [0.12, 0.19], 0.39, 16, deep, gold);
    disk(mesh, base, [0.17, 1.90], 0.094, 10, deep, deep);

    let (glyphs, code_len) = clean_code(code);
    let width = match code_len {
        0 => 1.52,
        1 | 2 => 2.33,
        3 => 2.80,
        _ => 3.27,
    };

    let head = Plane { origin: base + vec3(0.0, 2.04, 0.0), u: SIGN_U, v: SIGN_V, normal: SIGN_N };

    // Dark extruded body, white keyline border, teal field.
    head.rounded_rect(mesh, [width, 1.51], 0.23, 4, 0.19, deep);
    head.shifted(0.019, 0.0, 0.0).rounded_rect(mesh, [width - 0.09, 1.42], 0.195, 4, 0.0, white);
    head.shifted(0.038, 0.0, 0.0).rounded_rect(mesh, [width - 0.205, 1.305], 0.15, 4, 0.0, teal);

    // Front-facing bus pictogram (centered and enlarged when there is no stop code).
    let (left, s) = if code_len > 0 { (-width * 0.5 + 0.63, 1.0) } else { (0.0, 1.16) };
    let mut bus_part = |w: f32, h: f32, r: f32, segs: usize, c: [u8; 4], z: f32, x: f32, y: f32| {
        head.shifted(z, left + s * x, s * y).rounded_rect(mesh, [w * s, h * s], r * s, segs, 0.0, c);
    };
    for x in [-0.235, 0.235] {
        bus_part(0.137, 0.20, 0.037, 2, white, 0.060, x, -0.37);
    }
    bus_part(0.72, 0.754, 0.115, 3, white, 0.077, 0.0, 0.035);
    bus_part(0.565, 0.325, 0.042, 3, deep, 0.094, 0.0, 0.105);
    bus_part(0.282, 0.059, 0.021, 2, teal, 0.094, 0.0, 0.335);
    for x in [-0.217, 0.217] {
        bus_part(0.115, 0.102, 0.040, 2, deep, 0.094, x, -0.195);
    }

    if code_len > 0 {
        draw_code(mesh, &head.shifted(0.081, 0.448, 0.0), &glyphs[..code_len], width - 1.37, 0.78, white);
    }

    // Amber lower accent bar.
    head.shifted(0.076, 0.0, -0.591).rounded_rect(mesh, [width - 0.48, 0.065], 0.016, 1, 0.0, gold);
}

/// Appends a thin painted bus boarding bay over four level-ground perimeter `corners`.
///
/// `corners` may start at any vertex and wind either way. Draws a muted slate-teal
/// outer border, an inset muted teal fill, transverse amber stripes, and (when `code`
/// is non-empty) a deep blue-teal centre plaque with white code glyphs. Leaves
/// `mesh.feature` unchanged.
pub(super) fn bay(mesh: &mut TriSoup, corners: [Vec3; 4], code: &str) {
    if !corners.iter().all(|c| c.x.is_finite() && c.y.is_finite() && c.z.is_finite()) {
        return;
    }

    let ground_y = (corners[0].y + corners[1].y + corners[2].y + corners[3].y) * 0.25;
    let mut xz = corners.map(|c| [c.x, c.z]);

    // Signed shoelace area in (x, z): negative means CCW seen from +Y.
    let area2 = signed_area2_xz(&xz);
    if area2.abs() < 1e-4 {
        return;
    }
    if area2 > 0.0 {
        xz.reverse();
    }

    let (edge_col, fill_col, gold, blue, white) = (col(BAY_EDGE), col(BAY_FILL), col(GOLD), col(BLUE), col(WHITE));

    // Thin outer border pad resting on `ground_y`.
    mesh.prism(&xz, ground_y, ground_y + 0.044, edge_col, edge_col, MaterialClass::Matte);

    let center_xz = centroid_xz(&xz);
    let (long, across, short_len) = bay_frame(&xz);
    let inset_dist = 0.165_f32.min(short_len * 0.25);

    // Mitre-inset muted teal interior fill.
    let inner_xz = inset_quad_xz(&xz, inset_dist);
    let active_xz = if let Some(ref inner) = inner_xz {
        let p = |i: usize| vec3(inner[i][0], ground_y + 0.071, inner[i][1]);
        mesh.quad(p(0), p(1), p(2), p(3), fill_col, MaterialClass::Matte);
        inner
    } else {
        &xz
    };

    // Clearance from centre to the inset boundary along ±across and ±long.
    let half_across = ray_clearance_xz(active_xz, center_xz, [across.x, across.z]).min(ray_clearance_xz(active_xz, center_xz, [-across.x, -across.z]));
    let half_long = ray_clearance_xz(active_xz, center_xz, [long.x, long.z]).min(ray_clearance_xz(active_xz, center_xz, [-long.x, -long.z]));

    let base_plane = Plane { origin: vec3(center_xz[0], ground_y + 0.104, center_xz[1]), u: across, v: long, normal: Vec3::UP };

    let (glyphs, code_len) = clean_code(code);
    let mut plaque_half_long = 0.0f32;
    if code_len > 0 && half_across > 0.12 && half_long > 0.12 {
        let fit_w = (half_across * 2.0 - 0.10).max(0.0);
        let fit_h = (half_long * 2.0 - 0.10).max(0.0);
        let scale = (fit_w / 2.54).min(fit_h / 1.57).min(1.0);
        if scale > 0.10 {
            let (pw, ph, pr) = (2.54 * scale, 1.57 * scale, 0.18 * scale);
            base_plane.rounded_rect(mesh, [pw, ph], pr, 4, 0.0, blue);
            draw_code(mesh, &base_plane.shifted(0.025, 0.0, 0.0), &glyphs[..code_len], 2.15 * scale, 1.01 * scale, white);
            plaque_half_long = ph * 0.5;
        }
    }

    // Pair of transverse amber stripes flanking the centre plaque inside the bay.
    let stripe_w = 2.24_f32.min((half_across * 2.0 - 0.16).max(0.0));
    let stripe_h = 0.18_f32;
    let min_delta = if plaque_half_long > 0.0 { plaque_half_long + stripe_h * 0.5 + 0.25 } else { stripe_h * 0.5 + 0.15 };
    let max_delta = half_long - stripe_h * 0.5 - 0.15;
    if stripe_w > 0.15 && max_delta >= min_delta {
        let delta = 4.35_f32.clamp(min_delta, max_delta);
        for d in [-delta, delta] {
            base_plane.shifted(0.0, 0.0, d).rect(mesh, stripe_w, stripe_h, gold);
        }
    }
}

fn signed_area2_xz(ring: &[[f32; 2]; 4]) -> f32 {
    (0..4).map(|i| ring[i][0] * ring[(i + 1) % 4][1] - ring[(i + 1) % 4][0] * ring[i][1]).sum()
}

fn centroid_xz(ring: &[[f32; 2]; 4]) -> [f32; 2] {
    let mut cx = 0.0f32;
    let mut cz = 0.0f32;
    let mut area2 = 0.0f32;
    for i in 0..4 {
        let (a, b) = (ring[i], ring[(i + 1) % 4]);
        let cross = a[0] * b[1] - b[0] * a[1];
        area2 += cross;
        cx += (a[0] + b[0]) * cross;
        cz += (a[1] + b[1]) * cross;
    }
    if area2.abs() > 1e-6 {
        [cx / (3.0 * area2), cz / (3.0 * area2)]
    } else {
        [(ring[0][0] + ring[1][0] + ring[2][0] + ring[3][0]) * 0.25, (ring[0][1] + ring[1][1] + ring[2][1] + ring[3][1]) * 0.25]
    }
}

/// Canonical `(long, across, short_len)` in world space, invariant to starting corner and winding.
fn bay_frame(xz: &[[f32; 2]; 4]) -> (Vec3, Vec3, f32) {
    let a = [((xz[1][0] - xz[0][0]) + (xz[2][0] - xz[3][0])) * 0.5, ((xz[1][1] - xz[0][1]) + (xz[2][1] - xz[3][1])) * 0.5];
    let b = [((xz[2][0] - xz[1][0]) + (xz[3][0] - xz[0][0])) * 0.5, ((xz[2][1] - xz[1][1]) + (xz[3][1] - xz[0][1])) * 0.5];
    let len_a = a[0].hypot(a[1]);
    let len_b = b[0].hypot(b[1]);

    let canon = |v: [f32; 2], len: f32| -> Vec3 {
        if len <= 1e-6 {
            return vec3(0.0, 0.0, -1.0);
        }
        let (mut x, mut z) = (v[0] / len, v[1] / len);
        // Prefer pointing north (-Z), breaking pure east-west ties toward east (+X).
        if z > 1e-6 || (z.abs() <= 1e-6 && x < 0.0) {
            x = -x;
            z = -z;
        }
        vec3(x, 0.0, z)
    };

    let (ua, ub) = (canon(a, len_a), canon(b, len_b));
    let use_a = if (len_a - len_b).abs() > 1e-4 {
        len_a > len_b
    } else if (ua.z - ub.z).abs() > 1e-4 {
        ua.z < ub.z
    } else {
        ua.x >= ub.x
    };

    let (long, short_len) = if use_a { (ua, len_b) } else { (ub, len_a) };
    let across = long.cross(Vec3::UP).normalize_or(vec3(1.0, 0.0, 0.0));
    (long, across, short_len)
}

/// Mitre-insets a CCW-from-`+Y` quad in `(x, z)` by `dist`, returning `None` if it collapses.
fn inset_quad_xz(xz: &[[f32; 2]; 4], dist: f32) -> Option<[[f32; 2]; 4]> {
    if dist <= 1e-5 {
        return Some(*xz);
    }
    let mut normals = [[0.0f32; 2]; 4];
    for i in 0..4 {
        let j = (i + 1) % 4;
        let (dx, dz) = (xz[j][0] - xz[i][0], xz[j][1] - xz[i][1]);
        let len = dx.hypot(dz);
        if len <= 1e-6 {
            return None;
        }
        // For CCW seen from +Y, UP x (dx, 0, dz) = (dz, 0, -dx) points inward.
        normals[i] = [dz / len, -dx / len];
    }

    let mut out = [[0.0f32; 2]; 4];
    let max_mitre = dist * 3.0;
    for i in 0..4 {
        let np = normals[(i + 3) % 4];
        let nc = normals[i];
        let det = np[0] * nc[1] - np[1] * nc[0];
        let (ox, oz) = if det.abs() > 1e-4 {
            let ox = dist * (nc[1] - np[1]) / det;
            let oz = dist * (np[0] - nc[0]) / det;
            let m = ox.hypot(oz);
            if m > max_mitre {
                (ox * (max_mitre / m), oz * (max_mitre / m))
            } else {
                (ox, oz)
            }
        } else {
            let bx = np[0] + nc[0];
            let bz = np[1] + nc[1];
            let bl = bx.hypot(bz);
            if bl > 1e-5 {
                (bx / bl * dist, bz / bl * dist)
            } else {
                (nc[0] * dist, nc[1] * dist)
            }
        };
        out[i] = [xz[i][0] + ox, xz[i][1] + oz];
    }

    // Keep only non-inverted, strictly interior inset quads.
    if signed_area2_xz(&out) >= -1e-4 {
        return None;
    }
    for &p in &out {
        for i in 0..4 {
            let d = normals[i][0] * (p[0] - xz[i][0]) + normals[i][1] * (p[1] - xz[i][1]);
            if d < -1e-4 {
                return None;
            }
        }
    }
    Some(out)
}

/// Distance from `origin` to the nearest edge of CCW-from-`+Y` quad `xz` along unit `dir`.
fn ray_clearance_xz(xz: &[[f32; 2]; 4], origin: [f32; 2], dir: [f32; 2]) -> f32 {
    let mut best = f32::INFINITY;
    for i in 0..4 {
        let j = (i + 1) % 4;
        let (dx, dz) = (xz[j][0] - xz[i][0], xz[j][1] - xz[i][1]);
        let len = dx.hypot(dz);
        if len <= 1e-6 {
            continue;
        }
        let (nx, nz) = (dz / len, -dx / len);
        let dist = nx * (origin[0] - xz[i][0]) + nz * (origin[1] - xz[i][1]);
        let rate = -(nx * dir[0] + nz * dir[1]);
        if rate > 1e-5 {
            best = best.min((dist / rate).max(0.0));
        }
    }
    if best.is_finite() {
        best
    } else {
        0.0
    }
}

// ── Stroked geometric vector glyphs (`0-9`, `A-Z`) ──────────────────────────

/// Draws `glyphs` centered at `(0, 0)` on `plane`, uniformly scaled to fit `max_w x max_h`.
fn draw_code(mesh: &mut TriSoup, plane: &Plane, glyphs: &[u8], max_w: f32, max_h: f32, color: [u8; 4]) {
    if glyphs.is_empty() || max_w <= 0.0 || max_h <= 0.0 {
        return;
    }
    let n = glyphs.len() as f32;
    let total_w = n * GLYPH_W + (n - 1.0) * GLYPH_GAP;
    let scale = (max_h / GLYPH_H).min(max_w / total_w);
    let x0 = -total_w * 0.5 * scale;
    let y0 = -GLYPH_H * 0.5 * scale;
    let hw = GLYPH_HW * scale;

    for (idx, &ch) in glyphs.iter().enumerate() {
        let gx = x0 + (idx as f32) * (GLYPH_W + GLYPH_GAP) * scale;
        for &stroke in glyph_strokes(ch) {
            draw_polyline(mesh, plane, stroke, (gx, y0), scale, hw, color);
        }
    }
}

/// Renders one glyph polyline with miter joins (`<= 90 deg`) and bevel joins (`> 90 deg`).
fn draw_polyline(mesh: &mut TriSoup, plane: &Plane, pts: &[(u8, u8)], origin: (f32, f32), scale: f32, hw: f32, color: [u8; 4]) {
    if pts.len() < 2 {
        return;
    }
    let map = |p: (u8, u8)| (origin.0 + f32::from(p.0) * scale, origin.1 + f32::from(p.1) * scale);

    let mut dirs: Vec<(f32, f32)> = Vec::with_capacity(pts.len() - 1);
    for w in pts.windows(2) {
        let (a, b) = (map(w[0]), map(w[1]));
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = dx.hypot(dy);
        if len <= 1e-6 {
            dirs.push((0.0, 0.0));
            continue;
        }
        let d = (dx / len, dy / len);
        let l = (-d.1 * hw, d.0 * hw);
        mesh.quad(
            plane.at(a.0 - l.0, a.1 - l.1),
            plane.at(b.0 - l.0, b.1 - l.1),
            plane.at(b.0 + l.0, b.1 + l.1),
            plane.at(a.0 + l.0, a.1 + l.1),
            color,
            MaterialClass::Matte,
        );
        dirs.push(d);
    }

    for i in 1..pts.len() - 1 {
        draw_join(mesh, plane, map(pts[i]), dirs[i - 1], dirs[i], hw, color);
    }
    if pts.len() >= 4 && pts[0] == pts[pts.len() - 1] {
        draw_join(mesh, plane, map(pts[0]), dirs[dirs.len() - 1], dirs[0], hw, color);
    }
}

fn draw_join(mesh: &mut TriSoup, plane: &Plane, p: (f32, f32), d0: (f32, f32), d1: (f32, f32), hw: f32, color: [u8; 4]) {
    let cross = d0.0 * d1.1 - d0.1 * d1.0;
    if cross.abs() < 1e-4 {
        return;
    }
    let (l0, l1) = ((-d0.1, d0.0), (-d1.1, d1.0));
    let (a, b) = if cross > 0.0 { ((-l0.0, -l0.1), (-l1.0, -l1.1)) } else { (l1, l0) };
    let dot = a.0 * b.0 + a.1 * b.1;
    let o = plane.at(p.0, p.1);
    let pa = plane.at(p.0 + a.0 * hw, p.1 + a.1 * hw);
    let pb = plane.at(p.0 + b.0 * hw, p.1 + b.1 * hw);
    if dot >= -1e-4 {
        let k = hw / (1.0 + dot);
        let pm = plane.at(p.0 + (a.0 + b.0) * k, p.1 + (a.1 + b.1) * k);
        mesh.tri(o, pa, pm, color, MaterialClass::Matte);
        mesh.tri(o, pm, pb, color, MaterialClass::Matte);
    } else {
        mesh.tri(o, pa, pb, color, MaterialClass::Matte);
    }
}

/// Geometric sans-serif stroke paths in `[0..=14] x [0..=24]` (stroke width 4).
fn glyph_strokes(ch: u8) -> &'static [&'static [(u8, u8)]] {
    match ch {
        b'0' | b'O' => &[&[(5, 2), (9, 2), (12, 5), (12, 19), (9, 22), (5, 22), (2, 19), (2, 5), (5, 2)]],
        b'1' => &[&[(2, 18), (7, 22), (7, 0)], &[(2, 2), (12, 2)]],
        b'2' => &[&[(2, 17), (2, 19), (5, 22), (9, 22), (12, 19), (12, 16), (2, 4), (2, 2), (13, 2)]],
        b'3' => &[&[(2, 18), (2, 19), (5, 22), (9, 22), (12, 19), (12, 15), (9, 12), (5, 12)], &[(9, 12), (12, 9), (12, 5), (9, 2), (5, 2), (2, 5), (2, 6)]],
        b'4' => &[&[(11, 24), (11, 0)], &[(11, 22), (2, 9), (2, 8), (14, 8)]],
        b'5' => &[&[(13, 22), (2, 22), (2, 13), (9, 13), (12, 10), (12, 5), (9, 2), (5, 2), (2, 5), (2, 6)]],
        b'6' => &[&[(12, 18), (12, 19), (9, 22), (5, 22), (2, 19), (2, 5), (5, 2), (9, 2), (12, 5), (12, 10), (9, 13), (5, 13), (2, 10)]],
        b'7' => &[&[(1, 22), (12, 22), (12, 20), (5, 2), (5, 0)]],
        b'8' => &[
            &[(5, 12), (9, 12), (12, 15), (12, 19), (9, 22), (5, 22), (2, 19), (2, 15), (5, 12)],
            &[(5, 2), (9, 2), (12, 5), (12, 9), (9, 12), (5, 12), (2, 9), (2, 5), (5, 2)],
        ],
        b'9' => &[&[(2, 6), (2, 5), (5, 2), (9, 2), (12, 5), (12, 19), (9, 22), (5, 22), (2, 19), (2, 14), (5, 11), (9, 11), (12, 14)]],
        b'A' => &[&[(2, 0), (2, 4), (6, 22), (8, 22), (12, 4), (12, 0)], &[(3, 8), (11, 8)]],
        b'B' => &[&[(2, 12), (9, 12), (12, 15), (12, 19), (9, 22), (2, 22), (2, 2), (9, 2), (12, 5), (12, 9), (9, 12)]],
        b'C' => &[&[(12, 18), (12, 19), (9, 22), (5, 22), (2, 19), (2, 5), (5, 2), (9, 2), (12, 5), (12, 6)]],
        b'D' => &[&[(2, 2), (8, 2), (12, 6), (12, 18), (8, 22), (2, 22), (2, 2)]],
        b'E' => &[&[(13, 22), (2, 22), (2, 2), (13, 2)], &[(2, 12), (11, 12)]],
        b'F' => &[&[(13, 22), (2, 22), (2, 0)], &[(2, 12), (11, 12)]],
        b'G' => &[&[(12, 18), (12, 19), (9, 22), (5, 22), (2, 19), (2, 5), (5, 2), (9, 2), (12, 5), (12, 11), (7, 11)]],
        b'H' => &[&[(2, 0), (2, 24)], &[(12, 0), (12, 24)], &[(2, 12), (12, 12)]],
        b'I' => &[&[(2, 22), (12, 22)], &[(7, 22), (7, 2)], &[(2, 2), (12, 2)]],
        b'J' => &[&[(11, 24), (11, 5), (8, 2), (5, 2), (2, 5), (2, 7)]],
        b'K' => &[&[(2, 0), (2, 24)], &[(12, 24), (12, 22), (2, 11)], &[(5, 14), (12, 2), (12, 0)]],
        b'L' => &[&[(2, 24), (2, 2), (13, 2)]],
        b'M' => &[&[(2, 0), (2, 22), (7, 8), (12, 22), (12, 0)]],
        b'N' => &[&[(2, 0), (2, 22), (3, 22), (11, 2), (12, 2), (12, 24)]],
        b'P' => &[&[(2, 0), (2, 22), (9, 22), (12, 19), (12, 14), (9, 11), (2, 11)]],
        b'Q' => &[&[(5, 2), (9, 2), (12, 5), (12, 19), (9, 22), (5, 22), (2, 19), (2, 5), (5, 2)], &[(8, 7), (13, 1)]],
        b'R' => &[&[(2, 0), (2, 22), (9, 22), (12, 19), (12, 14), (9, 11), (2, 11)], &[(8, 11), (12, 3), (12, 0)]],
        b'S' => &[&[(12, 18), (12, 19), (9, 22), (5, 22), (2, 19), (2, 15), (5, 13), (9, 11), (12, 9), (12, 5), (9, 2), (5, 2), (2, 5), (2, 6)]],
        b'T' => &[&[(0, 22), (14, 22)], &[(7, 22), (7, 0)]],
        b'U' => &[&[(2, 24), (2, 5), (5, 2), (9, 2), (12, 5), (12, 24)]],
        b'V' => &[&[(2, 24), (2, 20), (6, 2), (8, 2), (12, 20), (12, 24)]],
        b'W' => &[&[(2, 24), (2, 18), (4, 2), (7, 15), (10, 2), (12, 18), (12, 24)]],
        b'X' => &[&[(2, 24), (2, 21), (12, 3), (12, 0)], &[(12, 24), (12, 21), (2, 3), (2, 0)]],
        b'Y' => &[&[(2, 24), (2, 20), (7, 11), (7, 0)], &[(12, 24), (12, 20), (7, 11)]],
        b'Z' => &[&[(1, 22), (12, 22), (12, 20), (2, 4), (2, 2), (13, 2)]],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::NO_FEATURE;

    fn assert_valid_soup(soup: &TriSoup) {
        assert!(!soup.is_empty());
        assert_eq!(soup.feature, NO_FEATURE);
        for v in &soup.vertices {
            assert_eq!(v.feature, NO_FEATURE);
            assert_eq!(v.class, MaterialClass::Matte);
            assert!(v.position.x.is_finite() && v.position.y.is_finite() && v.position.z.is_finite(), "non-finite pos {:?}", v.position);
            assert!(v.normal.x.is_finite() && v.normal.y.is_finite() && v.normal.z.is_finite(), "non-finite normal {:?}", v.normal);
            assert!((v.normal.length() - 1.0).abs() < 1e-3, "non-unit normal {:?}", v.normal);
        }
        for [a, b, c] in soup.triangles() {
            let (pa, pb, pc) = (soup.vertices[a as usize].position, soup.vertices[b as usize].position, soup.vertices[c as usize].position);
            let area2 = (pb - pa).cross(pc - pa).length();
            assert!(area2 > 1e-8, "degenerate triangle: {pa:?} {pb:?} {pc:?}");
        }
    }

    fn has_color(soup: &TriSoup, c: Srgb) -> bool {
        let want = col(c);
        soup.vertices.iter().any(|v| v.color == want)
    }

    #[test]
    fn sign_widths_and_bounds_match_code_length() {
        let cases = [("", 1.52f32), ("1", 2.33), ("B2", 2.33), ("A12", 2.80), ("E104", 3.27)];
        let mut counts = Vec::new();
        for (code, want_w) in cases {
            let mut soup = TriSoup::new();
            sign(&mut soup, Vec3::ZERO, code);
            assert_valid_soup(&soup);
            for c in [DEEP, TEAL, GOLD, WHITE] {
                assert!(has_color(&soup, c), "code={code:?} missing {c:?}");
            }
            let b = soup.bounds();
            assert!((b.extent().x - want_w).abs() < 0.02, "code={code:?} width={} want={want_w}", b.extent().x);
            assert!(b.min.y.abs() < 1e-4, "base should rest on y=0, got {}", b.min.y);
            assert!(b.max.y > 2.4 && b.max.y < 2.65, "unexpected sign height {}", b.max.y);
            // Teal face normals point toward +Z and sky (+Y).
            let teal = col(TEAL);
            assert!(soup.vertices.iter().filter(|v| v.color == teal).all(|v| (v.normal - SIGN_N).length() < 1e-4), "teal face should face +Z and +Y");
            counts.push(soup.triangle_count());
        }
        assert!(counts[1] > counts[0], "coded sign should add glyph triangles");
        assert!(counts[4] < 600, "sign should stay low-poly, got {} tris", counts[4]);
    }

    #[test]
    fn sign_translates_cleanly_and_quantizes_to_one_chunk() {
        let offset = vec3(42.5, 3.25, -18.75);
        let (mut a, mut b) = (TriSoup::new(), TriSoup::new());
        sign(&mut a, Vec3::ZERO, "B12");
        sign(&mut b, offset, "B12");
        assert_eq!(a.vertices.len(), b.vertices.len());
        for (va, vb) in a.vertices.iter().zip(&b.vertices) {
            assert!(((vb.position - va.position) - offset).length() < 1e-4);
            assert!((vb.normal - va.normal).length() < 1e-3);
        }
        let chunks = b.into_chunks();
        assert_eq!(chunks.len(), 1);
        assert!(chunks[0].triangle_count() > 200);
    }

    #[test]
    fn bay_renders_layers_and_respects_empty_code() {
        let corners = [vec3(-1.5, 2.0, -6.0), vec3(1.5, 2.0, -6.0), vec3(1.5, 2.0, 6.0), vec3(-1.5, 2.0, 6.0)];

        let mut coded = TriSoup::new();
        bay(&mut coded, corners, "A3");
        assert_valid_soup(&coded);
        for c in [BAY_EDGE, BAY_FILL, GOLD, BLUE, WHITE] {
            assert!(has_color(&coded, c), "coded bay missing {c:?}");
        }
        let b = coded.bounds();
        assert!(b.min.x >= -1.501 && b.max.x <= 1.501 && b.min.z >= -6.001 && b.max.z <= 6.001, "bounds overflow: {b:?}");
        assert!((b.min.y - 2.0).abs() < 1e-4 && b.max.y > 2.12 && b.max.y < 2.14, "bay y bounds: {b:?}");

        // Top painted layers must all face +Y.
        for c in [BAY_FILL, GOLD, BLUE, WHITE] {
            let want = col(c);
            assert!(coded.vertices.iter().filter(|v| v.color == want).all(|v| (v.normal - Vec3::UP).length() < 1e-4));
        }

        let mut bare = TriSoup::new();
        bay(&mut bare, corners, "");
        assert_valid_soup(&bare);
        assert!(has_color(&bare, BAY_EDGE) && has_color(&bare, BAY_FILL) && has_color(&bare, GOLD));
        assert!(!has_color(&bare, BLUE) && !has_color(&bare, WHITE));
    }

    #[test]
    fn bay_is_invariant_to_corner_start_and_winding() {
        let rect = |half_x: f32, half_z: f32, angle: f32| -> [Vec3; 4] {
            let (s, c) = angle.sin_cos();
            let rot = |x: f32, z: f32| vec3(10.0 + x * c - z * s, 1.5, -5.0 + x * s + z * c);
            [rot(-half_x, -half_z), rot(half_x, -half_z), rot(half_x, half_z), rot(-half_x, half_z)]
        };

        // North-south, east-west, oblique, and square bays.
        for base in [rect(1.5, 6.0, 0.0), rect(6.0, 1.5, 0.0), rect(1.6, 5.8, 0.65), rect(3.0, 3.0, 0.0)] {
            let mut reference = TriSoup::new();
            bay(&mut reference, base, "9B");
            let ref_bounds = reference.bounds();
            let ref_tris = reference.triangle_count();
            let gold = col(GOLD);
            let white = col(WHITE);
            let layer_bounds = |soup: &TriSoup, target: [u8; 4]| {
                let mut a = crate::math::Aabb::EMPTY;
                for v in soup.vertices.iter().filter(|v| v.color == target) {
                    a.grow(v.position);
                }
                a
            };
            let ref_gold = layer_bounds(&reference, gold);
            let ref_white = layer_bounds(&reference, white);

            for rev in [false, true] {
                for start in 0..4 {
                    let mut perm = base;
                    if rev {
                        perm.reverse();
                    }
                    perm.rotate_left(start);
                    let mut soup = TriSoup::new();
                    bay(&mut soup, perm, "9B");
                    assert_valid_soup(&soup);
                    assert_eq!(soup.triangle_count(), ref_tris);
                    let b = soup.bounds();
                    assert!((b.min - ref_bounds.min).length() < 1e-4 && (b.max - ref_bounds.max).length() < 1e-4);
                    let g = layer_bounds(&soup, gold);
                    assert!((g.min - ref_gold.min).length() < 1e-4 && (g.max - ref_gold.max).length() < 1e-4);
                    let w = layer_bounds(&soup, white);
                    assert!((w.min - ref_white.min).length() < 1e-4 && (w.max - ref_white.max).length() < 1e-4);
                }
            }
        }
    }

    #[test]
    fn bay_handles_compact_and_degenerate_inputs() {
        // Small bay must clamp plaque and stripes inside the corners.
        let small = [vec3(-0.9, 0.0, -2.0), vec3(0.9, 0.0, -2.0), vec3(0.9, 0.0, 2.0), vec3(-0.9, 0.0, 2.0)];
        let mut soup = TriSoup::new();
        bay(&mut soup, small, "12");
        assert_valid_soup(&soup);
        let b = soup.bounds();
        assert!(b.min.x >= -0.901 && b.max.x <= 0.901 && b.min.z >= -2.001 && b.max.z <= 2.001, "{b:?}");

        // Collinear and NaN quads emit nothing.
        let mut degen = TriSoup::new();
        bay(&mut degen, [Vec3::ZERO, vec3(1.0, 0.0, 0.0), vec3(2.0, 0.0, 0.0), vec3(3.0, 0.0, 0.0)], "1");
        bay(&mut degen, [vec3(f32::NAN, 0.0, 0.0), vec3(1.0, 0.0, 0.0), vec3(1.0, 0.0, 1.0), vec3(0.0, 0.0, 1.0)], "1");
        assert!(degen.is_empty());
    }

    #[test]
    fn every_ascii_alphanumeric_glyph_fits_target_box() {
        let plane = Plane { origin: Vec3::ZERO, u: vec3(1.0, 0.0, 0.0), v: vec3(0.0, 1.0, 0.0), normal: vec3(0.0, 0.0, 1.0) };
        let (max_w, max_h) = (2.0f32, 1.0f32);
        let white = col(WHITE);
        for ch in (b'0'..=b'9').chain(b'A'..=b'Z') {
            let mut soup = TriSoup::new();
            draw_code(&mut soup, &plane, &[ch], max_w, max_h, white);
            assert_valid_soup(&soup);
            let b = soup.bounds();
            assert!(
                b.min.x >= -max_w * 0.5 - 0.02 && b.max.x <= max_w * 0.5 + 0.02 && b.min.y >= -max_h * 0.5 - 0.02 && b.max.y <= max_h * 0.5 + 0.02,
                "glyph {:?} out of box: {b:?}",
                ch as char
            );
            assert!(soup.vertices.iter().all(|v| (v.normal - plane.normal).length() < 1e-4), "glyph {:?} wrong normal", ch as char);
        }
    }

    #[test]
    fn code_sanitization_caps_length_and_normalizes_case() {
        assert_eq!(clean_code("b12"), (*b"B12\0", 3));
        assert_eq!(clean_code("ab1234"), (*b"AB12", 4));
        assert_eq!(clean_code(" - "), ([0; 4], 0));
    }
}
