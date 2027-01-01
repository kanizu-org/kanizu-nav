//! Polylines in package millimetres: distance along an axis, and the point
//! at a distance. Presentation and validation only; car choice works in `s`.

/// A point in package millimetres `(east, north, up)`.
pub type PointMm = [f64; 3];

pub(crate) fn to_f64(p: [i32; 3]) -> PointMm {
    p.map(f64::from)
}

fn sub(a: PointMm, b: PointMm) -> PointMm {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn len(v: PointMm) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn lerp(a: PointMm, b: PointMm, t: f64) -> PointMm {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

pub(crate) fn distance(a: PointMm, b: PointMm) -> f64 {
    len(sub(a, b))
}

/// Total length of a polyline.
pub(crate) fn length(points: &[[i32; 3]]) -> f64 {
    points.windows(2).map(|w| distance(to_f64(w[0]), to_f64(w[1]))).sum()
}

/// The point `s` millimetres along the polyline from its first point.
/// Outside `[0, length]` the first or last segment is extended, so a train
/// can be placed while its nose is still in the tunnel.
pub(crate) fn point_at(points: &[[i32; 3]], s: f64) -> Option<PointMm> {
    let mut segments = points.windows(2).map(|w| (to_f64(w[0]), to_f64(w[1]))).map(|(a, b)| (a, b, distance(a, b))).filter(|&(_, _, l)| l > 0.0);
    let first = segments.next()?;
    if s <= 0.0 {
        return Some(lerp(first.0, first.1, s / first.2));
    }
    let (mut at, mut last) = (0.0, first);
    for (a, b, l) in std::iter::once(first).chain(segments) {
        if s <= at + l {
            return Some(lerp(a, b, (s - at) / l));
        }
        at += l;
        last = (a, b, l);
    }
    Some(lerp(last.0, last.1, 1.0 + (s - at) / last.2))
}

/// Nearest point on the polyline, with the unit direction of its segment
/// and whether it lies strictly inside the polyline (not clamped to an end).
pub(crate) fn project(points: &[[i32; 3]], p: PointMm) -> Option<(PointMm, [f64; 3], bool)> {
    let mut best: Option<(f64, PointMm, [f64; 3], bool)> = None;
    let n = points.len();
    for (i, w) in points.windows(2).enumerate() {
        let (a, b) = (to_f64(w[0]), to_f64(w[1]));
        let ab = sub(b, a);
        let l2 = ab[0] * ab[0] + ab[1] * ab[1] + ab[2] * ab[2];
        if l2 <= 0.0 {
            continue;
        }
        let ap = sub(p, a);
        let t = (ap[0] * ab[0] + ap[1] * ab[1] + ap[2] * ab[2]) / l2;
        let inside = (t >= 0.0 || i > 0) && (t <= 1.0 || i + 2 < n);
        let q = lerp(a, b, t.clamp(0.0, 1.0));
        let d = distance(p, q);
        let l = l2.sqrt();
        let dir = [ab[0] / l, ab[1] / l, ab[2] / l];
        if best.is_none_or(|(bd, ..)| d < bd) {
            best = Some((d, q, dir, inside));
        }
    }
    best.map(|(_, q, dir, inside)| (q, dir, inside))
}
