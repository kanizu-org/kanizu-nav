//! CPU spatial picking: screen ray → `(floor, feature, world position)`.
//!
//! ADR-03 keeps picking off the GPU (a readback stalls the frame). Each floor
//! owns a bounding-volume hierarchy over the boxes of its pickable features;
//! a ray walks the hierarchy, then tests only the triangles of the features
//! whose boxes it enters. Triangles stay in the mesh's quantised local space
//! (18 bytes each) and the ray is transformed into it, so a mega-hub's pick
//! index costs a fraction of its vertex buffers and builds in one pass.
//!
//! Hidden floors are never traversed: the caller passes the floors that are
//! on show and everything else is skipped before any box test.

use crate::glb::PickSoup;
use crate::math::{vec3, Aabb, Mat4, Ray, Vec3};

const INV_SNORM: f32 = 1.0 / 32_767.0;
const LEAF_SIZE: usize = 4;

fn local(p: [i16; 3]) -> Vec3 {
    vec3(f32::from(p[0]) * INV_SNORM, f32::from(p[1]) * INV_SNORM, f32::from(p[2]) * INV_SNORM)
}

#[derive(Debug, Clone)]
struct Item {
    feature: u32,
    /// Range into `PickPart::triangles`.
    start: u32,
    end: u32,
    bounds: Aabb,
}

#[derive(Debug, Clone)]
struct Node {
    bounds: Aabb,
    /// Leaf: first item. Interior: left child (the right child follows the left subtree).
    first: u32,
    /// Leaf: item count. Interior: `0`.
    count: u32,
    /// Interior: index of the right child.
    right: u32,
}

/// The pick geometry of one mesh node.
#[derive(Debug, Clone)]
struct PickPart {
    inverse_model: Mat4,
    triangles: Vec<[[i16; 3]; 3]>,
    items: Vec<Item>,
    nodes: Vec<Node>,
}

impl PickPart {
    fn build(soup: PickSoup) -> Option<Self> {
        if soup.triangles.is_empty() {
            return None;
        }
        // Counting sort of triangles by feature.
        let feature_count = soup.features.iter().copied().max().map_or(0, |m| m as usize + 1);
        let mut starts = vec![0u32; feature_count + 1];
        for &f in &soup.features {
            starts[f as usize + 1] += 1;
        }
        for i in 0..feature_count {
            starts[i + 1] += starts[i];
        }
        let mut cursor = starts.clone();
        let mut triangles = vec![[[0i16; 3]; 3]; soup.triangles.len()];
        for (tri, &f) in soup.triangles.iter().zip(&soup.features) {
            triangles[cursor[f as usize] as usize] = *tri;
            cursor[f as usize] += 1;
        }
        let mut items: Vec<Item> = (0..feature_count)
            .filter(|&f| starts[f + 1] > starts[f])
            .map(|f| {
                let mut bounds = Aabb::EMPTY;
                for tri in &triangles[starts[f] as usize..starts[f + 1] as usize] {
                    tri.iter().for_each(|p| bounds.grow(local(*p)));
                }
                Item { feature: f as u32, start: starts[f], end: starts[f + 1], bounds }
            })
            .collect();
        let mut nodes = Vec::with_capacity(items.len() / 2 + 1);
        let len = items.len();
        build_node(&mut nodes, &mut items, 0, len);
        Some(Self { inverse_model: soup.model.inverse(), triangles, items, nodes })
    }

    /// Nearest hit along `ray` (already in this part's local space) closer than `best`.
    fn nearest(&self, ray: &Ray, mut best: f32) -> Option<(f32, u32)> {
        let mut hit = None;
        let mut stack = [0u32; 64];
        let mut top = 1usize;
        while top > 0 {
            top -= 1;
            let node = &self.nodes[stack[top] as usize];
            if node.bounds.ray_entry(ray, best).is_none() {
                continue;
            }
            if node.count > 0 {
                for item in &self.items[node.first as usize..(node.first + node.count) as usize] {
                    if item.bounds.ray_entry(ray, best).is_none() {
                        continue;
                    }
                    for tri in &self.triangles[item.start as usize..item.end as usize] {
                        if let Some(t) = ray.hit_triangle(local(tri[0]), local(tri[1]), local(tri[2])) {
                            if t < best {
                                best = t;
                                hit = Some((t, item.feature));
                            }
                        }
                    }
                }
            } else if top + 2 <= stack.len() {
                stack[top] = node.right;
                stack[top + 1] = node.first;
                top += 2;
            }
        }
        hit
    }
}

