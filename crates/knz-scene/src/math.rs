//! Minimal `f32` linear algebra for the scene engine.
//!
//! World space is glTF 2.0: right-handed, `+X` east, `+Y` up, `-Z` north,
//! metres. Matrices are column-major and clip space has depth `0..1`, which
//! is what `wgpu`, Metal and Filament all consume without conversion.

use std::ops::{Add, AddAssign, Mul, Neg, Sub};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

pub const fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3 { x, y, z }
}

impl Vec3 {
    pub const ZERO: Self = vec3(0.0, 0.0, 0.0);
    pub const UP: Self = vec3(0.0, 1.0, 0.0);

    pub fn splat(v: f32) -> Self {
        vec3(v, v, v)
    }

    /// Package frame `(east, north, up)` → world `(x, y, z) = (east, up, -north)`.
    pub fn from_enu(enu: [f32; 3]) -> Self {
        vec3(enu[0], enu[2], -enu[1])
    }

    pub fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    pub fn cross(self, o: Self) -> Self {
        vec3(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }

    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    /// Unit vector, or `fallback` when the length is ~0.
    pub fn normalize_or(self, fallback: Self) -> Self {
        let len = self.length();
        if len > 1e-12 {
            self * (1.0 / len)
        } else {
            fallback
        }
    }

    pub fn min(self, o: Self) -> Self {
        vec3(self.x.min(o.x), self.y.min(o.y), self.z.min(o.z))
    }

    pub fn max(self, o: Self) -> Self {
        vec3(self.x.max(o.x), self.y.max(o.y), self.z.max(o.z))
    }

    pub fn lerp(self, o: Self, t: f32) -> Self {
        self + (o - self) * t
    }

    pub fn to_array(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }

    pub fn axis(self, axis: usize) -> f32 {
        match axis {
            0 => self.x,
            1 => self.y,
            _ => self.z,
        }
    }
}

impl From<[f32; 3]> for Vec3 {
    fn from(a: [f32; 3]) -> Self {
        vec3(a[0], a[1], a[2])
    }
}

impl Add for Vec3 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        vec3(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl AddAssign for Vec3 {
    fn add_assign(&mut self, o: Self) {
        *self = *self + o;
    }
}

impl Sub for Vec3 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        vec3(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl Mul<f32> for Vec3 {
    type Output = Self;
    fn mul(self, s: f32) -> Self {
        vec3(self.x * s, self.y * s, self.z * s)
    }
}

impl Neg for Vec3 {
    type Output = Self;
    fn neg(self) -> Self {
        vec3(-self.x, -self.y, -self.z)
    }
}

/// Column-major 4×4 matrix: `m[col * 4 + row]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mat4(pub [f32; 16]);

impl Default for Mat4 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Mul for Mat4 {
    type Output = Self;
    fn mul(self, r: Self) -> Self {
        let (a, b) = (&self.0, &r.0);
        let mut out = [0.0f32; 16];
        for col in 0..4 {
            for row in 0..4 {
                out[col * 4 + row] = a[row] * b[col * 4] + a[4 + row] * b[col * 4 + 1] + a[8 + row] * b[col * 4 + 2] + a[12 + row] * b[col * 4 + 3];
            }
        }
        Self(out)
    }
}

impl Mat4 {
    pub const IDENTITY: Self = Self([1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);

    /// glTF root transform for Z-up authored content: `(x, y, z) → (x, z, -y)`.
    pub const Z_UP_TO_Y_UP: Self = Self([1.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]);

    pub fn translation(t: Vec3) -> Self {
        let mut m = Self::IDENTITY;
        m.0[12] = t.x;
        m.0[13] = t.y;
        m.0[14] = t.z;
        m
    }

    pub fn scale(s: Vec3) -> Self {
        let mut m = Self::IDENTITY;
        m.0[0] = s.x;
        m.0[5] = s.y;
        m.0[10] = s.z;
        m
    }

    /// glTF TRS node transform; `rotation` is a unit quaternion `(x, y, z, w)`.
    pub fn from_trs(t: [f32; 3], r: [f32; 4], s: [f32; 3]) -> Self {
        let [x, y, z, w] = r;
        let (x2, y2, z2) = (x + x, y + y, z + z);
        let (xx, xy, xz) = (x * x2, x * y2, x * z2);
        let (yy, yz, zz) = (y * y2, y * z2, z * z2);
        let (wx, wy, wz) = (w * x2, w * y2, w * z2);
        Self([
            (1.0 - (yy + zz)) * s[0],
            (xy + wz) * s[0],
            (xz - wy) * s[0],
            0.0,
            (xy - wz) * s[1],
            (1.0 - (xx + zz)) * s[1],
            (yz + wx) * s[1],
            0.0,
            (xz + wy) * s[2],
            (yz - wx) * s[2],
            (1.0 - (xx + yy)) * s[2],
            0.0,
            t[0],
            t[1],
            t[2],
            1.0,
        ])
    }

    /// `T(0, offset, 0) · S(1, scale, 1)`: the floor-explosion transform.
    pub fn explode_y(scale: f32, offset: f32) -> Self {
        let mut m = Self::IDENTITY;
        m.0[5] = scale;
        m.0[13] = offset;
        m
    }

    pub fn look_at_rh(eye: Vec3, target: Vec3, up: Vec3) -> Self {
        let f = (target - eye).normalize_or(vec3(0.0, -1.0, 0.0));
        let s = f.cross(up).normalize_or(vec3(1.0, 0.0, 0.0));
        let u = s.cross(f);
        Self([s.x, u.x, -f.x, 0.0, s.y, u.y, -f.y, 0.0, s.z, u.z, -f.z, 0.0, -s.dot(eye), -u.dot(eye), f.dot(eye), 1.0])
    }

    /// Right-handed perspective, depth `0..1`.
    pub fn perspective_rh(fov_y_rad: f32, aspect: f32, near: f32, far: f32) -> Self {
        let f = 1.0 / (fov_y_rad * 0.5).tan();
        let r = far / (near - far);
        Self([f / aspect, 0.0, 0.0, 0.0, 0.0, f, 0.0, 0.0, 0.0, 0.0, r, -1.0, 0.0, 0.0, r * near, 0.0])
    }

    /// Right-handed orthographic, depth `0..1`.
    pub fn orthographic_rh(half_w: f32, half_h: f32, near: f32, far: f32) -> Self {
        let r = 1.0 / (near - far);
        Self([1.0 / half_w, 0.0, 0.0, 0.0, 0.0, 1.0 / half_h, 0.0, 0.0, 0.0, 0.0, r, 0.0, 0.0, 0.0, r * near, 1.0])
    }

    /// Component-wise blend. Between an orthographic and a perspective
    /// projection that agree on the focus plane this is a projective map that
    /// keeps the focus plane fixed and depth monotonic — a seamless 2D ↔ 3D lens.
    pub fn lerp(self, o: Self, t: f32) -> Self {
        let mut out = [0.0f32; 16];
        for (i, v) in out.iter_mut().enumerate() {
            *v = self.0[i] + (o.0[i] - self.0[i]) * t;
        }
        Self(out)
    }

    /// Homogeneous transform of a point: `[x, y, z, w]` before the divide.
    pub fn project(&self, p: Vec3) -> [f32; 4] {
        let m = &self.0;
        [
            m[0] * p.x + m[4] * p.y + m[8] * p.z + m[12],
            m[1] * p.x + m[5] * p.y + m[9] * p.z + m[13],
            m[2] * p.x + m[6] * p.y + m[10] * p.z + m[14],
            m[3] * p.x + m[7] * p.y + m[11] * p.z + m[15],
        ]
    }

    /// Affine transform of a point (ignores the projective row).
    pub fn transform_point(&self, p: Vec3) -> Vec3 {
        let [x, y, z, _] = self.project(p);
        vec3(x, y, z)
    }

    /// Transform followed by the perspective divide.
    pub fn transform_point_divide(&self, p: Vec3) -> Vec3 {
        let [x, y, z, w] = self.project(p);
        let inv = if w.abs() > 1e-20 { 1.0 / w } else { 0.0 };
        vec3(x * inv, y * inv, z * inv)
    }

    pub fn transform_vector(&self, v: Vec3) -> Vec3 {
        let m = &self.0;
        vec3(m[0] * v.x + m[4] * v.y + m[8] * v.z, m[1] * v.x + m[5] * v.y + m[9] * v.z, m[2] * v.x + m[6] * v.y + m[10] * v.z)
    }

    /// World-space `y` of a local point as `row · p + d`.
    pub fn row_y(&self) -> (Vec3, f32) {
        (vec3(self.0[1], self.0[5], self.0[9]), self.0[13])
    }

    /// General inverse (cofactor expansion). Returns identity for a singular matrix.
    pub fn inverse(&self) -> Self {
        let m = &self.0;
        let mut inv = [0.0f32; 16];
        inv[0] = m[5] * m[10] * m[15] - m[5] * m[11] * m[14] - m[9] * m[6] * m[15] + m[9] * m[7] * m[14] + m[13] * m[6] * m[11] - m[13] * m[7] * m[10];
        inv[4] = -m[4] * m[10] * m[15] + m[4] * m[11] * m[14] + m[8] * m[6] * m[15] - m[8] * m[7] * m[14] - m[12] * m[6] * m[11] + m[12] * m[7] * m[10];
        inv[8] = m[4] * m[9] * m[15] - m[4] * m[11] * m[13] - m[8] * m[5] * m[15] + m[8] * m[7] * m[13] + m[12] * m[5] * m[11] - m[12] * m[7] * m[9];
        inv[12] = -m[4] * m[9] * m[14] + m[4] * m[10] * m[13] + m[8] * m[5] * m[14] - m[8] * m[6] * m[13] - m[12] * m[5] * m[10] + m[12] * m[6] * m[9];
        inv[1] = -m[1] * m[10] * m[15] + m[1] * m[11] * m[14] + m[9] * m[2] * m[15] - m[9] * m[3] * m[14] - m[13] * m[2] * m[11] + m[13] * m[3] * m[10];
        inv[5] = m[0] * m[10] * m[15] - m[0] * m[11] * m[14] - m[8] * m[2] * m[15] + m[8] * m[3] * m[14] + m[12] * m[2] * m[11] - m[12] * m[3] * m[10];
        inv[9] = -m[0] * m[9] * m[15] + m[0] * m[11] * m[13] + m[8] * m[1] * m[15] - m[8] * m[3] * m[13] - m[12] * m[1] * m[11] + m[12] * m[3] * m[9];
        inv[13] = m[0] * m[9] * m[14] - m[0] * m[10] * m[13] - m[8] * m[1] * m[14] + m[8] * m[2] * m[13] + m[12] * m[1] * m[10] - m[12] * m[2] * m[9];
        inv[2] = m[1] * m[6] * m[15] - m[1] * m[7] * m[14] - m[5] * m[2] * m[15] + m[5] * m[3] * m[14] + m[13] * m[2] * m[7] - m[13] * m[3] * m[6];
        inv[6] = -m[0] * m[6] * m[15] + m[0] * m[7] * m[14] + m[4] * m[2] * m[15] - m[4] * m[3] * m[14] - m[12] * m[2] * m[7] + m[12] * m[3] * m[6];
        inv[10] = m[0] * m[5] * m[15] - m[0] * m[7] * m[13] - m[4] * m[1] * m[15] + m[4] * m[3] * m[13] + m[12] * m[1] * m[7] - m[12] * m[3] * m[5];
        inv[14] = -m[0] * m[5] * m[14] + m[0] * m[6] * m[13] + m[4] * m[1] * m[14] - m[4] * m[2] * m[13] - m[12] * m[1] * m[6] + m[12] * m[2] * m[5];
        inv[3] = -m[1] * m[6] * m[11] + m[1] * m[7] * m[10] + m[5] * m[2] * m[11] - m[5] * m[3] * m[10] - m[9] * m[2] * m[7] + m[9] * m[3] * m[6];
        inv[7] = m[0] * m[6] * m[11] - m[0] * m[7] * m[10] - m[4] * m[2] * m[11] + m[4] * m[3] * m[10] + m[8] * m[2] * m[7] - m[8] * m[3] * m[6];
        inv[11] = -m[0] * m[5] * m[11] + m[0] * m[7] * m[9] + m[4] * m[1] * m[11] - m[4] * m[3] * m[9] - m[8] * m[1] * m[7] + m[8] * m[3] * m[5];
        inv[15] = m[0] * m[5] * m[10] - m[0] * m[6] * m[9] - m[4] * m[1] * m[10] + m[4] * m[2] * m[9] + m[8] * m[1] * m[6] - m[8] * m[2] * m[5];
        let det = m[0] * inv[0] + m[1] * inv[4] + m[2] * inv[8] + m[3] * inv[12];
        if det.abs() < 1e-30 {
            return Self::IDENTITY;
        }
        let inv_det = 1.0 / det;
        for v in &mut inv {
            *v *= inv_det;
        }
        Self(inv)
    }

    /// The matrix that carries normals: the inverse-transpose of the upper
    /// 3×3, padded to a 4×4.
    ///
    /// A per-axis dequantisation scale (`KHR_mesh_quantization` nodes) or a
    /// floor explosion squashes tangents by `S` and so has to stretch normals
    /// by `S⁻¹`; transforming them with the model matrix itself would tilt
    /// every slanted face towards the long axis. The result is built as the
    /// cofactor matrix — the cross products of the model's columns, which is
    /// `det(M) · M⁻ᵀ` — so there is no division to blow up on a flattened
    /// axis: a slab squashed to zero height still gets a vertical normal. The
    /// sign of the determinant is folded back in so a mirrored node keeps its
    /// normals pointing out of the surface.
    ///
    /// Only the direction is meaningful. The matrix is scaled so its largest
    /// element is ±1 and callers (the shaders included) re-normalise.
    pub fn normal_matrix(&self) -> Self {
        let m = &self.0;
        let (a, b, c) = (vec3(m[0], m[1], m[2]), vec3(m[4], m[5], m[6]), vec3(m[8], m[9], m[10]));
        let columns = [b.cross(c), c.cross(a), a.cross(b)];
        let peak = columns.iter().fold(0.0f32, |peak, v| peak.max(v.x.abs()).max(v.y.abs()).max(v.z.abs()));
        if !(peak > 0.0 && peak.is_finite()) {
            // Rank one or less: no surface survives the transform, any normal will do.
            return Self::IDENTITY;
        }
        let k = if a.dot(columns[0]) < 0.0 { -1.0 / peak } else { 1.0 / peak };
        let [x, y, z] = columns.map(|v| v * k);
        Self([x.x, x.y, x.z, 0.0, y.x, y.y, y.z, 0.0, z.x, z.y, z.z, 0.0, 0.0, 0.0, 0.0, 1.0])
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Default for Aabb {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl Aabb {
    pub const EMPTY: Self = Self { min: vec3(f32::INFINITY, f32::INFINITY, f32::INFINITY), max: vec3(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY) };

    pub fn is_empty(&self) -> bool {
        self.min.x > self.max.x
    }

    pub fn grow(&mut self, p: Vec3) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }

    pub fn union(&mut self, o: &Self) {
        if !o.is_empty() {
            self.min = self.min.min(o.min);
            self.max = self.max.max(o.max);
        }
    }

    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    pub fn extent(&self) -> Vec3 {
        self.max - self.min
    }

    pub fn corners(&self) -> [Vec3; 8] {
        let (a, b) = (self.min, self.max);
        [
            vec3(a.x, a.y, a.z),
            vec3(b.x, a.y, a.z),
            vec3(a.x, b.y, a.z),
            vec3(b.x, b.y, a.z),
            vec3(a.x, a.y, b.z),
            vec3(b.x, a.y, b.z),
            vec3(a.x, b.y, b.z),
            vec3(b.x, b.y, b.z),
        ]
    }

    /// The box of this box's corners under `m` (affine).
    pub fn transformed(&self, m: &Mat4) -> Self {
        let mut out = Self::EMPTY;
        if !self.is_empty() {
            for c in self.corners() {
                out.grow(m.transform_point(c));
            }
        }
        out
    }

    /// Slab test; returns the entry distance when the ray hits within `t_max`.
    pub fn ray_entry(&self, ray: &Ray, t_max: f32) -> Option<f32> {
        let (mut t0, mut t1) = (0.0f32, t_max);
        for axis in 0..3 {
            let inv = ray.inv_dir.axis(axis);
            let mut near = (self.min.axis(axis) - ray.origin.axis(axis)) * inv;
            let mut far = (self.max.axis(axis) - ray.origin.axis(axis)) * inv;
            if near > far {
                std::mem::swap(&mut near, &mut far);
            }
            // NaN (origin on a slab of a parallel ray) compares false and keeps the interval.
            if near > t0 {
                t0 = near;
            }
            if far < t1 {
                t1 = far;
            }
            if t0 > t1 {
                return None;
            }
        }
        Some(t0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ray {
    pub origin: Vec3,
    /// Not necessarily unit length; hit distances are in multiples of it.
    pub dir: Vec3,
    pub inv_dir: Vec3,
}

impl Ray {
    pub fn new(origin: Vec3, dir: Vec3) -> Self {
        Self { origin, dir, inv_dir: vec3(1.0 / dir.x, 1.0 / dir.y, 1.0 / dir.z) }
    }

    pub fn at(&self, t: f32) -> Vec3 {
        self.origin + self.dir * t
    }

    /// The same ray expressed in the local space of `inverse_model`.
    /// Parametrisation is preserved: `local.at(t)` maps to `self.at(t)`.
    pub fn transformed(&self, inverse_model: &Mat4) -> Self {
        Self::new(inverse_model.transform_point(self.origin), inverse_model.transform_vector(self.dir))
    }

    /// Möller–Trumbore, two-sided. Returns `t` along the ray.
    pub fn hit_triangle(&self, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
        let (e1, e2) = (b - a, c - a);
        let p = self.dir.cross(e2);
        let det = e1.dot(p);
        if det.abs() < 1e-12 {
            return None;
        }
        let inv = 1.0 / det;
        let s = self.origin - a;
        let u = s.dot(p) * inv;
        if !(0.0..=1.0).contains(&u) {
            return None;
        }
        let q = s.cross(e1);
        let v = self.dir.dot(q) * inv;
        if v < 0.0 || u + v > 1.0 {
            return None;
        }
        let t = e2.dot(q) * inv;
        (t >= 0.0).then_some(t)
    }
}

/// Six clip planes of a view-projection matrix, for conservative box culling.
#[derive(Debug, Clone, Copy)]
pub struct Frustum {
    planes: [[f32; 4]; 6],
}

impl Frustum {
    pub fn from_view_proj(vp: &Mat4) -> Self {
        let m = &vp.0;
        let row = |i: usize| [m[i], m[4 + i], m[8 + i], m[12 + i]];
        let (r0, r1, r2, r3) = (row(0), row(1), row(2), row(3));
        let add = |a: [f32; 4], b: [f32; 4]| [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]];
        let sub = |a: [f32; 4], b: [f32; 4]| [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]];
        Self { planes: [add(r3, r0), sub(r3, r0), add(r3, r1), sub(r3, r1), r2, sub(r3, r2)] }
    }

    /// False only when the box is entirely outside one plane.
    pub fn intersects(&self, aabb: &Aabb) -> bool {
        if aabb.is_empty() {
            return false;
        }
        self.planes.iter().all(|p| {
            let x = if p[0] >= 0.0 { aabb.max.x } else { aabb.min.x };
            let y = if p[1] >= 0.0 { aabb.max.y } else { aabb.min.y };
            let z = if p[2] >= 0.0 { aabb.max.z } else { aabb.min.z };
            p[0] * x + p[1] * y + p[2] * z + p[3] >= 0.0
        })
    }
}

/// One step of a critically damped spring towards `goal`; exact for any `dt`.
pub fn spring_step(value: &mut f32, velocity: &mut f32, goal: f32, omega: f32, dt: f32) {
    let x = *value - goal;
    let c = *velocity + omega * x;
    let e = (-omega * dt).exp();
    *value = goal + (x + c * dt) * e;
    *velocity = (*velocity - omega * c * dt) * e;
}

/// `a` wrapped into `[-π, π]` in constant time. A non-finite angle has no
/// direction and wraps to 0.
pub fn wrap_angle(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    if !a.is_finite() {
        return 0.0;
    }
    if (-PI..=PI).contains(&a) {
        return a;
    }
    let r = a.rem_euclid(TAU);
    if r > PI {
        r - TAU
    } else {
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_angle_is_constant_time_and_total() {
        use std::f32::consts::{PI, TAU};
        // Each of these looped for ever, or for 2^26+ iterations, before.
        for (a, want) in [(f32::INFINITY, 0.0), (f32::NEG_INFINITY, 0.0), (f32::NAN, 0.0)] {
            assert_eq!(wrap_angle(a), want, "{a}");
        }
        for a in [1e30_f32, -1e30, 1e8, -1e8, f32::MAX, f32::MIN, 3.0 * TAU + 0.5, -5.0 * TAU - 0.25] {
            let w = wrap_angle(a);
            assert!((-PI..=PI).contains(&w), "{a} -> {w}");
        }
        assert!((wrap_angle(3.0 * TAU + 0.5) - 0.5).abs() < 1e-5);
        assert!((wrap_angle(-5.0 * TAU - 0.25) + 0.25).abs() < 1e-5);
        assert!((wrap_angle(PI + 0.1) - (-PI + 0.1)).abs() < 1e-5);
        for a in [0.0, 0.1, -0.1, PI, -PI, 2.0, -3.0] {
            assert_eq!(wrap_angle(a), a, "angles already in range are untouched");
        }
    }

    #[test]
    fn inverse_round_trips() {
        let m = Mat4::translation(vec3(3.0, -2.0, 7.0)) * Mat4::Z_UP_TO_Y_UP * Mat4::scale(vec3(2.0, 3.0, 4.0));
        let p = vec3(0.3, -1.2, 5.0);
        let q = m.inverse().transform_point(m.transform_point(p));
        assert!((q - p).length() < 1e-4, "{q:?}");
    }

    fn carried_normal(m: &Mat4, n: Vec3) -> Vec3 {
        m.normal_matrix().transform_vector(n).normalize_or(Vec3::ZERO)
    }

    #[test]
    fn normals_follow_the_inverse_transpose_under_per_axis_scale() {
        // A 45° ramp stretched four times along x gets four times shallower,
        // so its normal swings towards y: (1, 1, 0) → (1/4, 1, 0).
        let stretch = Mat4::scale(vec3(4.0, 1.0, 1.0));
        let n = carried_normal(&stretch, vec3(1.0, 1.0, 0.0));
        let want = vec3(1.0, 4.0, 0.0) * (1.0 / 17.0f32.sqrt());
        assert!((n - want).length() < 1e-6, "{n:?}");
        // The model matrix itself would have tilted it the other way.
        let naive = stretch.transform_vector(vec3(1.0, 1.0, 0.0)).normalize_or(Vec3::ZERO);
        assert!((naive - vec3(4.0, 1.0, 0.0) * (1.0 / 17.0f32.sqrt())).length() < 1e-6 && n.dot(naive) < 0.5);

        // A dequantisation-like transform: rotation, translation and a scale
        // that differs by orders of magnitude per axis.
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let m = Mat4::translation(vec3(120.0, -8.0, 31.0)) * Mat4::Z_UP_TO_Y_UP * Mat4::from_trs([3.0, 4.0, 5.0], [0.0, 0.0, half, half], [310.0, 2.5, 0.04]);
        for (t1, t2) in [(vec3(1.0, 0.0, 0.3), vec3(0.0, 1.0, -0.7)), (vec3(0.2, 1.0, 0.0), vec3(-0.5, 0.1, 1.0)), (vec3(1.0, 1.0, 1.0), vec3(1.0, -1.0, 0.25))]
        {
            let local = t1.cross(t2).normalize_or(Vec3::ZERO);
            let (w1, w2) = (m.transform_vector(t1), m.transform_vector(t2));
            let want = w1.cross(w2).normalize_or(Vec3::ZERO);
            let n = carried_normal(&m, local);
            assert!((n.length() - 1.0).abs() < 1e-5);
            assert!((n - want).length() < 1e-4, "{n:?} vs {want:?}");
            assert!(n.dot(w1.normalize_or(Vec3::ZERO)).abs() < 1e-4 && n.dot(w2.normalize_or(Vec3::ZERO)).abs() < 1e-4);
        }
    }

    #[test]
    fn normals_survive_mirrored_and_flattened_transforms() {
        // A mirror flips handedness: the cross product of the carried
        // tangents now points inwards, the carried normal must not.
        let mirror = Mat4::scale(vec3(-2.0, 3.0, 5.0));
        assert!((carried_normal(&mirror, vec3(1.0, 0.0, 0.0)) - vec3(-1.0, 0.0, 0.0)).length() < 1e-6);
        assert!((carried_normal(&mirror, vec3(0.0, 1.0, 0.0)) - vec3(0.0, 1.0, 0.0)).length() < 1e-6);
        // Fully collapsed floors (explosion scale 0) are flat: every face points up or down.
        let flat = Mat4::explode_y(0.0, 12.0);
        assert_eq!(carried_normal(&flat, vec3(0.6, 0.8, 0.0)), vec3(0.0, 1.0, 0.0));
        assert_eq!(carried_normal(&flat, vec3(0.0, -0.6, 0.8)), vec3(0.0, -1.0, 0.0));
        // Nothing to carry a normal on: fall back to the identity instead of NaNs.
        assert_eq!(Mat4::scale(vec3(1.0, 0.0, 0.0)).normal_matrix(), Mat4::IDENTITY);
        // Magnitudes far outside the unit range stay finite and exact in direction.
        for s in [1e-9f32, 1e9] {
            let n = carried_normal(&Mat4::scale(vec3(s, 4.0 * s, s)), vec3(1.0, 1.0, 0.0));
            assert!((n - vec3(4.0, 1.0, 0.0) * (1.0 / 17.0f32.sqrt())).length() < 1e-6, "{s}: {n:?}");
        }
    }

    #[test]
    fn z_up_root_maps_north_to_minus_z() {
        // local (east, north, up) = (1, 2, 3) → world (1, 3, -2)
        assert_eq!(Mat4::Z_UP_TO_Y_UP.transform_point(vec3(1.0, 2.0, 3.0)), vec3(1.0, 3.0, -2.0));
        assert_eq!(Vec3::from_enu([1.0, 2.0, 3.0]), vec3(1.0, 3.0, -2.0));
    }

    #[test]
    fn blended_projection_keeps_the_focus_plane_and_depth_order() {
        let (span, aspect, d) = (80.0f32, 1.6f32, 130.0f32);
        let fov = 2.0 * (span * 0.5 / d).atan();
        let persp = Mat4::perspective_rh(fov, aspect, 10.0, 400.0);
        let ortho = Mat4::orthographic_rh(span * 0.5 * aspect, span * 0.5, 10.0, 400.0);
        for t in [0.0, 0.25, 0.5, 1.0] {
            let p = ortho.lerp(persp, t);
            let on_focus = p.transform_point_divide(vec3(20.0, 10.0, -d));
            assert!((on_focus.x - 20.0 / (span * 0.5 * aspect)).abs() < 1e-4 && (on_focus.y - 0.25).abs() < 1e-4, "t={t}: {on_focus:?}");
            let near = p.transform_point_divide(vec3(0.0, 0.0, -50.0)).z;
            let far = p.transform_point_divide(vec3(0.0, 0.0, -300.0)).z;
            assert!((0.0..=1.0).contains(&near) && near < far && far <= 1.0, "t={t}: {near} {far}");
        }
    }

    #[test]
    fn spring_settles_without_overshoot() {
        let (mut x, mut v) = (0.0f32, 0.0f32);
        let mut peak = 0.0f32;
        for _ in 0..240 {
            spring_step(&mut x, &mut v, 1.0, 9.0, 1.0 / 60.0);
            peak = peak.max(x);
        }
        assert!((x - 1.0).abs() < 1e-3 && peak <= 1.0 + 1e-4);
    }

    #[test]
    fn ray_hits_triangle_and_box() {
        let ray = Ray::new(vec3(0.2, 5.0, 0.2), vec3(0.0, -1.0, 0.0));
        let t = ray.hit_triangle(vec3(0.0, 0.0, 0.0), vec3(1.0, 0.0, 0.0), vec3(0.0, 0.0, 1.0)).unwrap();
        assert!((t - 5.0).abs() < 1e-5);
        let aabb = Aabb { min: vec3(0.0, -1.0, 0.0), max: vec3(1.0, 0.0, 1.0) };
        assert!(aabb.ray_entry(&ray, 100.0).is_some());
        assert!(aabb.ray_entry(&Ray::new(vec3(3.0, 5.0, 0.2), vec3(0.0, -1.0, 0.0)), 100.0).is_none());
    }
}
