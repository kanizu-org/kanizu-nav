//! One-time LOD1 extrusion of surrounding `neighbor_building` footprints and
//! elevated `host_building` upper tower crowns from `context/plan.geojson` into
//! spatially chunked `IDX16` [`MeshChunk`]s.
//!
//! Every building vertex fits inside the locked 20-byte [`Vertex`] layout with
//! zero extra VRAM bytes:
//! - `position[0..3]` (`Snorm16x3`): base `(x, base_y, z)` quantised against the
//!   spatial chunk's base AABB for millimetre alignment with the 2D underlay.
//! - `position[3]` (`Snorm16`): `extrude_dy / BUILDING_MAX_HEIGHT_M` (`0` at base
//!   and soffit cap, `H / 400` at wall top and roof).
//! - `normal[0..3]` (`Snorm8x3`): outward `+Y` roof, horizontal wall, or `-Y`
//!   host-crown cutaway soffit normal (all triangles wound CCW outward for
//!   `wgpu::Face::Back` culling).
//! - `normal[3]` (`Snorm8`): deterministic FNV-1a per-building tonal jitter
//!   `i8 ∈ [-127, 127]`.
//! - `color[0]` (`Unorm8.r`): normalised height `h_t` (`0` base/soffit, `255` top/roof).
//! - `color[1]` (`Unorm8.g`): angle-gated (`> 35°` dihedral) vertical wall-quad
//!   parameter `u ∈ [0, 1]` (`0` / `255` at sharp corners, `128` on smooth curved
//!   edges, roofs, and soffits so curved towers never leak bevel lines).
//! - `color[2]` (`Unorm8.b`): uniform per-building encoded full height
//!   `round(sqrt(H / BUILDING_MAX_HEIGHT_M) * 255)`.
//! - `color[3]` (`Unorm8.a`): uniform per-building footprint bounding radius
//!   `round(clamp(R_bldg / BUILDING_MAX_RADIUS_M, 0, 1) * 255)`.
//! - `feature[0]` (`u16`): bit-exact building-constant chunk-local centroid
//!   `(cz_u8 << 8) | cx_u8`, identical across every vertex of one building so
//!   ducked roofs stay 100% horizontal and far-plane clip-culling is shard-free.
//! - `feature[1]` (`u16`): building role flag (`< MaterialClass::Ao` so `finish()`
//!   never applies the AO/Edge depth bias): [`BLDG_FLAG_NEIGHBOR`],
//!   [`BLDG_FLAG_HOST_CROWN`], or [`BLDG_FLAG_HOST_SOFFIT`].

use knz_core::geo::EnuProjector;
use knz_core::package::LoadedPackage;

use crate::error::SceneError;
use crate::math::{vec3, Aabb, Mat4, Vec3};
use crate::mesh::{quantize_normal, quantize_snorm16, snorm_position, IndexGroup, Layer, MeshChunk, Vertex, MAX_CHUNK_VERTICES};
use crate::plan::json::{parse_geometry, FeatureRef, FeatureStreamScanner, Shape, ShapeKind};
use crate::plan::{triangulate, OutdoorSurfaceKind};

/// Minimum `height_m` required for a building to extrude into 3D.
/// Footprints without `height_m`, non-finite, or `<= 0.5 m` remain 2D-only.
pub const BUILDING_MIN_HEIGHT_M: f32 = 0.5;

/// Upper safety clamp for `height_m` (also the `position[3]` snorm16 scale).
pub const BUILDING_MAX_HEIGHT_M: f32 = 400.0;

/// Maximum footprint bounding radius encoded in `color[3]` (`Unorm8`).
pub const BUILDING_MAX_RADIUS_M: f32 = 128.0;

/// Safety magnitude bound for `base_z_m` relative to anchor datum (metres).
/// Extreme/uncalibrated datums outside `(-1000, 1000)` fall back cleanly to `0.0`.
pub const BUILDING_MAX_BASE_Z_ABS_M: f64 = 1.0e3;

/// Default spatial tile width in metres when `manifest.context_ground` does not
/// declare one, matching `context_ground`'s ~150 m grid.
pub const DEFAULT_BUILDING_CHUNK_SIZE_M: f64 = 150.0;

/// Cosine of `35°` dihedral threshold for sharp vertical corner catchlights.
/// Adjacent wall edges with `dot(n_prev, n_curr) < SHARP_CORNER_COS` are treated
/// as architectural corners (`> 35°` turn); smoother curved towers stay un-bevelled.
const SHARP_CORNER_COS: f64 = 0.819_152_044_288_991_8;

/// Share of a `neighbor_building` footprint inside [`StationOutline`] at or above
/// which the footprint is treated as a stray piece of the station itself and not
/// extruded. Leftover slivers of an unmarked host tower sit 83–100% inside the
/// above-ground floors; a real neighbour that abuts or straddles the station edge
/// stays far below, since most of its footprint is outdoors.
pub const STATION_INTERIOR_SKIP_FRACTION: f64 = 0.8;

/// Each footprint triangle is split into `n²` equal-area sub-triangles whose
/// centroids are tested against the outline; `n²` tracks the triangle's area
/// in square metres within this range (16 to 256 samples per triangle).
const INTERIOR_SAMPLE_GRID: std::ops::RangeInclusive<usize> = 4..=16;

/// `feature[1]` role tag for grounded `neighbor_building` and lateral `host_wing` geometry.
pub const BLDG_FLAG_NEIGHBOR: u16 = 0;
/// `feature[1]` role tag for elevated `host_building` upper tower crown roofs and walls.
pub const BLDG_FLAG_HOST_CROWN: u16 = 1;
/// `feature[1]` role tag for the downward `-Y` cutaway soffit cap closing a `host_building` crown.
pub const BLDG_FLAG_HOST_SOFFIT: u16 = 2;

/// Metadata stored alongside each `host_building` chunk for mode-aware cutaway
/// visibility and vertical explode synchronization (`cut_base_z_m * (explode - 1.0)`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HostBuildingMeta {
    /// Highest modeled indoor floor ordinal beneath this crown, if declared.
    pub host_floor_max_ordinal: Option<i32>,
    /// Cutaway base elevation in world metres (at explode factor 1.0).
    pub cut_base_z_m: f32,
}

