//! Match measured lane outlines to boarding signs. Do not extrapolate a row
//! of bays from POI spacing, or assign a number when two signs could own it.

use std::collections::BTreeMap;

use knz_core::package::LoadedPackage;

use super::Stop;
use crate::math::{vec3, Vec3};
use crate::mesh::MeshChunk;
use crate::plan::{
    for_each_detail,
    json::{parse_geometry, Shape, ShapeKind},
};

/// Find the long axis using length-weighted double angles: parallel segments
/// reinforce one another even when reversed or sampled at different densities.
fn rectangle(line: &[Vec3]) -> Option<[Vec3; 4]> {
    let start = *line.first()?;
    if line.len() < 5 || (start - *line.last()?).length() > 0.8 {
        return None;
    }
    let (mut cosine, mut sine, mut length) = (0., 0., 0.);
    for pair in line.windows(2) {
        let d = pair[1] - pair[0];
        let len = d.length();
        if len > 0.0001 {
            cosine += (d.x * d.x - d.z * d.z) / len;
            sine += (2. * d.x * d.z) / len;
            length += len;
        }
    }
    let (s, c) = (sine.atan2(cosine) * 0.5).sin_cos();
    let u = vec3(c, 0., s);
    let v = vec3(-s, 0., c);
    let mut lo = [0f32; 2];
    let mut hi = [0f32; 2];
    for &p in line {
        for (i, t) in [(p - start).dot(u), (p - start).dot(v)].into_iter().enumerate() {
            lo[i] = lo[i].min(t);
            hi[i] = hi[i].max(t);
        }
    }
    let (l, w) = (hi[0] - lo[0], hi[1] - lo[1]);
    // Permit a short gap in a painted line, but reject diagonal crossings,
    // dividers, arbitrary polygons and outlines traced more than once.
    if !(9.0..=15.0).contains(&l) || !(2.3..=3.8).contains(&w) || (length - 2. * (l + w)).abs() > 1.0 {
        return None;
    }
    let on_edge = |p: Vec3| {
        let x = (p - start).dot(u);
        let y = (p - start).dot(v);
        (hi[0] - x).min(x - lo[0]).min(hi[1] - y).min(y - lo[1]) < 0.24
    };
    if !line.windows(2).all(|pair| on_edge(pair[0]) && on_edge(pair[0].lerp(pair[1], 0.5))) {
        return None;
    }
    let point = |x, y| start + u * x + v * y;
    Some([point(lo[0], lo[1]), point(hi[0], lo[1]), point(hi[0], hi[1]), point(lo[0], hi[1])])
}

fn beside(rect: [Vec3; 4], stop: Vec3) -> bool {
    let rel = stop - rect[0];
    let along = rect[1] - rect[0];
    let across = rect[3] - rect[0];
    let x = rel.dot(along) / along.length();
    let y = rel.dot(across) / across.length();
    // A post can be at the head of a bay as well as along its side.
    let dx = x - x.clamp(0., along.length());
    let dy = y - y.clamp(0., across.length());
    dx * dx + dy * dy <= 2.5 * 2.5
}

/// The bay outline each numbered stop alone stands beside. Every stop near an
/// outline competes for it, numbered or not.
pub(super) fn outlines(pkg: &LoadedPackage, stops: &[Stop]) -> BTreeMap<usize, [Vec3; 4]> {
    if stops.iter().all(|s| s.code.is_empty()) {
        return BTreeMap::new();
    }
    let mut by_level = BTreeMap::new();
    for (i, stop) in stops.iter().enumerate() {
        for &level in &stop.levels {
            by_level.entry(level).or_insert_with(Vec::new).push(i);
        }
    }
    let mut shape = Shape::default();
    let mut line = Vec::new();
    let mut found = BTreeMap::new();
    let scanned = for_each_detail(pkg, |f| {
        let Some(level) = f.level_id.as_deref().and_then(|s| pkg.levels().index_of(s)) else { return Ok(()) };
        let (Some(ids), Some(geometry)) = (by_level.get(&level), f.geometry) else { return Ok(()) };
        parse_geometry(geometry, &mut shape)?;
        if shape.kind != ShapeKind::Lines {
            return Ok(());
        }
        let z = pkg.levels().get(level).z_m;
        for k in 0..shape.parts.len() {
            let part = shape.part(k);
            if !(5..=4096).contains(&part.len()) {
                continue;
            }
            line.clear();
            line.extend(part.iter().map(|&[lon, lat]| {
                let [east, north, _] = pkg.projector().to_enu(lon, lat, z);
                vec3(east as f32, 0., -north as f32)
            }));
            let Some(rect) = rectangle(&line) else { continue };
            let mut owners = ids.iter().copied().filter(|&i| beside(rect, stops[i].base));
            if let (Some(i), None) = (owners.next(), owners.next()) {
                if stops[i].code.is_empty() {
                    continue;
                }
                let corners = rect.map(|p| vec3(p.x, stops[i].base.y, p.z));
                found.entry(i).and_modify(|bay| *bay = None).or_insert(Some(corners));
            }
        }
        Ok(())
    });
    // Incomplete linework cannot establish a unique match. Keep the signs.
    if scanned.is_err() {
        return BTreeMap::new();
    }
    found.into_iter().filter_map(|(i, r)| Some((i, r?))).collect()
}