fn build_node(nodes: &mut Vec<Node>, items: &mut [Item], offset: usize, len: usize) -> u32 {
    let slice = &mut items[offset..offset + len];
    let mut bounds = Aabb::EMPTY;
    let mut centroids = Aabb::EMPTY;
    for item in slice.iter() {
        bounds.union(&item.bounds);
        centroids.grow(item.bounds.center());
    }
    let index = nodes.len() as u32;
    nodes.push(Node { bounds, first: offset as u32, count: len as u32, right: 0 });
    if len <= LEAF_SIZE {
        return index;
    }
    let e = centroids.extent();
    let axis = if e.x >= e.y && e.x >= e.z {
        0
    } else if e.y >= e.z {
        1
    } else {
        2
    };
    let mid = len / 2;
    slice.select_nth_unstable_by(mid, |a, b| a.bounds.center().axis(axis).total_cmp(&b.bounds.center().axis(axis)));
    let left = build_node(nodes, items, offset, mid);
    let right = build_node(nodes, items, offset + mid, len - mid);
    let node = &mut nodes[index as usize];
    node.first = left;
    node.count = 0;
    node.right = right;
    index
}

/// A ray hit on one floor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloorHit {
    /// Index into the floor list the index was built with.
    pub floor: usize,
    /// Feature id inside that floor's GLB.
    pub feature: u32,
    /// Distance along the ray, in multiples of its direction.
    pub t: f32,
}

/// Pick structures for every floor of a station.
#[derive(Debug, Clone, Default)]
pub struct PickIndex {
    floors: Vec<Vec<PickPart>>,
}

impl PickIndex {
    /// `per_floor[i]` holds the pick soups decoded from floor `i`'s GLB.
    pub fn build(per_floor: Vec<Vec<PickSoup>>) -> Self {
        Self { floors: per_floor.into_iter().map(|soups| soups.into_iter().filter_map(PickPart::build).collect()).collect() }
    }

    pub fn floor_count(&self) -> usize {
        self.floors.len()
    }

    pub fn triangle_count(&self) -> usize {
        self.floors.iter().flatten().map(|p| p.triangles.len()).sum()
    }

    /// Heap bytes held by the index.
    pub fn memory_bytes(&self) -> usize {
        self.floors
            .iter()
            .flatten()
            .map(|p| p.triangles.len() * 18 + p.items.len() * std::mem::size_of::<Item>() + p.nodes.len() * std::mem::size_of::<Node>())
            .sum()
    }