/// Extruded 3D building batches partitioned into Slot A (`neighbors`) and Slot B (`hosts`).
#[derive(Debug, Default)]
pub struct ExtrudedBuildings {
    /// Grounded `neighbor_building` + lateral `host_wing` chunks (Slot A).
    pub neighbors: Vec<MeshChunk>,
    /// Elevated `host_building` upper tower crown chunks (Slot B).
    pub hosts: Vec<MeshChunk>,
    /// Per-chunk cutaway metadata parallel to [`hosts`](Self::hosts).
    pub host_meta: Vec<HostBuildingMeta>,
    /// `neighbor_building` polygons not extruded because they lie inside the
    /// station's above-ground floors (see [`STATION_INTERIOR_SKIP_FRACTION`]).
    pub skipped_inside_station: usize,
    /// Exact extruded roof elevation (`base_y + height_m`) for each heighted
    /// building label whose point falls inside an extruded building polygon.
    pub label_roof_y: Vec<Option<f32>>,
}

/// Union of the station's above-ground (`ordinal >= 0`) IMDF level outlines in
/// world `(x, z)`. Underground levels are left out: real buildings stand on top
/// of underground concourses.
#[derive(Debug, Default)]
pub struct StationOutline {
    points: Vec<[f64; 2]>,
    /// Start of each ring in `points`.
    rings: Vec<usize>,
    /// Each polygon's ring range and its `[min_x, min_z, max_x, max_z]` bounds.
    polygons: Vec<(std::ops::Range<usize>, [f64; 4])>,
    bounds: [f64; 4],
}

impl StationOutline {
    /// Reads the above-ground level outlines from raw `level.geojson` bytes.
    /// Malformed JSON yields an empty outline, which skips nothing.
    pub fn from_levels_geojson(json: &[u8], projector: EnuProjector, datum_elev_m: f64) -> Self {
        let mut outline = Self::default();
        let mut shape = Shape::default();
        let mut scanner = FeatureStreamScanner::new();
        let fed = scanner.feed(json, |feature| outline.add_level(&feature, &mut shape, projector, datum_elev_m));
        if fed.is_err() || scanner.finish().is_err() {
            return Self::default();
        }
        outline
    }

    /// Streams `<imdf>/level.geojson` from `pkg`; empty when absent or malformed.
    pub fn from_package(pkg: &LoadedPackage) -> Self {
        let manifest = pkg.manifest();
        let dir = manifest.entries.imdf_manifest.as_deref().and_then(|m| m.rsplit_once('/')).map_or("imdf", |(dir, _)| dir);
        let path = format!("{dir}/level.geojson");
        if pkg.archive().get(&path).is_none() {
            return Self::default();
        }
        let (projector, datum) = (*pkg.projector(), manifest.anchor.elev_m);
        let mut outline = Self::default();
        let mut shape = Shape::default();
        let mut scanner = FeatureStreamScanner::new();
        let read = pkg.stream_text_entry(&path, |chunk| scanner.feed(chunk, |feature| outline.add_level(&feature, &mut shape, projector, datum)));
        if read.is_err() || scanner.finish().is_err() {
            return Self::default();
        }
        outline
    }

    pub fn is_empty(&self) -> bool {
        self.polygons.is_empty()
    }

    fn add_level(&mut self, feature: &FeatureRef<'_>, shape: &mut Shape, projector: EnuProjector, datum: f64) -> Result<(), SceneError> {
        let (Some(ordinal), Some(geometry)) = (feature.ordinal, feature.geometry) else { return Ok(()) };
        if ordinal < 0.0 {
            return Ok(());
        }
        parse_geometry(geometry, shape)?;
        if shape.kind != ShapeKind::Polygons {
            return Ok(());
        }
        for polygon in 0..shape.polygons.len() {
            let first_ring = self.rings.len();
            let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
            for part in shape.polygon(polygon) {
                let points = shape.part(part);
                if points.len() < 3 {
                    continue;
                }
                self.rings.push(self.points.len());
                for &[lon, lat] in points {
                    let [east, north, _] = projector.to_enu(lon, lat, datum);
                    let p = [east, -north];
                    bb = [bb[0].min(p[0]), bb[1].min(p[1]), bb[2].max(p[0]), bb[3].max(p[1])];
                    self.points.push(p);
                }
            }
            if self.rings.len() == first_ring {
                continue;
            }
            self.bounds = if self.polygons.is_empty() {
                bb
            } else {
                let b = self.bounds;
                [b[0].min(bb[0]), b[1].min(bb[1]), b[2].max(bb[2]), b[3].max(bb[3])]
            };
            self.polygons.push((first_ring..self.rings.len(), bb));
        }
        Ok(())
    }

    /// The outline edges that can decide containment of a point in `fb`
    /// (`[min_x, min_z, max_x, max_z]`), grouped per polygon: a `+x` ray from
    /// inside `fb` only crosses edges spanning its `z` and not wholly left of it.
    fn edges_near(&self, fb: [f64; 4], edges: &mut Vec<[[f64; 2]; 2]>, groups: &mut Vec<usize>) {
        edges.clear();
        groups.clear();
        let b = self.bounds;
        if b[2] < fb[0] || b[3] < fb[1] || b[0] > fb[2] || b[1] > fb[3] {
            return;
        }
        for (rings, bb) in &self.polygons {
            if bb[2] < fb[0] || bb[3] < fb[1] || bb[0] > fb[2] || bb[1] > fb[3] {
                continue;
            }
            groups.push(edges.len());
            for r in rings.clone() {
                let end = self.rings.get(r + 1).copied().unwrap_or(self.points.len());
                let ring = &self.points[self.rings[r]..end];
                let mut j = ring.len() - 1;
                for i in 0..ring.len() {
                    let (a, b) = (ring[j], ring[i]);
                    j = i;
                    if a[1].max(b[1]) < fb[1] || a[1].min(b[1]) > fb[3] || a[0].max(b[0]) < fb[0] {
                        continue;
                    }
                    edges.push([a, b]);
                }
            }
        }
    }

