//! One-time LOD1 extrusion of surrounding `neighbor_building` footprints from
//! `context/plan.geojson` into spatially chunked `IDX16` [`MeshChunk`]s.
//!
//! Each vertex stores its base `(x, base_y, z)` in `position[0..3]` (quantised
//! against the spatial chunk's base AABB for millimetre alignment with the 2D
//! underlay) and its vertical extrusion height `extrude_dy` in `position[3]`
//! (`snorm16` scaled by [`BUILDING_MAX_HEIGHT_M`]). The vertex shader lifts
//! every roof and wall-top vertex smoothly via:
//!
//! `world_y = base_y + extrude_dy * building_rise + ground_y_offset`
//!
//! with zero CPU re-uploads and zero per-frame heap allocations.
//!
//! `color` encodes per-vertex architectural shading parameters:
//! - `color[0]` (`r`): normalised height `t` (`0` at ground contact, `255` at roofline/roof)
//! - `color[1]` (`g`): roof mask (`255` on roof triangles, `0` on vertical walls)
//! - `color[2]` (`b`): reserved (`0`)
//! - `color[3]` (`a`): `255`

use knz_core::geo::EnuProjector;
use knz_core::package::LoadedPackage;

use crate::error::SceneError;
use crate::math::{vec3, Aabb, Mat4, Vec3};
use crate::mesh::{quantize_normal, quantize_snorm16, snorm_position, IndexGroup, Layer, MaterialClass, MeshChunk, Vertex, MAX_CHUNK_VERTICES, NO_FEATURE};
use crate::plan::json::{parse_geometry, FeatureRef, FeatureStreamScanner, Shape, ShapeKind};
use crate::plan::{triangulate, OutdoorSurfaceKind};

/// Minimum `height_m` required for a `neighbor_building` to extrude into 3D.
/// Footprints without `height_m`, non-finite, or `<= 0.5 m` remain 2D-only.
pub const BUILDING_MIN_HEIGHT_M: f32 = 0.5;

/// Upper safety clamp for `height_m` (also the `position[3]` snorm16 scale).
pub const BUILDING_MAX_HEIGHT_M: f32 = 400.0;

/// Default spatial tile width in metres when `manifest.context_ground` does not
/// declare one, matching `context_ground`'s ~150 m grid.
pub const DEFAULT_BUILDING_CHUNK_SIZE_M: f64 = 150.0;

/// Decodes a building vertex's `position[3]` snorm16 lane back into extrusion
/// height in metres (`0.0..=BUILDING_MAX_HEIGHT_M`).
#[inline]
pub fn decode_extrude_dy(w_snorm16: i16) -> f32 {
    (f32::from(w_snorm16) / 32_767.0).max(0.0) * BUILDING_MAX_HEIGHT_M
}

#[derive(Clone, Copy)]
struct RawVertex {
    base: Vec3,
    extrude_dy: f32,
    normal: [i8; 4],
    color: [u8; 4],
}

#[derive(Default)]
struct BuildingBucket {
    vertices: Vec<RawVertex>,
    indices: Vec<u32>,
    base_bounds: Aabb,
}

impl BuildingBucket {
    fn push_vertex(&mut self, base: Vec3, extrude_dy: f32, normal: [i8; 4], color: [u8; 4]) -> u32 {
        self.base_bounds.grow(base);
        let idx = self.vertices.len() as u32;
        self.vertices.push(RawVertex { base, extrude_dy, normal, color });
        idx
    }

