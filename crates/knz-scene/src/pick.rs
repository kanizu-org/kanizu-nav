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
use crate::plan::{FloorPlan, NO_UNIT};

const INV_SNORM: f32 = 1.0 / 32_767.0;
const LEAF_SIZE: usize = 4;
const PLAN_GRID_SIDE: usize = 32;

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
pub(crate) struct PickPart {
    inverse_model: Mat4,
    triangles: Vec<[[i16; 3]; 3]>,
    items: Vec<Item>,
    nodes: Vec<Node>,
}

impl PickPart {
    pub(crate) fn build(soup: PickSoup) -> Option<Self> {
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

/// Compact 2D unit picking index built from a storey's [`FloorPlan`] in Stage 0/1,
/// enabling full unit tap-picking before Stage 2 3D GLBs are decoded.
#[derive(Debug, Clone)]
pub struct PlanPick2d {
    floor_y: f32,
    origin: [f32; 2],
    scale: [f32; 2],
    inv_extent: [f32; 2],
    /// Quantised `[x, z]` triangles (unit fills only): 12 bytes each.
    tris: Vec<[[u16; 2]; 3]>,
    /// Index into `FloorPlan::units` / seeded `FeatureTable` per triangle.
    tri_unit: Vec<u16>,
    /// Prefix sums of `PLAN_GRID_SIDE * PLAN_GRID_SIDE + 1` cells into `cell_tris`.
    cell_starts: Vec<u32>,
    cell_tris: Vec<u32>,
}

impl PlanPick2d {
    /// Builds a 2D pick index from `plan`'s unit fill triangles at slab height `floor_y`.
    /// Returns `None` when `plan` has no unit fill triangles.
    pub fn build(plan: &FloorPlan, floor_y: f32) -> Option<Self> {
        if plan.indices.is_empty() || plan.vertices.is_empty() || plan.bounds.is_empty() {
            return None;
        }
        let min_x = plan.bounds.min.x;
        let min_z = plan.bounds.min.z;
        let ext_x = (plan.bounds.max.x - min_x).max(1e-3);
        let ext_z = (plan.bounds.max.z - min_z).max(1e-3);
        let scale = [ext_x / 65_535.0, ext_z / 65_535.0];
        let inv_extent = [1.0 / ext_x, 1.0 / ext_z];
        let quant = |p: [f32; 2]| -> [u16; 2] {
            let qx = (((p[0] - min_x) * inv_extent[0]).clamp(0.0, 1.0) * 65_535.0 + 0.5) as u16;
            let qz = (((p[1] - min_z) * inv_extent[1]).clamp(0.0, 1.0) * 65_535.0 + 0.5) as u16;
            [qx, qz]
        };

        let mut tris = Vec::new();
        let mut tri_unit = Vec::new();
        for t in plan.indices.chunks_exact(3) {
            let (Some(a), Some(b), Some(c)) = (plan.vertices.get(t[0] as usize), plan.vertices.get(t[1] as usize), plan.vertices.get(t[2] as usize)) else {
                continue;
            };
            if a.unit == NO_UNIT {
                continue;
            }
            tris.push([quant(a.position), quant(b.position), quant(c.position)]);
            tri_unit.push(a.unit);
        }
        if tris.is_empty() {
            return None;
        }

        let cell_of = |q: u16| -> usize { ((usize::from(q) * PLAN_GRID_SIDE) >> 16).min(PLAN_GRID_SIDE - 1) };
        let cell_count = PLAN_GRID_SIDE * PLAN_GRID_SIDE;
        let mut counts = vec![0u32; cell_count + 1];
        for tri in &tris {
            let x0 = cell_of(tri[0][0].min(tri[1][0]).min(tri[2][0]));
            let x1 = cell_of(tri[0][0].max(tri[1][0]).max(tri[2][0]));
            let z0 = cell_of(tri[0][1].min(tri[1][1]).min(tri[2][1]));
            let z1 = cell_of(tri[0][1].max(tri[1][1]).max(tri[2][1]));
            for cz in z0..=z1 {
                for cx in x0..=x1 {
                    counts[cz * PLAN_GRID_SIDE + cx + 1] += 1;
                }
            }
        }
        for i in 0..cell_count {
            counts[i + 1] += counts[i];
        }
        let mut cursor = counts.clone();
        let mut cell_tris = vec![0u32; counts[cell_count] as usize];
        for (ti, tri) in tris.iter().enumerate() {
            let x0 = cell_of(tri[0][0].min(tri[1][0]).min(tri[2][0]));
            let x1 = cell_of(tri[0][0].max(tri[1][0]).max(tri[2][0]));
            let z0 = cell_of(tri[0][1].min(tri[1][1]).min(tri[2][1]));
            let z1 = cell_of(tri[0][1].max(tri[1][1]).max(tri[2][1]));
            for cz in z0..=z1 {
                for cx in x0..=x1 {
                    let slot = cz * PLAN_GRID_SIDE + cx;
                    cell_tris[cursor[slot] as usize] = ti as u32;
                    cursor[slot] += 1;
                }
            }
        }

        Some(Self { floor_y, origin: [min_x, min_z], scale, inv_extent, tris, tri_unit, cell_starts: counts, cell_tris })
    }

    pub fn triangle_count(&self) -> usize {
        self.tris.len()
    }

    pub fn memory_bytes(&self) -> usize {
        self.tris.len() * 12 + self.tri_unit.len() * 2 + self.cell_starts.len() * 4 + self.cell_tris.len() * 4
    }

    #[inline]
    fn dequant(&self, q: [u16; 2]) -> [f32; 2] {
        [self.origin[0] + f32::from(q[0]) * self.scale[0], self.origin[1] + f32::from(q[1]) * self.scale[1]]
    }

    fn nearest(&self, unexploded: &Ray, best: f32) -> Option<(f32, u32)> {
        if unexploded.dir.y.abs() < 1e-6 {
            return None;
        }
        let t = (self.floor_y - unexploded.origin.y) / unexploded.dir.y;
        if !(t > 0.0 && t < best) {
            return None;
        }
        let p = unexploded.at(t);
        let nx = (p.x - self.origin[0]) * self.inv_extent[0];
        let nz = (p.z - self.origin[1]) * self.inv_extent[1];
        if !(0.0..=1.0).contains(&nx) || !(0.0..=1.0).contains(&nz) {
            return None;
        }
        let cx = ((nx * PLAN_GRID_SIDE as f32) as usize).min(PLAN_GRID_SIDE - 1);
        let cz = ((nz * PLAN_GRID_SIDE as f32) as usize).min(PLAN_GRID_SIDE - 1);
        let cell = cz * PLAN_GRID_SIDE + cx;
        let range = self.cell_starts[cell] as usize..self.cell_starts[cell + 1] as usize;
        // Iterate in reverse paint order so later-painted units win on any overlap.
        for &ti in self.cell_tris[range].iter().rev() {
            let tri = self.tris[ti as usize];
            let a = self.dequant(tri[0]);
            let b = self.dequant(tri[1]);
            let c = self.dequant(tri[2]);
            if point_in_tri_2d([p.x, p.z], a, b, c) {
                return Some((t, u32::from(self.tri_unit[ti as usize])));
            }
        }
        None
    }
}

#[inline]
fn point_in_tri_2d(p: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> bool {
    let cross = |o: [f32; 2], u: [f32; 2], v: [f32; 2]| (u[0] - o[0]) * (v[1] - o[1]) - (u[1] - o[1]) * (v[0] - o[0]);
    let d1 = cross(p, a, b);
    let d2 = cross(p, b, c);
    let d3 = cross(p, c, a);
    let has_neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let has_pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(has_neg && has_pos)
}

#[derive(Debug, Clone, Default)]
enum FloorPick {
    #[default]
    Empty,
    Plan2d(PlanPick2d),
    Mesh3d(Vec<PickPart>),
}

/// Pick structures for every floor of a station.
#[derive(Debug, Clone, Default)]
pub struct PickIndex {
    floors: Vec<FloorPick>,
}

impl PickIndex {
    /// An empty pick index sized for `floor_count` storeys (Stage 0 progressive open).
    pub fn empty(floor_count: usize) -> Self {
        Self { floors: vec![FloorPick::Empty; floor_count] }
    }

    /// `per_floor[i]` holds the pick soups decoded from floor `i`'s GLB.
    pub fn build(per_floor: Vec<Vec<PickSoup>>) -> Self {
        Self { floors: per_floor.into_iter().map(|soups| FloorPick::Mesh3d(soups.into_iter().filter_map(PickPart::build).collect())).collect() }
    }

    /// Builds from already-constructed per-floor [`PickPart`] lists (inline per-floor build).
    pub(crate) fn from_parts(per_floor: Vec<Vec<PickPart>>) -> Self {
        Self { floors: per_floor.into_iter().map(|parts| if parts.is_empty() { FloorPick::Empty } else { FloorPick::Mesh3d(parts) }).collect() }
    }

    /// Installs a Stage 0/1 2D plan pick index for `floor` if no 3D mesh pick is resident yet.
    pub fn set_floor_plan2d(&mut self, floor: usize, pick: PlanPick2d) {
        if floor >= self.floors.len() {
            self.floors.resize(floor + 1, FloorPick::Empty);
        }
        if !matches!(self.floors[floor], FloorPick::Mesh3d(_)) {
            self.floors[floor] = FloorPick::Plan2d(pick);
        }
    }

    /// Installs Stage 2 3D pick parts for `floor`, replacing any Stage 0/1 2D pick index.
    pub(crate) fn set_floor_mesh3d(&mut self, floor: usize, parts: Vec<PickPart>) {
        if floor >= self.floors.len() {
            self.floors.resize(floor + 1, FloorPick::Empty);
        }
        if !parts.is_empty() {
            self.floors[floor] = FloorPick::Mesh3d(parts);
        }
    }

    pub fn floor_count(&self) -> usize {
        self.floors.len()
    }

    pub fn triangle_count(&self) -> usize {
        self.floors
            .iter()
            .map(|f| match f {
                FloorPick::Empty => 0,
                FloorPick::Plan2d(p) => p.triangle_count(),
                FloorPick::Mesh3d(parts) => parts.iter().map(|p| p.triangles.len()).sum(),
            })
            .sum()
    }

    /// Heap bytes held by the index.
    pub fn memory_bytes(&self) -> usize {
        self.floors
            .iter()
            .map(|f| match f {
                FloorPick::Empty => 0,
                FloorPick::Plan2d(p) => p.memory_bytes(),
                FloorPick::Mesh3d(parts) => parts
                    .iter()
                    .map(|p| p.triangles.len() * 18 + p.items.len() * std::mem::size_of::<Item>() + p.nodes.len() * std::mem::size_of::<Node>())
                    .sum(),
            })
            .sum()
    }

    /// Nearest hit over the floors `visible` yields, as `(floor index, world
    /// y-offset of that floor under the current explosion)`. Floors not
    /// yielded are never touched.
    pub fn pick(&self, ray: &Ray, visible: impl IntoIterator<Item = (usize, f32)>) -> Option<FloorHit> {
        let mut best: Option<FloorHit> = None;
        for (floor, y_offset) in visible {
            let Some(entry) = self.floors.get(floor) else { continue };
            // Undo the explosion offset, then go to mesh-local space; both keep `t`.
            let unexploded = Ray::new(ray.origin - vec3(0.0, y_offset, 0.0), ray.dir);
            let limit = best.map_or(f32::INFINITY, |b| b.t);
            match entry {
                FloorPick::Empty => {}
                FloorPick::Plan2d(plan) => {
                    if let Some((t, feature)) = plan.nearest(&unexploded, limit) {
                        best = Some(FloorHit { floor, feature, t });
                    }
                }
                FloorPick::Mesh3d(parts) => {
                    for part in parts {
                        let local_ray = unexploded.transformed(&part.inverse_model);
                        let limit = best.map_or(f32::INFINITY, |b| b.t);
                        if let Some((t, feature)) = part.nearest(&local_ray, limit) {
                            best = Some(FloorHit { floor, feature, t });
                        }
                    }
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