    /// Area-weighted share of the triangulated footprint inside the outline.
    /// Stops early, returning a value below `target`, once the share can no
    /// longer reach `target`.
    fn inside_fraction(&self, ring: &[[f64; 2]], triangles: &[u32], target: f64) -> f64 {
        let mut fb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for &[x, z] in ring {
            fb = [fb[0].min(x), fb[1].min(z), fb[2].max(x), fb[3].max(z)];
        }
        let (mut edges, mut groups) = (Vec::new(), Vec::new());
        self.edges_near(fb, &mut edges, &mut groups);
        if groups.is_empty() {
            return 0.0;
        }
        // Even-odd per polygon (outer ring and holes); inside any one counts.
        let contains = |[x, z]: [f64; 2]| {
            (0..groups.len()).any(|g| {
                let group = &edges[groups[g]..groups.get(g + 1).copied().unwrap_or(edges.len())];
                group.iter().filter(|[[xa, za], [xb, zb]]| (*za > z) != (*zb > z) && x < (xb - xa) * (z - za) / (zb - za) + xa).count() % 2 == 1
            })
        };
        let area_of = |t: &[u32]| {
            let [a, b, c] = [0, 1, 2].map(|k| ring[t[k] as usize]);
            ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs()
        };
        let total: f64 = triangles.chunks_exact(3).map(area_of).sum();
        if total <= 0.0 {
            return 0.0;
        }
        let mut outside = 0.0;
        for t in triangles.chunks_exact(3) {
            let [a, b, c] = [0, 1, 2].map(|k| ring[t[k] as usize]);
            let area = area_of(t);
            // `area` is twice the triangle's area: about one sample per square metre.
            let grid = ((area / 2.0).sqrt().ceil() as usize).clamp(*INTERIOR_SAMPLE_GRID.start(), *INTERIOR_SAMPLE_GRID.end());
            let n = grid as f64;
            let at = |u: f64, v: f64| [a[0] + (b[0] - a[0]) * u / n + (c[0] - a[0]) * v / n, a[1] + (b[1] - a[1]) * u / n + (c[1] - a[1]) * v / n];
            let mut hits = 0usize;
            for i in 0..grid {
                for j in 0..grid - i {
                    let (i, j) = (i as f64, j as f64);
                    hits += usize::from(contains(at(i + 1.0 / 3.0, j + 1.0 / 3.0)));
                    if i + j + 2.0 <= n {
                        hits += usize::from(contains(at(i + 2.0 / 3.0, j + 2.0 / 3.0)));
                    }
                }
            }
            outside += area * (1.0 - hits as f64 / (n * n));
            if 1.0 - outside / total < target {
                break;
            }
        }
        1.0 - outside / total
    }

    /// Whether the footprint should be left out as part of the station.
    fn swallows(&self, ring: &[[f64; 2]], triangles: &[u32]) -> bool {
        !self.is_empty() && self.inside_fraction(ring, triangles, STATION_INTERIOR_SKIP_FRACTION) >= STATION_INTERIOR_SKIP_FRACTION
    }
}

/// Decodes a building vertex's `position[3]` snorm16 lane back into extrusion
/// height in metres (`0.0..=BUILDING_MAX_HEIGHT_M`).
#[inline]
pub fn decode_extrude_dy(w_snorm16: i16) -> f32 {
    (f32::from(w_snorm16) / 32_767.0).max(0.0) * BUILDING_MAX_HEIGHT_M
}

/// Encodes full building height `H ∈ [0, BUILDING_MAX_HEIGHT_M]` into `color[2]` (`Unorm8`).
#[inline]
pub fn encode_sqrt_height(height_m: f32) -> u8 {
    let norm = (height_m / BUILDING_MAX_HEIGHT_M).clamp(0.0, 1.0).sqrt();
    (norm * 255.0).round().clamp(0.0, 255.0) as u8
}

/// Decodes `color[2]` back into full building height in metres.
#[inline]
pub fn decode_sqrt_height(q: u8) -> f32 {
    let f = f32::from(q) / 255.0;
    f * f * BUILDING_MAX_HEIGHT_M
}

/// Encodes building footprint bounding radius `R ∈ [0, BUILDING_MAX_RADIUS_M]` into `color[3]` (`Unorm8`).
#[inline]
pub fn encode_radius_m(radius_m: f32) -> u8 {
    let norm = (radius_m / BUILDING_MAX_RADIUS_M).clamp(0.0, 1.0);
    (norm * 255.0).round().clamp(0.0, 255.0) as u8
}

/// Decodes `color[3]` back into building footprint bounding radius in metres.
#[inline]
pub fn decode_radius_m(q: u8) -> f32 {
    (f32::from(q) / 255.0) * BUILDING_MAX_RADIUS_M
}

/// Packs chunk-local normalised centroid `(cx_n, cz_n) ∈ [-1, 1]^2` into `feature[0]` (`u16`).
#[inline]
pub fn pack_chunk_centroid(cx_n: f32, cz_n: f32) -> u16 {
    let cx_u8 = (((cx_n.clamp(-1.0, 1.0) * 0.5 + 0.5) * 255.0).round() as u16).min(255);
    let cz_u8 = (((cz_n.clamp(-1.0, 1.0) * 0.5 + 0.5) * 255.0).round() as u16).min(255);
    (cz_u8 << 8) | cx_u8
}

/// Unpacks `feature[0]` back into chunk-local normalised `(cx_n, cz_n) ∈ [-1, 1]^2`.
#[inline]
pub fn unpack_chunk_centroid(packed: u16) -> [f32; 2] {
    let cx_n = f32::from(packed & 0xff) * (2.0 / 255.0) - 1.0;
    let cz_n = f32::from((packed >> 8) & 0xff) * (2.0 / 255.0) - 1.0;
    [cx_n, cz_n]
}

/// Deterministic FNV-1a per-building tonal jitter in `[-127, 127]` from the
/// footprint's integer-decimetre centroid `(cx, cz)`.
fn centroid_tone_jitter(cx: f64, cz: f64) -> i8 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for v in [(cx * 10.0).round() as i64, (cz * 10.0).round() as i64] {
        for b in v.to_le_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    // Map uniformly into [-127, 127] (avoiding -128 asymmetry).
    let byte = ((h >> 56) as u16 * 254 / 255) as i16;
    (byte - 127) as i8
}

#[derive(Clone, Copy)]
struct RawVertex {
    base: Vec3,
    extrude_dy: f32,
    normal: [i8; 4],
    color: [u8; 4],
    bldg_centroid: [f32; 2],
    flag: u16,
}

#[derive(Default)]
struct BuildingBucket {
    vertices: Vec<RawVertex>,
    indices: Vec<u32>,
    base_bounds: Aabb,
}

impl BuildingBucket {
    fn push_vertex(&mut self, base: Vec3, extrude_dy: f32, normal: [i8; 4], color: [u8; 4], bldg_centroid: [f32; 2], flag: u16) -> u32 {
        self.base_bounds.grow(base);
        let idx = self.vertices.len() as u32;
        self.vertices.push(RawVertex { base, extrude_dy, normal, color, bldg_centroid, flag });
        idx
    }