    /// Nearest hit over the floors `visible` yields, as `(floor index, world
    /// y-offset of that floor under the current explosion)`. Floors not
    /// yielded are never touched.
    pub fn pick(&self, ray: &Ray, visible: impl IntoIterator<Item = (usize, f32)>) -> Option<FloorHit> {
        let mut best: Option<FloorHit> = None;
        for (floor, y_offset) in visible {
            let Some(parts) = self.floors.get(floor) else { continue };
            // Undo the explosion offset, then go to mesh-local space; both keep `t`.
            let unexploded = Ray::new(ray.origin - vec3(0.0, y_offset, 0.0), ray.dir);
            for part in parts {
                let local_ray = unexploded.transformed(&part.inverse_model);
                let limit = best.map_or(f32::INFINITY, |b| b.t);
                if let Some((t, feature)) = part.nearest(&local_ray, limit) {
                    best = Some(FloorHit { floor, feature, t });
                }
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grid of 1 m unit tiles at height `y`, quantised over a 64 m cube.
    fn tile_floor(y: f32, n: usize) -> PickSoup {
        let half = 64.0f32;
        let q = |v: f32| (v / half * 32_767.0).round() as i16;
        let mut soup = PickSoup { model: Mat4::scale(Vec3::splat(half)), ..PickSoup::default() };
        for i in 0..n {
            for j in 0..n {
                let (x, z) = (i as f32 - n as f32 * 0.5, j as f32 - n as f32 * 0.5);
                let p = |dx: f32, dz: f32| [q(x + dx), q(y), q(z + dz)];
                soup.triangles.push([p(0.0, 0.0), p(0.9, 0.0), p(0.9, 0.9)]);
                soup.triangles.push([p(0.0, 0.0), p(0.9, 0.9), p(0.0, 0.9)]);
                soup.features.extend([(i * n + j) as u32; 2]);
            }
        }
        soup
    }

    #[test]
    fn finds_the_tile_under_a_vertical_ray() {
        let index = PickIndex::build(vec![vec![tile_floor(0.0, 40)]]);
        assert_eq!(index.triangle_count(), 3200);
        // Tile (i = 23, j = 7) spans x 3..3.9, z -13..-12.1.
        let ray = Ray::new(vec3(3.4, 50.0, -12.6), vec3(0.0, -100.0, 0.0));
        let hit = index.pick(&ray, [(0, 0.0)]).unwrap();
        assert_eq!(hit.feature, 23 * 40 + 7);
        assert!((ray.at(hit.t).y).abs() < 0.01);
        // The gap between tiles is a miss.
        assert!(index.pick(&Ray::new(vec3(3.95, 50.0, -12.6), vec3(0.0, -100.0, 0.0)), [(0, 0.0)]).is_none());
    }

    #[test]
    fn nearest_visible_floor_wins_and_hidden_floors_are_skipped() {
        let index = PickIndex::build(vec![vec![tile_floor(0.0, 20)], vec![tile_floor(5.0, 20)], vec![tile_floor(10.0, 20)]]);
        let ray = Ray::new(vec3(0.4, 50.0, 0.4), vec3(0.0, -100.0, 0.0));
        let all = index.pick(&ray, [(0, 0.0), (1, 0.0), (2, 0.0)]).unwrap();
        assert_eq!(all.floor, 2);
        // Cutaway at floor 1: floor 2 is not offered, so the ray lands on floor 1.
        let cut = index.pick(&ray, [(0, 0.0), (1, 0.0)]).unwrap();
        assert_eq!(cut.floor, 1);
        assert!((ray.at(cut.t).y - 5.0).abs() < 0.01);
    }

    #[test]
    fn explosion_offsets_move_the_hit_with_the_floor() {
        let index = PickIndex::build(vec![vec![tile_floor(0.0, 20)], vec![tile_floor(5.0, 20)]]);
        let ray = Ray::new(vec3(0.4, 50.0, 0.4), vec3(0.0, -100.0, 0.0));
        // Explode ×2: floor 1 sits at 10 m.
        let hit = index.pick(&ray, [(0, 0.0), (1, 5.0)]).unwrap();
        assert_eq!(hit.floor, 1);
        assert!((ray.at(hit.t).y - 10.0).abs() < 0.01);
    }

    #[test]
    fn oblique_ray_hits_the_first_surface_it_meets() {
        let index = PickIndex::build(vec![vec![tile_floor(0.0, 40), tile_floor(3.0, 4)]]);
        // Passes under the small raised patch's footprint? No: aimed to hit the raised patch first.
        let ray = Ray::new(vec3(-30.0, 33.5, 0.4), vec3(60.0, -60.0, 0.0));
        let hit = index.pick(&ray, [(0, 0.0)]).unwrap();
        let p = ray.at(hit.t);
        assert!((p.y - 3.0).abs() < 0.01 && hit.feature < 16, "{p:?} feature {}", hit.feature);
    }
}