    fn into_chunks(self) -> Vec<MeshChunk> {
        if self.indices.is_empty() || self.base_bounds.is_empty() {
            return Vec::new();
        }
        let center = self.base_bounds.center();
        let extent = self.base_bounds.extent();
        let half = (extent.x.max(extent.y).max(extent.z) * 0.5).max(1e-3);
        let inv = 1.0 / half;
        let model = Mat4::translation(center) * Mat4::scale(Vec3::splat(half));

        let quantize = |v: &RawVertex| {
            let p = (v.base - center) * inv;
            let qh = quantize_snorm16(v.extrude_dy / BUILDING_MAX_HEIGHT_M);
            Vertex {
                position: [quantize_snorm16(p.x), quantize_snorm16(p.y), quantize_snorm16(p.z), qh],
                normal: v.normal,
                color: v.color,
                feature: [NO_FEATURE, MaterialClass::Matte as u16],
            }
        };

        let mut out = Vec::new();
        let mut vertices: Vec<Vertex> = Vec::new();
        let mut indices: Vec<u16> = Vec::new();
        let mut remap = vec![0u64; self.vertices.len()];
        let mut serial = 1u64;

        let flush = |out: &mut Vec<MeshChunk>, vertices: &mut Vec<Vertex>, indices: &mut Vec<u16>| {
            if indices.is_empty() {
                vertices.clear();
                return;
            }
            let mut v = std::mem::take(vertices);
            let mut idx = std::mem::take(indices);
            v.shrink_to_fit();
            idx.shrink_to_fit();
            let mut bounds = Aabb::EMPTY;
            for vert in &v {
                let p = model.transform_point(snorm_position(vert.position));
                bounds.grow(p);
                let dy = decode_extrude_dy(vert.position[3]);
                if dy > 0.0 {
                    bounds.grow(vec3(p.x, p.y + dy, p.z));
                }
            }
            let groups = vec![IndexGroup { layer: Layer::Opaque, band: None, start: 0, count: idx.len() as u32 }];
            let mut chunk = MeshChunk::default();
            chunk.vertices = v;
            chunk.indices = idx;
            chunk.groups = groups;
            chunk.model = model;
            chunk.bounds = bounds;
            out.push(chunk);
        };

        for tri in self.indices.chunks_exact(3) {
            // Keep both vertex count and u16 index count within 65,535 per chunk.
            if vertices.len() + 3 > MAX_CHUNK_VERTICES || indices.len() + 3 > MAX_CHUNK_VERTICES {
                flush(&mut out, &mut vertices, &mut indices);
                serial += 1;
            }
            let tag = serial << 16;
            for &src in tri {
                let slot = &mut remap[src as usize];
                let local = if *slot & !0xffff == tag {
                    (*slot & 0xffff) as u16
                } else {
                    let local = vertices.len() as u16;
                    vertices.push(quantize(&self.vertices[src as usize]));
                    *slot = tag | u64::from(local);
                    local
                };
                indices.push(local);
            }
        }
        flush(&mut out, &mut vertices, &mut indices);
        out
    }
}

struct BuildingAccumulator {
    projector: EnuProjector,
    datum_elev_m: f64,
    cell_size_m: f64,
    buckets: Vec<((i32, i32), BuildingBucket)>,
    shape: Shape,
    ring: Vec<[f64; 2]>,
    starts: Vec<usize>,
    triangles: Vec<u32>,
}

impl BuildingAccumulator {
    fn new(projector: EnuProjector, datum_elev_m: f64, cell_size_m: f64) -> Self {
        let cell_size_m = if cell_size_m.is_finite() && cell_size_m >= 20.0 { cell_size_m } else { DEFAULT_BUILDING_CHUNK_SIZE_M };
        Self { projector, datum_elev_m, cell_size_m, buckets: Vec::new(), shape: Shape::default(), ring: Vec::new(), starts: Vec::new(), triangles: Vec::new() }
    }