    #[allow(clippy::too_many_arguments)]
    fn push_cap(
        &mut self,
        ring: &[[f64; 2]],
        triangles: &[u32],
        base_y: f32,
        extrude_dy: f32,
        normal: [i8; 4],
        color: [u8; 4],
        bldg_centroid: [f32; 2],
        flag: u16,
        downward: bool,
    ) {
        let base_idx = self.vertices.len() as u32;
        for &[x, z] in ring {
            self.push_vertex(vec3(x as f32, base_y, z as f32), extrude_dy, normal, color, bldg_centroid, flag);
        }
        for tri in triangles.chunks_exact(3) {
            let (i0, mut i1, mut i2) = (tri[0], tri[1], tri[2]);
            let (a, b, c) = (ring[i0 as usize], ring[i1 as usize], ring[i2 as usize]);
            let cross_y = (b[1] - a[1]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[1] - a[1]);
            if (cross_y < 0.0) != downward {
                std::mem::swap(&mut i1, &mut i2);
            }
            self.indices.extend_from_slice(&[base_idx + i0, base_idx + i1, base_idx + i2]);
        }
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
            let cx_n = (v.bldg_centroid[0] - center.x) * inv;
            let cz_n = (v.bldg_centroid[1] - center.z) * inv;
            let packed_centroid = pack_chunk_centroid(cx_n, cz_n);
            Vertex {
                position: [quantize_snorm16(p.x), quantize_snorm16(p.y), quantize_snorm16(p.z), qh],
                normal: v.normal,
                color: v.color,
                feature: [packed_centroid, v.flag],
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

/// Unified bucket key for Slot A (`is_host == false`) and Slot B (`is_host == true`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct BucketKey {
    is_host: bool,
    gx: i32,
    gz: i32,
    max_ordinal: Option<i32>,
    cut_base_dm: i32,
}

struct BuildingAccumulator {
    projector: EnuProjector,
    datum_elev_m: f64,
    cell_size_m: f64,
    outline: StationOutline,
    skipped_inside_station: usize,
    label_xz: Vec<[f64; 2]>,
    label_roof_y: Vec<Option<f32>>,
    buckets: Vec<(BucketKey, f32, BuildingBucket)>,
    shape: Shape,
    ring: Vec<[f64; 2]>,
    wall_ring: Vec<[f64; 2]>,
    starts: Vec<usize>,
    triangles: Vec<u32>,
}

/// True when `p` lies inside (or on an edge of) the 2D triangle `(a, b, c)`.
fn point_in_tri(p: [f64; 2], a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> bool {
    let cross = |u: [f64; 2], v: [f64; 2]| (v[0] - u[0]) * (p[1] - u[1]) - (v[1] - u[1]) * (p[0] - u[0]);
    let (d0, d1, d2) = (cross(a, b), cross(b, c), cross(c, a));
    let has_neg = d0 < 0.0 || d1 < 0.0 || d2 < 0.0;
    let has_pos = d0 > 0.0 || d1 > 0.0 || d2 > 0.0;
    !(has_neg && has_pos)
}

impl BuildingAccumulator {
    fn new(projector: EnuProjector, datum_elev_m: f64, cell_size_m: f64, outline: StationOutline, label_xz: Vec<[f64; 2]>) -> Self {
        let cell_size_m = if cell_size_m.is_finite() && cell_size_m >= 20.0 { cell_size_m } else { DEFAULT_BUILDING_CHUNK_SIZE_M };
        let label_roof_y = vec![None; label_xz.len()];
        Self {
            projector,
            datum_elev_m,
            cell_size_m,
            outline,
            skipped_inside_station: 0,
            label_xz,
            label_roof_y,
            buckets: Vec::new(),
            shape: Shape::default(),
            ring: Vec::new(),
            wall_ring: Vec::new(),
            starts: Vec::new(),
            triangles: Vec::new(),
        }
    }

    fn ingest(&mut self, feature: &FeatureRef<'_>) -> Result<(), SceneError> {
        let kind_str = feature.kind.as_deref();
        let is_host = kind_str == Some("host_building");
        let is_neighbor = !is_host && kind_str.and_then(OutdoorSurfaceKind::parse) == Some(OutdoorSurfaceKind::NeighborBuilding);
        if !is_neighbor && !is_host {
            return Ok(());
        }
        let Some(raw_height) = feature.height_m else { return Ok(()) };
        if !raw_height.is_finite() || raw_height <= f64::from(BUILDING_MIN_HEIGHT_M) {
            return Ok(());
        }
        let height_m = (raw_height as f32).clamp(BUILDING_MIN_HEIGHT_M, BUILDING_MAX_HEIGHT_M);
        let base_y = feature.base_z_m.filter(|z| z.is_finite() && z.abs() < BUILDING_MAX_BASE_Z_ABS_M).map_or(0.0, |z| z as f32);
        let Some(geometry) = feature.geometry else { return Ok(()) };

        parse_geometry(geometry, &mut self.shape)?;
        if self.shape.kind != ShapeKind::Polygons {
            return Ok(());
        }

        let q_sqrt_h = encode_sqrt_height(height_m);
        let wall_flag = if is_host { BLDG_FLAG_HOST_CROWN } else { BLDG_FLAG_NEIGHBOR };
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
            if !is_host && self.outline.swallows(&self.ring, &self.triangles) {
                self.skipped_inside_station += 1;
                continue;
            }

            let outer_end = self.starts.get(1).copied().unwrap_or(self.ring.len());
            let outer = &self.ring[self.starts[0]..outer_end];
            let (mut sum_x, mut sum_z) = (0.0, 0.0);
            let (mut min_x, mut max_x) = (f64::INFINITY, f64::NEG_INFINITY);
            let (mut min_z, mut max_z) = (f64::INFINITY, f64::NEG_INFINITY);
            for &[x, z] in outer {
                sum_x += x;
                sum_z += z;
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_z = min_z.min(z);
                max_z = max_z.max(z);
            }
            if !self.label_xz.is_empty() {
                let roof_y = base_y + height_m;
                for (i, &p) in self.label_xz.iter().enumerate() {
                    if p[0] >= min_x
                        && p[0] <= max_x
                        && p[1] >= min_z
                        && p[1] <= max_z
                        && self.triangles.chunks_exact(3).any(|t| point_in_tri(p, self.ring[t[0] as usize], self.ring[t[1] as usize], self.ring[t[2] as usize]))
                    {
                        self.label_roof_y[i] = Some(self.label_roof_y[i].map_or(roof_y, |prev| prev.max(roof_y)));
                    }
                }
            }
            let inv_n = 1.0 / (outer.len() as f64);
            let cx = sum_x * inv_n;
            let cz = sum_z * inv_n;
            let mut r_sq = 0.0f64;
            for &[x, z] in outer {
                let dx = x - cx;
                let dz = z - cz;
                r_sq = r_sq.max(dx * dx + dz * dz);
            }
            let q_radius = encode_radius_m(r_sq.sqrt() as f32);
            let tone_jitter = centroid_tone_jitter(cx, cz);
            let bldg_centroid = [cx as f32, cz as f32];

            let gx = (cx / self.cell_size_m).floor() as i32;
            let gz = (cz / self.cell_size_m).floor() as i32;
            let key = if is_host {
                BucketKey { is_host: true, gx, gz, max_ordinal: feature.host_floor_max_ordinal, cut_base_dm: (base_y * 10.0).round() as i32 }
            } else {
                BucketKey { is_host: false, gx, gz, max_ordinal: None, cut_base_dm: 0 }
            };
            let idx = match self.buckets.binary_search_by_key(&key, |(k, _, _)| *k) {
                Ok(pos) => pos,
                Err(pos) => {
                    self.buckets.insert(pos, (key, base_y, BuildingBucket::default()));
                    pos
                }
            };
            let bucket = &mut self.buckets[idx].2;

            // 1. Roof triangles (CCW seen from +Y, normal = +Y) and host crown -Y cutaway soffit cap.
            let mut roof_normal = quantize_normal(Vec3::UP);
            roof_normal[3] = tone_jitter;
            bucket.push_cap(&self.ring, &self.triangles, base_y, height_m, roof_normal, [255, 128, q_sqrt_h, q_radius], bldg_centroid, wall_flag, false);
            if is_host {
                let mut soffit_normal = quantize_normal(vec3(0.0, -1.0, 0.0));
                soffit_normal[3] = tone_jitter;
                bucket.push_cap(
                    &self.ring,
                    &self.triangles,
                    base_y,
                    0.0,
                    soffit_normal,
                    [0, 128, q_sqrt_h, q_radius],
                    bldg_centroid,
                    BLDG_FLAG_HOST_SOFFIT,
                    true,
                );
            }

            // 2. Vertical side walls for exterior ring (outward normals) and every courtyard hole
            //    ring (inward-into-courtyard normals), flat-shaded per edge with angle-gated
            //    (`> 35°` dihedral) vertical corner catchlight parameter `u` in `color[1]`.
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
                self.wall_ring.clear();
                for k in 0..n {
                    let pt = if reverse { ring[(n - k) % n] } else { ring[k] };
                    if self.wall_ring.last().is_some_and(|prev| (pt[0] - prev[0]).hypot(pt[1] - prev[1]) < 1e-6) {
                        continue;
                    }
                    self.wall_ring.push(pt);
                }
                while self.wall_ring.len() >= 2
                    && (self.wall_ring[0][0] - self.wall_ring[self.wall_ring.len() - 1][0])
                        .hypot(self.wall_ring[0][1] - self.wall_ring[self.wall_ring.len() - 1][1])
                        < 1e-6
                {
                    self.wall_ring.pop();
                }
                let m = self.wall_ring.len();
                if m < 3 {
                    continue;
                }
                let edge_n = |idx: usize| -> (f64, f64) {
                    let a = self.wall_ring[idx];
                    let b = self.wall_ring[(idx + 1) % m];
                    let dx = b[0] - a[0];
                    let dz = b[1] - a[1];
                    let len = dx.hypot(dz).max(1e-9);
                    (dz / len, -dx / len)
                };
                for k in 0..m {
                    let (pnx, pnz) = edge_n((k + m - 1) % m);
                    let (cnx, cnz) = edge_n(k);
                    let (nnx, nnz) = edge_n((k + 1) % m);
                    let u_b = if cnx * nnx + cnz * nnz < SHARP_CORNER_COS { 0 } else { 128 };
                    let u_a = if pnx * cnx + pnz * cnz < SHARP_CORNER_COS { 255 } else { 128 };

                    let mut normal = quantize_normal(vec3(cnx as f32, 0.0, cnz as f32));
                    normal[3] = tone_jitter;
                    let a = self.wall_ring[k];
                    let b = self.wall_ring[(k + 1) % m];
                    let pa = vec3(a[0] as f32, base_y, a[1] as f32);
                    let pb = vec3(b[0] as f32, base_y, b[1] as f32);
                    let v0 = bucket.push_vertex(pb, 0.0, normal, [0, u_b, q_sqrt_h, q_radius], bldg_centroid, wall_flag);
                    let v1 = bucket.push_vertex(pa, 0.0, normal, [0, u_a, q_sqrt_h, q_radius], bldg_centroid, wall_flag);
                    let v2 = bucket.push_vertex(pa, height_m, normal, [255, u_a, q_sqrt_h, q_radius], bldg_centroid, wall_flag);
                    let v3 = bucket.push_vertex(pb, height_m, normal, [255, u_b, q_sqrt_h, q_radius], bldg_centroid, wall_flag);
                    bucket.indices.extend_from_slice(&[v0, v1, v2, v0, v2, v3]);
                }
            }
        }
        Ok(())
    }

    fn finish(self) -> ExtrudedBuildings {
        let mut out =
            ExtrudedBuildings { skipped_inside_station: self.skipped_inside_station, label_roof_y: self.label_roof_y, ..ExtrudedBuildings::default() };
        for (key, cut_base_z_m, bucket) in self.buckets {
            if key.is_host {
                let meta = HostBuildingMeta { host_floor_max_ordinal: key.max_ordinal, cut_base_z_m };
                for chunk in bucket.into_chunks() {
                    out.hosts.push(chunk);
                    out.host_meta.push(meta);
                }
            } else {
                out.neighbors.extend(bucket.into_chunks());
            }
        }
        out
    }
}

fn feed_chunk(scanner: &mut FeatureStreamScanner, acc: &mut BuildingAccumulator, chunk: &[u8]) -> Result<(), SceneError> {
    scanner.feed(chunk, |feature| acc.ingest(&feature))
}

/// Extrudes all eligible `neighbor_building` and `host_building` features from
/// raw GeoJSON bytes into Slot A (`neighbors`) and Slot B (`hosts`) `IDX16` chunks.
pub fn extrude_all_buildings_geojson(json: &[u8], projector: EnuProjector, datum_elev_m: f64, chunk_size_m: f64) -> ExtrudedBuildings {
    extrude_station_buildings_geojson(json, StationOutline::default(), projector, datum_elev_m, chunk_size_m)
}

/// [`extrude_all_buildings_geojson`], leaving out `neighbor_building` polygons
/// that lie inside `outline` (host buildings are always kept).
pub fn extrude_station_buildings_geojson(
    json: &[u8],
    outline: StationOutline,
    projector: EnuProjector,
    datum_elev_m: f64,
    chunk_size_m: f64,
) -> ExtrudedBuildings {
    let mut acc = BuildingAccumulator::new(projector, datum_elev_m, chunk_size_m, outline, Vec::new());
    let mut scanner = FeatureStreamScanner::new();
    if feed_chunk(&mut scanner, &mut acc, json).is_err() || scanner.finish().is_err() {
        return ExtrudedBuildings::default();
    }
    acc.finish()
}

/// Extrudes all eligible `neighbor_building` features from raw GeoJSON bytes
/// into spatially bucketed `IDX16` [`MeshChunk`]s.
pub fn extrude_buildings_geojson(json: &[u8], projector: EnuProjector, datum_elev_m: f64, chunk_size_m: f64) -> Vec<MeshChunk> {
    extrude_all_buildings_geojson(json, projector, datum_elev_m, chunk_size_m).neighbors
}

/// Streams `context/plan.geojson` from `pkg` (64 KiB chunks, zero full-DOM
/// allocation) and extrudes every eligible `neighbor_building` and
/// `host_building` (`height_m > 0.5`) into Slot A & Slot B `IDX16` chunks.
/// Neighbour footprints inside the station's above-ground floors are left out
/// ([`StationOutline`]).
///
/// Older bundles without `context/plan.geojson` or without `height_m` yield
/// empty batches with zero errors; malformed JSON degrades cleanly to empty.
pub fn build_station_buildings(pkg: &LoadedPackage) -> ExtrudedBuildings {
    let Some(path) = pkg.context_plan_path() else {
        return ExtrudedBuildings::default();
    };
    let manifest = pkg.manifest();
    let chunk_size_m =
        manifest.context_ground.as_ref().map(|g| g.chunk_size_m).filter(|&s| s.is_finite() && s >= 20.0).unwrap_or(DEFAULT_BUILDING_CHUNK_SIZE_M);
    // Unheighted labels keep `f64::NAN` so they stay on the ground per spec.
    let label_xz =
        pkg.building_labels().iter().map(|l| if l.height_m.is_some() { [f64::from(l.xy[0]), -f64::from(l.xy[1])] } else { [f64::NAN, f64::NAN] }).collect();
    let mut acc = BuildingAccumulator::new(*pkg.projector(), manifest.anchor.elev_m, chunk_size_m, StationOutline::from_package(pkg), label_xz);
    let mut scanner = FeatureStreamScanner::new();
    let read = pkg.stream_text_entry(path, |chunk| feed_chunk(&mut scanner, &mut acc, chunk));
    if read.is_err() || scanner.finish().is_err() {
        return ExtrudedBuildings::default();
    }
    acc.finish()
}

/// Streams `context/plan.geojson` from `pkg` and returns Slot A `neighbor_building` chunks.
pub fn build_neighbor_buildings(pkg: &LoadedPackage) -> Vec<MeshChunk> {
    build_station_buildings(pkg).neighbors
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

    fn circle_ring(cx: f64, cn: f64, r: f64, segments: usize) -> Vec<[f64; 2]> {
        let lat0 = 35.0_f64;
        let lon0 = 139.0_f64;
        let m_per_deg_lat = 110_940.0;
        let m_per_deg_lon = 111_320.0 * lat0.to_radians().cos();
        let mut pts = Vec::with_capacity(segments + 1);
        for i in 0..=segments {
            let a = (i % segments) as f64 * std::f64::consts::TAU / segments as f64;
            let e = cx + r * a.cos();
            let n = cn + r * a.sin();
            pts.push([lon0 + e / m_per_deg_lon, lat0 + n / m_per_deg_lat]);
        }
        pts
    }

    /// Asserts every triangle in `chunk` (at full extruded height) has strictly
    /// outward CCW winding matching its stored vertex normal (`(p1 - p0) x (p2 - p0) . n > 0`),
    /// proving `wgpu::Face::Back` culling is 100% winding-safe.
    fn assert_outward_ccw_winding(chunk: &MeshChunk) {
        let world_at = |v: &Vertex| {
            let mut p = chunk.model.transform_point(snorm_position(v.position));
            p.y += decode_extrude_dy(v.position[3]);
            p
        };
        for (ti, tri) in chunk.indices.chunks_exact(3).enumerate() {
            let vs = [0, 1, 2].map(|k| chunk.vertices[usize::from(tri[k])]);
            let ps = vs.map(|v| world_at(&v));
            let geo_n = (ps[1] - ps[0]).cross(ps[2] - ps[0]);
            let stored_n = vec3(f32::from(vs[0].normal[0]) / 127.0, f32::from(vs[0].normal[1]) / 127.0, f32::from(vs[0].normal[2]) / 127.0);
            assert!(geo_n.dot(stored_n) > 0.0, "triangle {ti} wound backwards! geo_n={geo_n:?}, stored_n={stored_n:?}, flag={}", vs[0].feature[1]);
        }
    }

    #[test]
    fn extrudes_roof_and_outward_walls_with_bit_exact_metadata_packing() {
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
        assert_outward_ccw_winding(c);
        // Full-height AABB spans base_z_m .. base_z_m + height_m.
        assert!((c.bounds.min.y - 4.5).abs() < 0.05, "min.y = {}", c.bounds.min.y);
        assert!((c.bounds.max.y - 29.5).abs() < 0.05, "max.y = {}", c.bounds.max.y);

        // Every vertex of the building carries bit-identical centroid, height, radius, and tone jitter.
        let packed0 = c.vertices[0].feature[0];
        let sqrt_h0 = c.vertices[0].color[2];
        let radius0 = c.vertices[0].color[3];
        let tone0 = c.vertices[0].normal[3];
        let [cx_n, cz_n] = unpack_chunk_centroid(packed0);
        let world_c = c.model.transform_point(vec3(cx_n, 0.0, cz_n));
        assert!((world_c.x - 20.0).abs() < 0.5 && (world_c.z - -30.0).abs() < 0.5, "centroid={world_c:?}");
        assert!((decode_sqrt_height(sqrt_h0) - 25.0).abs() < 0.35, "decoded H={}", decode_sqrt_height(sqrt_h0));
        // 20x20 m square has bounding radius sqrt(10^2 + 10^2) ≈ 14.14 m.
        assert!((decode_radius_m(radius0) - 14.14).abs() < 0.6, "decoded R={}", decode_radius_m(radius0));

        let mut saw_roof = false;
        let mut wall_dirs = [false; 4]; // +X, -X, +Z, -Z
        let mut saw_sharp_u0 = false;
        let mut saw_sharp_u255 = false;
        for v in &c.vertices {
            assert_eq!(v.feature[0], packed0, "centroid must be bit-identical across all vertices of one building");
            assert_eq!(v.feature[1], BLDG_FLAG_NEIGHBOR);
            assert_eq!(v.color[2], sqrt_h0, "height lane must be bit-identical across building");
            assert_eq!(v.color[3], radius0, "radius lane must be bit-identical across building");
            assert_eq!(v.normal[3], tone0, "tone jitter must be bit-identical across building");

            let dy = decode_extrude_dy(v.position[3]);
            if v.normal[1] > 100 {
                saw_roof = true;
                assert_eq!(&v.normal[0..3], &[0, 127, 0]);
                assert_eq!(v.color[0], 255);
                assert_eq!(v.color[1], 128, "roof sets smooth neutral u = 0.5");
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
                // 90° box corners exceed 35° dihedral threshold: u must be 0 or 255.
                assert!(v.color[1] == 0 || v.color[1] == 255, "90-deg corner must encode u=0 or 255, got {}", v.color[1]);
                saw_sharp_u0 |= v.color[1] == 0;
                saw_sharp_u255 |= v.color[1] == 255;
                if v.color[0] == 0 {
                    assert_eq!(dy, 0.0, "base ring sits flush");
                } else {
                    assert_eq!(v.color[0], 255);
                    assert!((dy - 25.0).abs() < 0.05, "wall top dy = {dy}");
                }
            }
        }
        assert!(saw_roof && saw_sharp_u0 && saw_sharp_u255);
        assert!(wall_dirs.iter().all(|&d| d), "all four cardinal outward normals present: {wall_dirs:?}");
    }

    #[test]
    fn smooth_cylindrical_tower_suppresses_corner_bevel_u() {
        let proj = projector();
        // 24-gon has 15° exterior turn angles (< 35° dihedral threshold): every wall quad gets u = 128.
        let json = serde_json::to_vec(&json!({
            "type": "FeatureCollection",
            "features": [
                {
                    "type": "Feature",
                    "properties": { "surface_kind": "neighbor_building", "height_m": 120.0 },
                    "geometry": { "type": "Polygon", "coordinates": [circle_ring(0.0, 0.0, 20.0, 24)] }
                }
            ]
        }))
        .unwrap();
        let chunks = extrude_buildings_geojson(&json, proj, 0.0, 150.0);
        assert_eq!(chunks.len(), 1);
        assert_outward_ccw_winding(&chunks[0]);
        assert!(chunks[0].vertices.iter().all(|v| v.color[1] == 128), "curved tower must encode u = 128 on every vertex");
    }

    #[test]
    fn skips_missing_invalid_or_tiny_heights_and_clamps_extreme_heights_and_base_z() {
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
                { "properties": { "kind": "neighbor_building", "base_z_m": 5000.0, "height_m": 999.0 }, "geometry": poly(120.0) }
            ]
        }))
        .unwrap();
        let chunks = extrude_buildings_geojson(&json, proj, 0.0, 500.0);
        assert_eq!(chunks.len(), 1, "only the single valid building extrudes");
        assert_eq!(chunks[0].indices.len(), 30);
        // Absurd base_z_m (>= 1e3) safely falls back to 0.0; height clamped to 400.0 m.
        assert!(chunks[0].bounds.min.y.abs() < 0.05, "min.y = {}", chunks[0].bounds.min.y);
        assert!((chunks[0].bounds.max.y - BUILDING_MAX_HEIGHT_M).abs() < 0.1);
    }

    #[test]
    fn extrudes_host_building_crowns_with_soffit_cap_and_explode_metadata() {
        let proj = projector();
        let json = serde_json::to_vec(&json!({
            "type": "FeatureCollection",
            "features": [
                {
                    "properties": { "surface_kind": "neighbor_building", "base_z_m": 0.0, "height_m": 40.0 },
                    "geometry": { "type": "Polygon", "coordinates": [rect_ring(&proj, -40.0, 0.0, -20.0, 20.0)] }
                },
                {
                    "properties": {
                        "surface_kind": "host_building",
                        "base_z_m": 18.5,
                        "height_m": 180.0,
                        "host_floor_max_ordinal": 4
                    },
                    "geometry": { "type": "Polygon", "coordinates": [rect_ring(&proj, 0.0, 0.0, 30.0, 30.0)] }
                },
                {
                    "properties": {
                        "kind": "host_building",
                        "base_z_m": 12.0,
                        "height_m": 60.0,
                        "host_floor_max_ordinal": 2
                    },
                    "geometry": { "type": "Polygon", "coordinates": [rect_ring(&proj, 40.0, 0.0, 60.0, 20.0)] }
                }
            ]
        }))
        .unwrap();
        let out = extrude_all_buildings_geojson(&json, proj, 0.0, 150.0);
        assert_eq!(out.neighbors.len(), 1);
        assert_eq!(out.hosts.len(), 2, "distinct (ordinal, cut_base_z_m) crowns partition cleanly");
        assert_outward_ccw_winding(&out.neighbors[0]);

        for (chunk, meta) in out.hosts.iter().zip(&out.host_meta) {
            // 4 roof verts + 4 soffit verts + 16 wall verts = 24 verts; 2 roof + 2 soffit + 8 wall = 12 tris.
            assert_eq!(chunk.vertices.len(), 24);
            assert_eq!(chunk.triangle_count(), 12);
            assert_outward_ccw_winding(chunk);
            assert!((chunk.bounds.min.y - meta.cut_base_z_m).abs() < 0.05);

            let soffit_verts: Vec<_> = chunk.vertices.iter().filter(|v| v.feature[1] == BLDG_FLAG_HOST_SOFFIT).collect();
            assert_eq!(soffit_verts.len(), 4);
            for sv in soffit_verts {
                assert_eq!(&sv.normal[0..3], &[0, -127, 0], "soffit cap normal must point -Y");
                assert_eq!(decode_extrude_dy(sv.position[3]), 0.0, "soffit cap sits flush at cut_base_z_m");
                assert_eq!(sv.color[0], 0);
                assert_eq!(sv.color[1], 128);
            }
            let crown_verts: Vec<_> = chunk.vertices.iter().filter(|v| v.feature[1] == BLDG_FLAG_HOST_CROWN).collect();
            assert_eq!(crown_verts.len(), 20);
        }
        let ords: Vec<_> = out.host_meta.iter().map(|m| (m.host_floor_max_ordinal, m.cut_base_z_m)).collect();
        assert!(ords.contains(&(Some(4), 18.5)));
        assert!(ords.contains(&(Some(2), 12.0)));
    }

    /// Station levels: an above-ground 100x60 m concourse at `(0..100, 0..60)` and
    /// an underground level reaching further east to `e = 300`.
    fn station_outline(proj: &EnuProjector) -> StationOutline {
        let level = |ordinal: i32, ring: Vec<[f64; 2]>| json!({ "type": "Feature", "properties": { "ordinal": ordinal }, "geometry": { "type": "Polygon", "coordinates": [ring] } });
        let json = serde_json::to_vec(&json!({
            "type": "FeatureCollection",
            "features": [level(0, rect_ring(proj, 0.0, 0.0, 100.0, 60.0)), level(2, rect_ring(proj, 0.0, 0.0, 100.0, 60.0)), level(-1, rect_ring(proj, 0.0, 0.0, 300.0, 60.0))]
        }))
        .unwrap();
        let outline = StationOutline::from_levels_geojson(&json, *proj, 0.0);
        assert!(!outline.is_empty());
        outline
    }

    fn building(kind: &str, height_m: f64, ring: Vec<[f64; 2]>) -> serde_json::Value {
        json!({ "type": "Feature", "properties": { "surface_kind": kind, "base_z_m": 1.0, "height_m": height_m }, "geometry": { "type": "Polygon", "coordinates": [ring] } })
    }

    /// A thin 134 m sliver standing inside the concourse, as leftover tower pieces do.
    fn sliver(proj: &EnuProjector) -> serde_json::Value {
        building("neighbor_building", 134.0, rect_ring(proj, 40.0, 20.0, 42.0, 45.0))
    }

    fn extrude_in_station(proj: &EnuProjector, features: Vec<serde_json::Value>) -> ExtrudedBuildings {
        let json = serde_json::to_vec(&json!({ "type": "FeatureCollection", "features": features })).unwrap();
        extrude_station_buildings_geojson(&json, station_outline(proj), *proj, 0.0, 150.0)
    }

    /// World `x` extent of every extruded neighbour vertex.
    fn neighbor_x_range(out: &ExtrudedBuildings) -> (f32, f32) {
        let xs = out.neighbors.iter().flat_map(|c| c.vertices.iter().map(|v| c.model.transform_point(snorm_position(v.position)).x));
        xs.fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)))
    }

    #[test]
    fn skips_neighbor_building_inside_the_station_floors() {
        let proj = projector();
        let out = extrude_in_station(&proj, vec![sliver(&proj)]);
        assert!(out.neighbors.is_empty(), "a sliver inside the concourse must not extrude");
        assert_eq!(out.skipped_inside_station, 1);
    }

    #[test]
    fn keeps_neighbor_building_outside_the_station() {
        let proj = projector();
        let out = extrude_in_station(&proj, vec![sliver(&proj), building("neighbor_building", 30.0, rect_ring(&proj, 120.0, 10.0, 140.0, 30.0))]);
        assert_eq!(out.skipped_inside_station, 1);
        let (lo, hi) = neighbor_x_range(&out);
        assert!((lo - 120.0).abs() < 0.5 && (hi - 140.0).abs() < 0.5, "only the outside building remains: x {lo}..{hi}");
    }

    #[test]
    fn keeps_neighbor_building_straddling_the_station_edge() {
        let proj = projector();
        // 20 m wide, 6 m of it (30%) inside the concourse's east edge at e = 100.
        let out = extrude_in_station(&proj, vec![sliver(&proj), building("neighbor_building", 30.0, rect_ring(&proj, 94.0, 10.0, 114.0, 30.0))]);
        assert_eq!(out.skipped_inside_station, 1);
        let (lo, hi) = neighbor_x_range(&out);
        assert!((lo - 94.0).abs() < 0.5 && (hi - 114.0).abs() < 0.5, "the straddling building remains: x {lo}..{hi}");
    }

    #[test]
    fn keeps_neighbor_building_above_an_underground_level_only() {
        let proj = projector();
        // Inside the B1 outline (e < 300) but east of every above-ground floor.
        let out = extrude_in_station(&proj, vec![sliver(&proj), building("neighbor_building", 30.0, rect_ring(&proj, 200.0, 10.0, 220.0, 30.0))]);
        assert_eq!(out.skipped_inside_station, 1);
        let (lo, hi) = neighbor_x_range(&out);
        assert!((lo - 200.0).abs() < 0.5 && (hi - 220.0).abs() < 0.5, "the building over the underground level remains: x {lo}..{hi}");
    }

    #[test]
    fn keeps_host_building_inside_the_station_floors() {
        let proj = projector();
        let out = extrude_in_station(&proj, vec![sliver(&proj), building("host_building", 120.0, rect_ring(&proj, 10.0, 10.0, 90.0, 50.0))]);
        assert!(out.neighbors.is_empty());
        assert_eq!(out.skipped_inside_station, 1);
        assert_eq!(out.hosts.len(), 1);
        assert_eq!(out.hosts[0].vertices.len(), 24, "the host crown keeps its roof, soffit and walls");
    }

    #[test]
    fn inside_fraction_measures_area_share() {
        let outline = station_outline(&projector());
        // World `(x, z)` with `z = -north`, wound like the extruder's rings.
        let fraction = |e0: f64, e1: f64| {
            let ring = [[e0, -10.0], [e1, -10.0], [e1, -30.0], [e0, -30.0]];
            let mut tris = Vec::new();
            triangulate(&ring, &[0], &mut tris);
            outline.inside_fraction(&ring, &tris, 0.0)
        };
        assert!((fraction(94.0, 114.0) - 0.3).abs() < 0.05);
        assert!((fraction(80.0, 105.0) - 0.8).abs() < 0.05);
        assert!(fraction(40.0, 60.0) > 0.99);
        assert!(fraction(120.0, 140.0) < 0.01);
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
        assert_outward_ccw_winding(c);
        // Part 1: 8 roof tris + 8 wall edges (16 wall tris) = 24 tris.
        // Part 2: 2 roof tris + 4 wall edges (8 wall tris) = 10 tris. Total = 34 tris.
        assert_eq!(c.triangle_count(), 34);
        // Roof area = (40*40 - 10*10) + (20*20) = 1500 + 400 = 1900 m^2.
        let mut roof_area = 0.0f32;
        for tri in c.indices.chunks_exact(3) {
            let v = [0, 1, 2].map(|k| c.vertices[usize::from(tri[k])]);
            if v[0].normal[1] > 100 {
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