/// Place the pad at the highest nearby road sample. Reject walls and surfaces
/// a storey away so an overpass cannot lift a bay into the air.
pub(super) fn place_on_pavement(ground: &[MeshChunk], rect: &mut [Vec3; 4]) {
    let center = rect[0].lerp(rect[2], 0.5);
    let lo = rect.iter().copied().fold(center, Vec3::min);
    let hi = rect.iter().copied().fold(center, Vec3::max);
    let mut height = center.y;
    for chunk in ground {
        let bounds = chunk.bounds;
        if bounds.min.x > hi.x || bounds.max.x < lo.x || bounds.min.z > hi.z || bounds.max.z < lo.z || bounds.max.y <= height {
            continue;
        }
        for tri in chunk.indices.chunks_exact(3) {
            let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| chunk.world_position(i as usize));
            let normal = (b - a).cross(c - a);
            if normal.y <= 1e-6 || normal.y < 0.7 * normal.length() {
                continue;
            }
            for p in rect.iter().copied().chain([center]) {
                if (b - a).cross(p - a).y < 0. || (c - b).cross(p - b).y < 0. || (a - c).cross(p - c).y < 0. {
                    continue;
                }
                let y = a.y - ((p.x - a.x) * normal.x + (p.z - a.z) * normal.z) / normal.y;
                if y < center.y + 1.2 {
                    height = height.max(y);
                }
            }
        }
    }
    for p in rect {
        p.y = height;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paint_clears_a_sloping_road_but_does_not_jump_to_an_overpass() {
        use crate::mesh::{MaterialClass, TriSoup};
        let mut mesh = TriSoup::new();
        for y in [0.0, 5.0] {
            mesh.quad(vec3(-1., y, -1.), vec3(-1., y, 4.), vec3(14., y + 0.3, 4.), vec3(14., y + 0.3, -1.), [255; 4], MaterialClass::Matte);
        }
        let mut rect = [vec3(0., 0., 0.), vec3(12., 0., 0.), vec3(12., 0., 3.), vec3(0., 0., 3.)];
        place_on_pavement(&mesh.into_chunks(), &mut rect);
        assert!(rect.iter().all(|p| (p.y - 0.26).abs() < 0.001));
    }

    #[test]
    fn fit_rotated_outlines_and_reject_open_or_crossing_lines() {
        let p = |x: f32, z: f32| vec3(0.8 * x - 0.6 * z, 0., 0.6 * x + 0.8 * z);
        let mut line = [p(0., 0.), p(0., 2.8), p(12., 2.8), p(12., 0.), p(0., 0.)];
        let rect = rectangle(&line).unwrap();
        assert!(beside(rect, p(3., -1.)));
        assert!(!beside(rect, p(3., -4.)));
        assert!(beside(rect, p(14., 0.)));
        assert!(!beside(rect, p(14., -2.)));
        line.reverse();
        assert!(rectangle(&line).is_some());
        line[4] = p(0., 1.5);
        assert!(rectangle(&line).is_none());
        line[4] = p(0., 0.);
        line.swap(1, 2);
        assert!(rectangle(&line).is_none());
    }
}