    fn ingest(&mut self, feature: &FeatureRef<'_>) -> Result<(), SceneError> {
        if feature.kind.as_deref().and_then(OutdoorSurfaceKind::parse) != Some(OutdoorSurfaceKind::NeighborBuilding) {
            return Ok(());
        }
        let Some(raw_height) = feature.height_m else { return Ok(()) };
        if !raw_height.is_finite() || raw_height <= f64::from(BUILDING_MIN_HEIGHT_M) {
            return Ok(());
        }
        let height_m = (raw_height as f32).clamp(BUILDING_MIN_HEIGHT_M, BUILDING_MAX_HEIGHT_M);
        let base_y = feature.base_z_m.filter(|z| z.is_finite()).map_or(0.0, |z| z as f32);
        let Some(geometry) = feature.geometry else { return Ok(()) };

        parse_geometry(geometry, &mut self.shape)?;
        if self.shape.kind != ShapeKind::Polygons {
            return Ok(());
        }

        let projector = self.projector;
        let datum = self.datum_elev_m;
        for polygon in 0..self.shape.polygons.len() {
            self.ring.clear();
            self.starts.clear();
            let poly_parts = self.shape.polygon(polygon);
            for part in poly_parts.clone() {
                let points = self.shape.part(part);
                let open = match points {
                    [first, .., last] if first == last => &points[..points.len() - 1],
                    _ => points,
                };
                if open.len() < 3 {
                    if part == poly_parts.start {
                        self.ring.clear();
                        self.starts.clear();
                        break;
                    }
                    continue;
                }
                self.starts.push(self.ring.len());
                self.ring.extend(open.iter().map(|&[lon, lat]| {
                    let [east, north, _] = projector.to_enu(lon, lat, datum);
                    [east, -north]
                }));
            }
            if self.starts.is_empty() {
                continue;
            }
            self.triangles.clear();
            triangulate(&self.ring, &self.starts, &mut self.triangles);
            if self.triangles.is_empty() {
                continue;
            }

            let outer_end = self.starts.get(1).copied().unwrap_or(self.ring.len());
            let outer = &self.ring[self.starts[0]..outer_end];
            let (mut sum_x, mut sum_z) = (0.0, 0.0);
            for &[x, z] in outer {
                sum_x += x;
                sum_z += z;
            }
            let inv_n = 1.0 / (outer.len() as f64);
            let gx = ((sum_x * inv_n) / self.cell_size_m).floor() as i32;
            let gz = ((sum_z * inv_n) / self.cell_size_m).floor() as i32;
            let bucket_idx = match self.buckets.binary_search_by_key(&(gx, gz), |(k, _)| *k) {
                Ok(pos) => pos,
                Err(pos) => {
                    self.buckets.insert(pos, ((gx, gz), BuildingBucket::default()));
                    pos
                }
            };
            let bucket = &mut self.buckets[bucket_idx].1;

            // 1. Roof triangles (respecting courtyard holes), CCW seen from +Y, normal = +Y.
            let roof_normal = quantize_normal(Vec3::UP);
            let roof_color = [255, 255, 0, 255];
            let roof_base = bucket.vertices.len() as u32;
            for &[x, z] in &self.ring {
                bucket.push_vertex(vec3(x as f32, base_y, z as f32), height_m, roof_normal, roof_color);
            }
            for tri in self.triangles.chunks_exact(3) {
                let (i0, mut i1, mut i2) = (tri[0], tri[1], tri[2]);
                let (a, b, c) = (self.ring[i0 as usize], self.ring[i1 as usize], self.ring[i2 as usize]);
                // In right-handed (x, y, z), (b - a) x (c - a) has y = (bz - az)(cx - ax) - (bx - ax)(cz - az).
                let cross_y = (b[1] - a[1]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[1] - a[1]);
                if cross_y < 0.0 {
                    std::mem::swap(&mut i1, &mut i2);
                }
                bucket.indices.extend_from_slice(&[roof_base + i0, roof_base + i1, roof_base + i2]);
            }

            // 2. Vertical side walls for exterior ring (outward normals) and every courtyard hole
            //    ring (inward-into-courtyard normals), flat-shaded per edge for crisp facets.
            let base_color = [0, 0, 0, 255];
            let top_color = [255, 0, 0, 255];
            for r in 0..self.starts.len() {
                let start = self.starts[r];
                let end = self.starts.get(r + 1).copied().unwrap_or(self.ring.len());
                let ring = &self.ring[start..end];
                let n = ring.len();
                if n < 3 {
                    continue;
                }
                // Signed area in world (x, z): > 0 is CW seen from +Y (exterior outward),
                // < 0 is CCW seen from +Y (hole facing inward into the courtyard).
                let mut area2 = 0.0;
                for k in 0..n {
                    let a = ring[k];
                    let b = ring[(k + 1) % n];
                    area2 += a[0] * b[1] - b[0] * a[1];
                }
                if area2.abs() < 1e-9 {
                    continue;
                }
                let want_positive = r == 0;
                let reverse = (area2 > 0.0) != want_positive;
                for k in 0..n {
                    let (a, b) = if reverse { (ring[(k + 1) % n], ring[k]) } else { (ring[k], ring[(k + 1) % n]) };
                    let dx = b[0] - a[0];
                    let dz = b[1] - a[1];
                    let len = dx.hypot(dz);
                    if len < 1e-6 {
                        continue;
                    }
                    let normal = quantize_normal(vec3((dz / len) as f32, 0.0, (-dx / len) as f32));
                    let pa = vec3(a[0] as f32, base_y, a[1] as f32);
                    let pb = vec3(b[0] as f32, base_y, b[1] as f32);
                    let v0 = bucket.push_vertex(pb, 0.0, normal, base_color);
                    let v1 = bucket.push_vertex(pa, 0.0, normal, base_color);
                    let v2 = bucket.push_vertex(pa, height_m, normal, top_color);
                    let v3 = bucket.push_vertex(pb, height_m, normal, top_color);
                    bucket.indices.extend_from_slice(&[v0, v1, v2, v0, v2, v3]);
                }
            }
        }
        Ok(())
    }

    fn finish(self) -> Vec<MeshChunk> {
        let mut chunks = Vec::new();
        for (_, bucket) in self.buckets {
            chunks.extend(bucket.into_chunks());
        }
        chunks
    }
}

fn feed_chunk(scanner: &mut FeatureStreamScanner, acc: &mut BuildingAccumulator, chunk: &[u8]) -> Result<(), SceneError> {
    scanner.feed(chunk, |feature| acc.ingest(&feature))
}

/// Extrudes all eligible `neighbor_building` features from raw GeoJSON bytes
/// into spatially bucketed `IDX16` [`MeshChunk`]s.
pub fn extrude_buildings_geojson(json: &[u8], projector: EnuProjector, datum_elev_m: f64, chunk_size_m: f64) -> Vec<MeshChunk> {
    let mut acc = BuildingAccumulator::new(projector, datum_elev_m, chunk_size_m);
    let mut scanner = FeatureStreamScanner::new();
    if feed_chunk(&mut scanner, &mut acc, json).is_err() || scanner.finish().is_err() {
        return Vec::new();
    }
    acc.finish()
}

/// Streams `context/plan.geojson` from `pkg` (64 KiB chunks, zero full-DOM
/// allocation) and extrudes every eligible `neighbor_building` (`height_m > 0.5`)
/// into spatially bucketed `IDX16` [`MeshChunk`]s.
///
/// Older bundles without `context/plan.geojson` or without `height_m` yield an
/// empty vector with zero errors; malformed JSON degrades cleanly to empty.
pub fn build_neighbor_buildings(pkg: &LoadedPackage) -> Vec<MeshChunk> {
    let Some(path) = pkg.context_plan_path() else {
        return Vec::new();
    };
    let manifest = pkg.manifest();
    let chunk_size_m =
        manifest.context_ground.as_ref().map(|g| g.chunk_size_m).filter(|&s| s.is_finite() && s >= 20.0).unwrap_or(DEFAULT_BUILDING_CHUNK_SIZE_M);
    let mut acc = BuildingAccumulator::new(*pkg.projector(), manifest.anchor.elev_m, chunk_size_m);
    let mut scanner = FeatureStreamScanner::new();
    let read = pkg.stream_text_entry(path, |chunk| feed_chunk(&mut scanner, &mut acc, chunk));
    if read.is_err() || scanner.finish().is_err() {
        return Vec::new();
    }
    acc.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn projector() -> EnuProjector {
        EnuProjector::new(knz_core::geo::Anchor { lon: 139.0, lat: 35.0, elev_m: 0.0 }, knz_core::geo::Frame::StationLocalTp)
    }

    fn rect_ring(_proj: &EnuProjector, e0: f64, n0: f64, e1: f64, n1: f64) -> Vec<[f64; 2]> {
        let lat0 = 35.0_f64;
        let lon0 = 139.0_f64;
        let m_per_deg_lat = 110_940.0;
        let m_per_deg_lon = 111_320.0 * lat0.to_radians().cos();
        let pt = |e: f64, n: f64| [lon0 + e / m_per_deg_lon, lat0 + n / m_per_deg_lat];
        vec![pt(e0, n0), pt(e1, n0), pt(e1, n1), pt(e0, n1), pt(e0, n0)]
    }

    #[test]
    fn extrudes_roof_and_outward_walls_with_base_z_and_height_encoding() {
        let proj = projector();
        let json = serde_json::to_vec(&json!({
            "type": "FeatureCollection",
            "features": [
                {
                    "type": "Feature",
                    "properties": { "surface_kind": "neighbor_building", "base_z_m": 4.5, "height_m": 25.0 },
                    "geometry": { "type": "Polygon", "coordinates": [rect_ring(&proj, 10.0, 20.0, 30.0, 40.0)] }
                }
            ]
        }))
        .unwrap();
        let chunks = extrude_buildings_geojson(&json, proj, 0.0, 150.0);
        assert_eq!(chunks.len(), 1);
        let c = &chunks[0];
        // 4 roof verts + 4*4 wall verts = 20 verts; 2 roof tris + 8 wall tris = 10 tris (30 indices).
        assert_eq!(c.vertices.len(), 20);
        assert_eq!(c.indices.len(), 30);
        assert_eq!(c.groups.len(), 1);
        assert_eq!(c.groups[0].count, 30);
        // Full-height AABB spans base_z_m .. base_z_m + height_m.
        assert!((c.bounds.min.y - 4.5).abs() < 0.05, "min.y = {}", c.bounds.min.y);
        assert!((c.bounds.max.y - 29.5).abs() < 0.05, "max.y = {}", c.bounds.max.y);
        // Check roof normals (+Y) and outward horizontal wall normals.
        let mut saw_roof = false;
        let mut wall_dirs = [false; 4]; // +X, -X, +Z, -Z
        for v in &c.vertices {
            let dy = decode_extrude_dy(v.position[3]);
            if v.color[1] == 255 {
                saw_roof = true;
                assert_eq!(v.normal, [0, 127, 0, 0]);
                assert_eq!(v.color[0], 255);
                assert!((dy - 25.0).abs() < 0.05, "roof dy = {dy}");
            } else {
                assert_eq!(v.normal[1], 0, "wall normal must be horizontal: {:?}", v.normal);
                if v.normal[0] > 100 {
                    wall_dirs[0] = true;
                } else if v.normal[0] < -100 {
                    wall_dirs[1] = true;
                } else if v.normal[2] > 100 {
                    wall_dirs[2] = true;
                } else if v.normal[2] < -100 {
                    wall_dirs[3] = true;
                }
                if v.color[0] == 0 {
                    assert_eq!(dy, 0.0, "base ring sits flush");
                } else {
                    assert_eq!(v.color[0], 255);
                    assert!((dy - 25.0).abs() < 0.05, "wall top dy = {dy}");
                }
            }
            assert_eq!(v.feature[0], NO_FEATURE);
        }
        assert!(saw_roof);
        assert!(wall_dirs.iter().all(|&d| d), "all four cardinal outward normals present: {wall_dirs:?}");
    }

    #[test]
    fn skips_missing_invalid_or_tiny_heights_and_clamps_extreme_heights() {
        let proj = projector();
        let poly = |e: f64| json!({ "type": "Polygon", "coordinates": [rect_ring(&proj, e, 0.0, e + 10.0, 10.0)] });
        let json = serde_json::to_vec(&json!({
            "type": "FeatureCollection",
            "features": [
                { "properties": { "surface_kind": "neighbor_building" }, "geometry": poly(0.0) },
                { "properties": { "surface_kind": "neighbor_building", "height_m": 0.0 }, "geometry": poly(20.0) },
                { "properties": { "surface_kind": "neighbor_building", "height_m": 0.5 }, "geometry": poly(40.0) },
                { "properties": { "surface_kind": "neighbor_building", "height_m": -12.0 }, "geometry": poly(60.0) },
                { "properties": { "surface_kind": "neighbor_building", "height_m": "tall" }, "geometry": poly(80.0) },
                { "properties": { "surface_kind": "sidewalk", "height_m": 30.0 }, "geometry": poly(100.0) },
                { "properties": { "kind": "neighbor_building", "height_m": 999.0 }, "geometry": poly(120.0) }
            ]
        }))
        .unwrap();
        let chunks = extrude_buildings_geojson(&json, proj, 0.0, 500.0);
        assert_eq!(chunks.len(), 1, "only the single valid building extrudes");
        assert_eq!(chunks[0].indices.len(), 30);
        // Default base_z_m = 0.0, height clamped to 400.0 m.
        assert!(chunks[0].bounds.min.y.abs() < 0.05);
        assert!((chunks[0].bounds.max.y - BUILDING_MAX_HEIGHT_M).abs() < 0.1);
    }

    #[test]
    fn respects_courtyard_holes_and_multipolygons() {
        let proj = projector();
        let outer = rect_ring(&proj, 0.0, 0.0, 40.0, 40.0);
        let hole: Vec<[f64; 2]> = rect_ring(&proj, 15.0, 15.0, 25.0, 25.0).into_iter().rev().collect();
        let part2 = rect_ring(&proj, 60.0, 0.0, 80.0, 20.0);
        let json = serde_json::to_vec(&json!({
            "type": "FeatureCollection",
            "features": [
                {
                    "properties": { "surface_kind": "neighbor_building", "base_z_m": -2.0, "height_m": 18.0 },
                    "geometry": { "type": "MultiPolygon", "coordinates": [[outer, hole], [part2]] }
                }
            ]
        }))
        .unwrap();
        let chunks = extrude_buildings_geojson(&json, proj, 0.0, 200.0);
        assert_eq!(chunks.len(), 1);
        let c = &chunks[0];
        // Part 1: 8 roof tris + 8 wall edges (16 wall tris) = 24 tris.
        // Part 2: 2 roof tris + 4 wall edges (8 wall tris) = 10 tris. Total = 34 tris.
        assert_eq!(c.triangle_count(), 34);
        // Roof area = (40*40 - 10*10) + (20*20) = 1500 + 400 = 1900 m^2.
        let mut roof_area = 0.0f32;
        for tri in c.indices.chunks_exact(3) {
            let v = [0, 1, 2].map(|k| c.vertices[usize::from(tri[k])]);
            if v[0].color[1] == 255 {
                let p = [0, 1, 2].map(|k| c.model.transform_point(snorm_position(v[k].position)));
                roof_area += ((p[1] - p[0]).cross(p[2] - p[0])).length() * 0.5;
            }
        }
        assert!((roof_area - 1900.0).abs() < 5.0, "roof_area = {roof_area}");
    }

    #[test]
    fn splits_spatially_and_enforces_u16_chunk_budget() {
        let proj = projector();
        // Two buildings in separate 150 m spatial grid tiles -> 2 chunks.
        let json = serde_json::to_vec(&json!({
            "type": "FeatureCollection",
            "features": [
                { "properties": { "surface_kind": "neighbor_building", "height_m": 15.0 }, "geometry": { "type": "Polygon", "coordinates": [rect_ring(&proj, -120.0, -120.0, -100.0, -100.0)] } },
                { "properties": { "surface_kind": "neighbor_building", "height_m": 35.0 }, "geometry": { "type": "Polygon", "coordinates": [rect_ring(&proj, 200.0, 200.0, 220.0, 220.0)] } }
            ]
        }))
        .unwrap();
        let chunks = extrude_buildings_geojson(&json, proj, 0.0, 150.0);
        assert_eq!(chunks.len(), 2);

        // Stress u16 splitting inside a single spatial cell: 2,500 buildings × 30 indices = 75,000 indices > 65,535.
        let mut features = Vec::with_capacity(2_500);
        for i in 0..2_500 {
            let x = (i % 50) as f64 * 2.0;
            let y = (i / 50) as f64 * 2.0;
            features.push(json!({
                "properties": { "surface_kind": "neighbor_building", "height_m": 10.0 },
                "geometry": { "type": "Polygon", "coordinates": [rect_ring(&proj, x, y, x + 1.0, y + 1.0)] }
            }));
        }
        let big = serde_json::to_vec(&json!({ "type": "FeatureCollection", "features": features })).unwrap();
        let chunks = extrude_buildings_geojson(&big, proj, 0.0, 500.0);
        assert!(chunks.len() >= 2, "must split above 65,535 indices, got {}", chunks.len());
        for c in &chunks {
            assert!(c.vertices.len() <= MAX_CHUNK_VERTICES);
            assert!(c.indices.len() <= MAX_CHUNK_VERTICES);
            assert!(c.indices.iter().all(|&i| usize::from(i) < c.vertices.len()));
        }
        assert_eq!(chunks.iter().map(MeshChunk::triangle_count).sum::<usize>(), 2_500 * 10);
    }
}
