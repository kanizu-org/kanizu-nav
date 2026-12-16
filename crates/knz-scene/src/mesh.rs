//! The GPU-ready mesh representation every backend consumes.
//!
//! All station geometry — decoded GLBs, synthesised circulation, the prop
//! catalog — is normalised to one **20-byte interleaved vertex** (the ADR-03
//! / `.knznav` v1.2 Layer C stride) and `<= 65,535`-vertex `IDX16` chunks:
//!
//! | Offset | Field | Bytes | `wgpu::VertexFormat` |
//! |---:|---|---|---|
//! | 0 | position `i16 × 3` + pad | 8 | `Snorm16x4` |
//! | 8 | normal `i8 × 3` + pad | 4 | `Snorm8x4` |
//! | 12 | colour `u8 × 4` (linear RGBA) | 4 | `Unorm8x4` |
//! | 16 | feature id `u16` + material class `u16` | 4 | `Uint16x2` |
//!
//! Positions stay quantised; [`MeshChunk::model`] maps the normalised
//! `[-1, 1]` cube to world metres. The package's zero pad lane after the
//! feature id carries the [`MaterialClass`], so a whole floor draws in one
//! call per layer with no texture or material bind.

use bytemuck::{Pod, Zeroable};

use crate::math::{vec3, Aabb, Mat4, Vec3};

/// `Pod`: the derive proves at compile time that the layout has no padding,
/// which is what lets [`Vertex::as_bytes`] hand the slice to a GPU as is.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Pod, Zeroable)]
pub struct Vertex {
    /// Signed-normalised position; `w` is zero padding.
    pub position: [i16; 4],
    /// Signed-normalised normal in mesh-local space; `w` is zero padding.
    pub normal: [i8; 4],
    /// Linear-light RGBA, as in glTF `COLOR_0`.
    pub color: [u8; 4],
    /// `[feature id, material class]`.
    pub feature: [u16; 2],
}

pub const VERTEX_STRIDE: usize = 20;
const _: () = assert!(std::mem::size_of::<Vertex>() == VERTEX_STRIDE);
const _: () = assert!(std::mem::align_of::<Vertex>() == 2);

/// Byte offsets of the four attributes inside a [`Vertex`].
pub const VERTEX_OFFSETS: [usize; 4] = [0, 8, 12, 16];

/// Feature id of vertices that belong to no pickable / highlightable feature.
pub const NO_FEATURE: u16 = u16::MAX;

impl Vertex {
    /// The vertex buffer bytes, ready for a GPU upload.
    pub fn as_bytes(vertices: &[Self]) -> &[u8] {
        bytemuck::cast_slice(vertices)
    }
}

/// Index buffer bytes (`IDX16`, little-endian on every supported target).
pub fn index_bytes(indices: &[u16]) -> &[u8] {
    bytemuck::cast_slice(indices)
}

/// Shading bucket of a vertex (the exporter's material names).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u16)]
pub enum MaterialClass {
    /// Painted massing: slabs, tenant blocks.
    #[default]
    Matte = 0,
    /// Paper-matte walls; slightly self-lit so they never go grey in shade.
    Paper = 1,
    /// Guarded glass: alpha-blended, drawn after everything opaque.
    Glass = 2,
    /// Rails, gates, treads: a little specular.
    Metal = 3,
    /// Pre-baked contact-AO strips on the floor.
    Ao = 4,
    /// Unlit hairlines (wall top caps, unit outlines).
    Edge = 5,
}

impl MaterialClass {
    /// Classifies a glTF material by name, falling back to its render hints.
    pub fn classify(name: Option<&str>, blend: bool, unlit: bool) -> Self {
        match name.map(str::to_ascii_lowercase).as_deref() {
            Some("paper") => Self::Paper,
            Some("glass") => Self::Glass,
            Some("metal") => Self::Metal,
            Some("ao") => Self::Ao,
            Some("edge") => Self::Edge,
            Some("matte") => Self::Matte,
            _ if blend => Self::Glass,
            _ if unlit => Self::Edge,
            _ => Self::Matte,
        }
    }

    pub fn layer(self) -> Layer {
        if self == Self::Glass {
            Layer::Glass
        } else {
            Layer::Opaque
        }
    }
}

/// Which pass an index range belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Layer {
    Opaque,
    /// Alpha-blended, depth-tested, no depth write.
    Glass,
}

/// The storeys a piece of vertical circulation occupies, in world metres at
/// explode factor 1. A flight from 1F to 2F has `lo_y` = 1F and `hi_y` = 2F;
/// one storey-high slice of an elevator shaft has `lo_y == hi_y`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Band {
    pub lo_y: f32,
    pub hi_y: f32,
}

/// Tolerance when comparing floor elevations.
pub const LEVEL_EPS: f32 = 0.01;

impl Band {
    pub fn storey(y: f32) -> Self {
        Self { lo_y: y, hi_y: y }
    }

    /// True when this band belongs to a single storey (`lo_y ≈ hi_y`, e.g. a
    /// true-scale elevator cab or intermediate pass-through ring) rather than
    /// spanning between two storeys.
    pub fn is_storey(&self) -> bool {
        (self.hi_y - self.lo_y).abs() <= LEVEL_EPS
    }

    /// 3D cutaway rule: visible when nothing of it rises above the active floor.
    pub fn visible_in_cutaway(&self, active_y: f32) -> bool {
        self.hi_y <= active_y + LEVEL_EPS
    }

    /// Plan rule: visible when it touches the active floor.
    pub fn touches(&self, active_y: f32) -> bool {
        self.lo_y <= active_y + LEVEL_EPS && self.hi_y >= active_y - LEVEL_EPS
    }
}

/// A contiguous index range drawn as one unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IndexGroup {
    pub layer: Layer,
    /// `None` for geometry whose visibility is its floor's.
    pub band: Option<Band>,
    pub start: u32,
    pub count: u32,
}

/// One `<= 65,535`-vertex `IDX16` chunk.
#[derive(Debug, Clone, Default)]
pub struct MeshChunk {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u16>,
    /// Sorted: opaque before glass, then by `(hi_y, lo_y)`.
    pub groups: Vec<IndexGroup>,
    /// Normalised position → world metres (explode factor 1).
    pub model: Mat4,
    /// World-space bounds at explode factor 1.
    pub bounds: Aabb,
    /// Decorative overlays can lie well outside the station. Never fit the camera to them.
    pub(crate) decoration: bool,
    /// `(vertices, indices)` the chunk had when
    /// [`release_geometry`](Self::release_geometry) let go of them.
    released: Option<(u32, u32)>,
}

impl MeshChunk {
    pub fn triangle_count(&self) -> usize {
        self.index_count() / 3
    }

    /// Vertices of the chunk, whether it still holds them or not.
    pub fn vertex_count(&self) -> usize {
        self.released.map_or(self.vertices.len(), |(vertices, _)| vertices as usize)
    }

    /// Indices of the chunk, whether it still holds them or not.
    pub fn index_count(&self) -> usize {
        self.released.map_or(self.indices.len(), |(_, indices)| indices as usize)
    }

    pub fn vertex_bytes(&self) -> usize {
        self.vertex_count() * VERTEX_STRIDE
    }

    pub fn index_bytes(&self) -> usize {
        self.index_count() * 2
    }

    /// False once [`release_geometry`](Self::release_geometry) ran: the
    /// groups, model and bounds are there, the vertices and indices are not.
    pub fn has_geometry(&self) -> bool {
        self.released.is_none()
    }

    /// Lets go of the vertices and indices, keeping their counts and
    /// everything a draw list is made from. A backend that uploads the chunk
    /// later decodes it again ([`SceneAssets::decode_geometry`](crate::SceneAssets::decode_geometry)).
    pub fn release_geometry(&mut self) {
        if self.released.is_none() {
            self.released = Some((self.vertices.len() as u32, self.indices.len() as u32));
            self.vertices = Vec::new();
            self.indices = Vec::new();
        }
    }

    /// World position of vertex `i` (explode factor 1).
    pub fn world_position(&self, i: usize) -> Vec3 {
        self.model.transform_point(snorm_position(self.vertices[i].position))
    }
}

pub const MAX_CHUNK_VERTICES: usize = 65_535;

pub fn snorm_position(p: [i16; 4]) -> Vec3 {
    const INV: f32 = 1.0 / 32_767.0;
    vec3((f32::from(p[0]) * INV).max(-1.0), (f32::from(p[1]) * INV).max(-1.0), (f32::from(p[2]) * INV).max(-1.0))
}

pub fn quantize_snorm16(v: f32) -> i16 {
    (v.clamp(-1.0, 1.0) * 32_767.0).round() as i16
}

pub fn quantize_normal(n: Vec3) -> [i8; 4] {
    let q = |v: f32| (v.clamp(-1.0, 1.0) * 127.0).round() as i8;
    [q(n.x), q(n.y), q(n.z), 0]
}

/// Splits arbitrarily large indexed geometry into [`MeshChunk`]s.
///
/// Triangles must arrive grouped (one [`begin_group`](Self::begin_group) per
/// run). Source vertices are copied into a chunk the first time a triangle of
/// that chunk references them.
pub(crate) struct Chunker {
    model: Mat4,
    out: Vec<MeshChunk>,
    cur: MeshChunk,
    /// `source vertex → (serial << 16) | chunk-local index`; stale serials miss.
    remap: Vec<u64>,
    serial: u64,
    group: (Layer, Option<Band>),
}

impl Chunker {
    pub(crate) fn new(model: Mat4) -> Self {
        Self { model, out: Vec::new(), cur: MeshChunk::default(), remap: Vec::new(), serial: 1, group: (Layer::Opaque, None) }
    }

    /// Declares the vertex array the following triangles index into.
    pub(crate) fn begin_source(&mut self, vertex_count: usize) {
        self.serial += 1;
        if self.remap.len() < vertex_count {
            self.remap.resize(vertex_count, 0);
        }
    }

    pub(crate) fn begin_group(&mut self, layer: Layer, band: Option<Band>) {
        self.group = (layer, band);
    }

    fn open_group(&mut self) {
        let (layer, band) = self.group;
        let at = self.cur.indices.len() as u32;
        match self.cur.groups.last() {
            Some(last) if last.layer == layer && last.band == band && last.start + last.count == at => {}
            _ => self.cur.groups.push(IndexGroup { layer, band, start: at, count: 0 }),
        }
    }

    fn flush(&mut self) {
        if self.cur.indices.is_empty() {
            self.cur = MeshChunk::default();
            return;
        }
        let mut chunk = std::mem::take(&mut self.cur);
        // Exactly sized: a chunk is kept as long as the scene.
        chunk.vertices.shrink_to_fit();
        chunk.indices.shrink_to_fit();
        chunk.groups.shrink_to_fit();
        chunk.model = self.model;
        let (mut lo, mut hi) = ([i16::MAX; 3], [i16::MIN; 3]);
        for v in &chunk.vertices {
            for a in 0..3 {
                lo[a] = lo[a].min(v.position[a]);
                hi[a] = hi[a].max(v.position[a]);
            }
        }
        let local = Aabb { min: snorm_position([lo[0], lo[1], lo[2], 0]), max: snorm_position([hi[0], hi[1], hi[2], 0]) };
        chunk.bounds = local.transformed(&self.model);
        chunk.groups.retain(|g| g.count > 0);
        self.out.push(chunk);
        self.serial += 1;
    }

    /// Appends a whole primitive when it fits the current chunk, which keeps
    /// the source's vertex order and needs no remap. Returns `false` (having
    /// done nothing) when it does not fit.
    pub(crate) fn append_whole(&mut self, src: &[Vertex], indices: impl ExactSizeIterator<Item = u32>) -> bool {
        if src.len() > MAX_CHUNK_VERTICES {
            return false;
        }
        if self.cur.vertices.len() + src.len() > MAX_CHUNK_VERTICES {
            self.flush();
        }
        self.open_group();
        let base = self.cur.vertices.len() as u32;
        self.cur.vertices.extend_from_slice(src);
        let n = indices.len() - indices.len() % 3;
        let limit = src.len() as u32;
        self.cur.indices.extend(indices.take(n).map(|i| (base + i.min(limit.saturating_sub(1))) as u16));
        self.cur.groups.last_mut().expect("open group").count += n as u32;
        // Later per-triangle appends of the same source must not trust stale entries.
        self.serial += 1;
        true
    }

    /// [`append_whole`](Self::append_whole) for a primitive that `fill`
    /// writes straight into the chunk: its `vertices` and its `indices`,
    /// counted from its own first vertex. Out-of-range indices are clamped
    /// and a trailing partial triangle dropped, as `append_whole` does.
    /// `fresh` is what to reserve, in vertices and indices, when the
    /// primitive opens a new chunk: what that chunk will hold in all.
    pub(crate) fn append_direct<E>(
        &mut self,
        vertices: usize,
        indices: usize,
        fresh: (usize, usize),
        fill: impl FnOnce(&mut [Vertex], &mut [u16]) -> Result<(), E>,
    ) -> Result<(), E> {
        debug_assert!(vertices <= MAX_CHUNK_VERTICES);
        if self.cur.vertices.len() + vertices > MAX_CHUNK_VERTICES {
            self.flush();
        }
        if self.cur.vertices.is_empty() && self.cur.indices.is_empty() {
            self.cur.vertices.reserve_exact(fresh.0);
            self.cur.indices.reserve_exact(fresh.1);
        }
        self.open_group();
        let (base, at) = (self.cur.vertices.len(), self.cur.indices.len());
        self.cur.vertices.resize(base + vertices, Vertex::default());
        self.cur.indices.resize(at + indices, 0);
        fill(&mut self.cur.vertices[base..], &mut self.cur.indices[at..])?;
        let n = indices - indices % 3;
        self.cur.indices.truncate(at + n);
        let last = (vertices as u32).saturating_sub(1);
        for index in &mut self.cur.indices[at..] {
            *index = (base as u32 + u32::from(*index).min(last)) as u16;
        }
        self.cur.groups.last_mut().expect("open group").count += n as u32;
        // Later per-triangle appends must not trust stale remap entries.
        self.serial += 1;
        Ok(())
    }

    pub(crate) fn triangle(&mut self, src: &[Vertex], tri: [u32; 3]) {
        self.triangle_of(tri, |i| src[i]);
    }

    /// [`triangle`](Self::triangle) with the source vertices made on demand:
    /// `vertex(i)` is called once per vertex a chunk takes in.
    fn triangle_of(&mut self, tri: [u32; 3], vertex: impl Fn(usize) -> Vertex) {
        if self.cur.vertices.len() + 3 > MAX_CHUNK_VERTICES {
            self.flush();
        }
        self.open_group();
        let tag = self.serial << 16;
        for i in tri {
            let slot = &mut self.remap[i as usize];
            let local = if *slot & !0xffff == tag {
                (*slot & 0xffff) as u16
            } else {
                let local = self.cur.vertices.len() as u16;
                self.cur.vertices.push(vertex(i as usize));
                *slot = tag | u64::from(local);
                local
            };
            self.cur.indices.push(local);
        }
        self.cur.groups.last_mut().expect("open group").count += 3;
    }

    pub(crate) fn finish(mut self) -> Vec<MeshChunk> {
        self.flush();
        self.out
    }
}

/// A float vertex of procedurally built geometry.
#[derive(Debug, Clone, Copy)]
pub struct SoupVertex {
    pub position: Vec3,
    pub normal: Vec3,
    pub color: [u8; 4],
    pub feature: u16,
    pub class: MaterialClass,
}

/// Float triangle soup in world space, for synthesised geometry (circulation,
/// props, fixtures). [`into_chunks`](Self::into_chunks) quantises it into the
/// shared vertex layout.
#[derive(Debug, Clone, Default)]
pub struct TriSoup {
    pub vertices: Vec<SoupVertex>,
    groups: Vec<(Layer, Option<Band>, Vec<[u32; 3]>)>,
    current: usize,
    /// Feature id and band applied to subsequently added geometry.
    pub feature: u16,
}

impl TriSoup {
    pub fn new() -> Self {
        Self { vertices: Vec::new(), groups: Vec::new(), current: 0, feature: NO_FEATURE }
    }

    pub fn is_empty(&self) -> bool {
        self.groups.iter().all(|g| g.2.is_empty())
    }

    pub fn triangle_count(&self) -> usize {
        self.groups.iter().map(|g| g.2.len()).sum()
    }

    /// Every triangle, as indices into [`vertices`](Self::vertices).
    pub fn triangles(&self) -> impl Iterator<Item = [u32; 3]> + '_ {
        self.groups.iter().flat_map(|g| g.2.iter().copied())
    }

    /// Selects the group later triangles go to.
    pub fn set_group(&mut self, layer: Layer, band: Option<Band>) {
        self.current = match self.groups.iter().position(|g| g.0 == layer && g.1 == band) {
            Some(i) => i,
            None => {
                self.groups.push((layer, band, Vec::new()));
                self.groups.len() - 1
            }
        };
    }

    fn tris(&mut self) -> &mut Vec<[u32; 3]> {
        if self.groups.is_empty() {
            self.groups.push((Layer::Opaque, None, Vec::new()));
        }
        &mut self.groups[self.current].2
    }

    fn push(&mut self, position: Vec3, normal: Vec3, color: [u8; 4], class: MaterialClass) -> u32 {
        self.vertices.push(SoupVertex { position, normal, color, feature: self.feature, class });
        (self.vertices.len() - 1) as u32
    }

    /// A flat-shaded triangle, counter-clockwise seen from its front.
    pub fn tri(&mut self, a: Vec3, b: Vec3, c: Vec3, color: [u8; 4], class: MaterialClass) {
        let n = (b - a).cross(c - a).normalize_or(Vec3::UP);
        let i = [self.push(a, n, color, class), self.push(b, n, color, class), self.push(c, n, color, class)];
        self.tris().push(i);
    }

    /// A flat-normal triangle with per-vertex colours (e.g. radial glow falloff).
    pub fn tri_colored(&mut self, pts: [Vec3; 3], colors: [[u8; 4]; 3], class: MaterialClass) {
        let n = (pts[1] - pts[0]).cross(pts[2] - pts[0]).normalize_or(Vec3::UP);
        let i = [self.push(pts[0], n, colors[0], class), self.push(pts[1], n, colors[1], class), self.push(pts[2], n, colors[2], class)];
        self.tris().push(i);
    }

    /// A flat-shaded quad `a → b → c → d`, counter-clockwise seen from its front.
    pub fn quad(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3, color: [u8; 4], class: MaterialClass) {
        let n = (b - a).cross(d - a).normalize_or((c - b).cross(d - b).normalize_or(Vec3::UP));
        let i = [self.push(a, n, color, class), self.push(b, n, color, class), self.push(c, n, color, class), self.push(d, n, color, class)];
        self.tris().extend([[i[0], i[1], i[2]], [i[0], i[2], i[3]]]);
    }

    /// A quad wound so that its front faces `facing`, whatever the handedness
    /// of the frame the corners were built in.
    // Corners (or edge vectors) plus a paint: bundling them would only add ceremony at every call site.
    #[allow(clippy::too_many_arguments)]
    pub fn quad_facing(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3, facing: Vec3, color: [u8; 4], class: MaterialClass) {
        if (b - a).cross(d - a).dot(facing) >= 0.0 {
            self.quad(a, b, c, d, color, class);
        } else {
            self.quad(d, c, b, a, color, class);
        }
    }

    /// Both faces of a quad (thin panels that must not vanish from behind).
    pub fn quad_two_sided(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3, color: [u8; 4], class: MaterialClass) {
        self.quad(a, b, c, d, color, class);
        self.quad(d, c, b, a, color, class);
    }

    /// A closed box spanned by `origin` and three edge vectors (right-handed:
    /// `u × v` points along `w`).
    // Corners (or edge vectors) plus a paint: bundling them would only add ceremony at every call site.
    #[allow(clippy::too_many_arguments)]
    pub fn boxed(&mut self, origin: Vec3, u: Vec3, v: Vec3, w: Vec3, side: [u8; 4], top: [u8; 4], class: MaterialClass) {
        let p = |a: f32, b: f32, c: f32| origin + u * a + v * b + w * c;
        self.quad(p(0.0, 0.0, 1.0), p(1.0, 0.0, 1.0), p(1.0, 1.0, 1.0), p(0.0, 1.0, 1.0), top, class);
        self.quad(p(0.0, 1.0, 0.0), p(1.0, 1.0, 0.0), p(1.0, 0.0, 0.0), p(0.0, 0.0, 0.0), side, class);
        self.quad(p(0.0, 0.0, 0.0), p(1.0, 0.0, 0.0), p(1.0, 0.0, 1.0), p(0.0, 0.0, 1.0), side, class);
        self.quad(p(1.0, 1.0, 0.0), p(0.0, 1.0, 0.0), p(0.0, 1.0, 1.0), p(1.0, 1.0, 1.0), side, class);
        self.quad(p(1.0, 0.0, 0.0), p(1.0, 1.0, 0.0), p(1.0, 1.0, 1.0), p(1.0, 0.0, 1.0), side, class);
        self.quad(p(0.0, 1.0, 0.0), p(0.0, 0.0, 0.0), p(0.0, 0.0, 1.0), p(0.0, 1.0, 1.0), side, class);
    }

    /// An axis-aligned box in world space (`min`/`max` corners), top face in `top`.
    pub fn aabb(&mut self, min: Vec3, max: Vec3, side: [u8; 4], top: [u8; 4], class: MaterialClass) {
        let e = max - min;
        // u = +X, v = -Z (north), w = +Y keeps the box right-handed with `w` up.
        self.boxed(vec3(min.x, min.y, max.z), vec3(e.x, 0.0, 0.0), vec3(0.0, 0.0, -e.z), vec3(0.0, e.y, 0.0), side, top, class);
    }

    /// A vertical prism over a horizontal polygon given in world `(x, z)`.
    /// The ring may wind either way.
    pub fn prism(&mut self, ring_xz: &[[f32; 2]], y0: f32, y1: f32, side: [u8; 4], top: [u8; 4], class: MaterialClass) {
        let n = ring_xz.len();
        if n < 3 {
            return;
        }
        // Signed area in (x, z): positive means clockwise seen from +Y.
        let area: f32 = (0..n).map(|i| ring_xz[i][0] * ring_xz[(i + 1) % n][1] - ring_xz[(i + 1) % n][0] * ring_xz[i][1]).sum();
        let ring: Vec<[f32; 2]> = if area < 0.0 { ring_xz.iter().rev().copied().collect() } else { ring_xz.to_vec() };
        for i in 0..n {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            self.quad(vec3(b[0], y0, b[1]), vec3(a[0], y0, a[1]), vec3(a[0], y1, a[1]), vec3(b[0], y1, b[1]), side, class);
        }
        for [a, b, c] in triangulate(&ring) {
            let p = |i: usize, y: f32| vec3(ring[i][0], y, ring[i][1]);
            self.tri(p(a, y1), p(c, y1), p(b, y1), top, class);
            self.tri(p(a, y0), p(b, y0), p(c, y0), side, class);
        }
    }

    pub fn bounds(&self) -> Aabb {
        let mut b = Aabb::EMPTY;
        self.vertices.iter().for_each(|v| b.grow(v.position));
        b
    }

    /// Quantises into `IDX16` chunks. Groups come out opaque-first, then by band.
    pub fn into_chunks(mut self) -> Vec<MeshChunk> {
        let bounds = self.bounds();
        if bounds.is_empty() {
            return Vec::new();
        }
        let center = bounds.center();
        let e = bounds.extent();
        let half = (e.x.max(e.y).max(e.z) * 0.5).max(1e-3);
        let inv = 1.0 / half;
        let model = Mat4::translation(center) * Mat4::scale(Vec3::splat(half));
        // Quantised as the chunks take them in: no second copy of every vertex.
        let quantized = |i: usize| {
            let v = &self.vertices[i];
            let p = (v.position - center) * inv;
            Vertex {
                position: [quantize_snorm16(p.x), quantize_snorm16(p.y), quantize_snorm16(p.z), 0],
                normal: quantize_normal(v.normal),
                color: v.color,
                feature: [v.feature, v.class as u16],
            }
        };
        knz_core::sort::shell_sort_by(&mut self.groups, |a, b| {
            let key = |g: &(Layer, Option<Band>, Vec<[u32; 3]>)| (g.0, g.1.map_or((f32::NEG_INFINITY, f32::NEG_INFINITY), |b| (b.hi_y, b.lo_y)));
            let (ka, kb) = (key(a), key(b));
            ka.0.cmp(&kb.0).then(ka.1 .0.total_cmp(&kb.1 .0)).then(ka.1 .1.total_cmp(&kb.1 .1))
        });
        let mut chunker = Chunker::new(model);
        chunker.begin_source(self.vertices.len());
        for (layer, band, tris) in std::mem::take(&mut self.groups) {
            chunker.begin_group(layer, band);
            for tri in tris {
                chunker.triangle_of(tri, quantized);
            }
            // Each group's triangles go as soon as they are in chunks.
        }
        chunker.finish()
    }
}

/// Ear-clipping triangulation of a simple polygon. Indices are into `ring`;
/// triangles keep the ring's winding.
pub fn triangulate(ring: &[[f32; 2]]) -> Vec<[usize; 3]> {
    let n = ring.len();
    let mut out = Vec::with_capacity(n.saturating_sub(2));
    if n < 3 {
        return out;
    }
    let cross = |a: [f32; 2], b: [f32; 2], c: [f32; 2]| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    let area: f32 = (0..n).map(|i| ring[i][0] * ring[(i + 1) % n][1] - ring[(i + 1) % n][0] * ring[i][1]).sum();
    let sign = if area < 0.0 { -1.0 } else { 1.0 };
    let mut idx: Vec<usize> = (0..n).collect();
    let mut guard = 0usize;
    while idx.len() > 3 && guard < n * n {
        guard += 1;
        let m = idx.len();
        let mut clipped = false;
        for i in 0..m {
            let (ia, ib, ic) = (idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]);
            let (a, b, c) = (ring[ia], ring[ib], ring[ic]);
            if cross(a, b, c) * sign <= 1e-9 {
                continue;
            }
            let inside = idx.iter().any(|&j| {
                if j == ia || j == ib || j == ic {
                    return false;
                }
                let p = ring[j];
                cross(a, b, p) * sign >= 0.0 && cross(b, c, p) * sign >= 0.0 && cross(c, a, p) * sign >= 0.0
            });
            if !inside {
                out.push([ia, ib, ic]);
                idx.remove(i);
                clipped = true;
                break;
            }
        }
        if !clipped {
            // Degenerate ring (collinear or self-touching): fall back to a fan.
            break;
        }
    }
    for i in 1..idx.len().saturating_sub(1) {
        out.push([idx[0], idx[i], idx[i + 1]]);
    }
    out
}

/// Totals over a set of chunks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MeshStats {
    pub chunks: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub vertex_bytes: usize,
    pub index_bytes: usize,
}

impl MeshStats {
    pub fn of(chunks: &[MeshChunk]) -> Self {
        let mut s = Self::default();
        for c in chunks {
            s.chunks += 1;
            s.vertices += c.vertex_count();
            s.triangles += c.triangle_count();
            s.vertex_bytes += c.vertex_bytes();
            s.index_bytes += c.index_bytes();
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertex_is_twenty_bytes_with_the_locked_offsets() {
        let v = Vertex { position: [1, 2, 3, 0], normal: [4, 5, 6, 0], color: [7, 8, 9, 10], feature: [11, 12] };
        let bytes = Vertex::as_bytes(std::slice::from_ref(&v));
        assert_eq!(bytes.len(), 20);
        assert_eq!(i16::from_le_bytes([bytes[VERTEX_OFFSETS[0]], bytes[VERTEX_OFFSETS[0] + 1]]), 1);
        assert_eq!(bytes[VERTEX_OFFSETS[1]] as i8, 4);
        assert_eq!(bytes[VERTEX_OFFSETS[2]], 7);
        assert_eq!(u16::from_le_bytes([bytes[VERTEX_OFFSETS[3]], bytes[VERTEX_OFFSETS[3] + 1]]), 11);
        assert!(VERTEX_OFFSETS.iter().all(|o| o % 4 == 0));
    }

    #[test]
    fn soup_quantises_within_a_centimetre_over_a_station_sized_span() {
        let mut soup = TriSoup::new();
        soup.aabb(vec3(-150.0, 0.0, -90.0), vec3(150.0, 4.0, 90.0), [200; 4], [255; 4], MaterialClass::Matte);
        let chunks = soup.into_chunks();
        assert_eq!(chunks.len(), 1);
        let chunk = &chunks[0];
        assert_eq!(chunk.triangle_count(), 12);
        let mut bounds = Aabb::EMPTY;
        (0..chunk.vertices.len()).for_each(|i| bounds.grow(chunk.world_position(i)));
        assert!((bounds.min - vec3(-150.0, 0.0, -90.0)).length() < 0.01 && (bounds.max - vec3(150.0, 4.0, 90.0)).length() < 0.01, "{bounds:?}");
        assert!((chunk.bounds.max - bounds.max).length() < 0.01);
    }

    #[test]
    fn chunker_splits_at_the_idx16_limit_and_keeps_every_triangle() {
        // 30,000 disjoint triangles = 90,000 vertices: two chunks.
        let mut soup = TriSoup::new();
        for i in 0..30_000 {
            let x = (i % 300) as f32;
            let z = (i / 300) as f32;
            soup.tri(vec3(x, 0.0, z), vec3(x + 0.5, 0.0, z), vec3(x, 0.0, z + 0.5), [255; 4], MaterialClass::Matte);
        }
        let chunks = soup.into_chunks();
        assert_eq!(chunks.len(), 2);
        assert!(chunks.iter().all(|c| c.vertices.len() <= MAX_CHUNK_VERTICES));
        assert_eq!(chunks.iter().map(MeshChunk::triangle_count).sum::<usize>(), 30_000);
        for c in &chunks {
            assert!(c.indices.iter().all(|&i| (i as usize) < c.vertices.len()));
            assert_eq!(c.groups.iter().map(|g| g.count as usize).sum::<usize>(), c.indices.len());
        }
    }

    #[test]
    fn groups_sort_opaque_first_then_by_band() {
        let mut soup = TriSoup::new();
        let t = |s: &mut TriSoup| s.tri(vec3(0.0, 0.0, 0.0), vec3(1.0, 0.0, 0.0), vec3(0.0, 0.0, 1.0), [255; 4], MaterialClass::Matte);
        soup.set_group(Layer::Glass, None);
        t(&mut soup);
        soup.set_group(Layer::Opaque, Some(Band { lo_y: 0.0, hi_y: 5.0 }));
        t(&mut soup);
        soup.set_group(Layer::Opaque, Some(Band::storey(0.0)));
        t(&mut soup);
        let chunk = &soup.into_chunks()[0];
        let order: Vec<_> = chunk.groups.iter().map(|g| (g.layer, g.band.map(|b| b.hi_y))).collect();
        assert_eq!(order, vec![(Layer::Opaque, Some(0.0)), (Layer::Opaque, Some(5.0)), (Layer::Glass, None)]);
    }

    #[test]
    fn triangulates_a_concave_ring() {
        // An L shape: 6 vertices → 4 triangles covering area 3.
        let ring = [[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [1.0, 1.0], [1.0, 2.0], [0.0, 2.0]];
        let tris = triangulate(&ring);
        assert_eq!(tris.len(), 4);
        let area: f32 = tris
            .iter()
            .map(|t| {
                ((ring[t[1]][0] - ring[t[0]][0]) * (ring[t[2]][1] - ring[t[0]][1]) - (ring[t[1]][1] - ring[t[0]][1]) * (ring[t[2]][0] - ring[t[0]][0])).abs()
                    * 0.5
            })
            .sum();
        assert!((area - 3.0).abs() < 1e-5);
    }

    #[test]
    fn band_visibility_rules() {
        let flight = Band { lo_y: 0.0, hi_y: 5.0 };
        assert!(!flight.visible_in_cutaway(0.0) && flight.visible_in_cutaway(5.0) && flight.visible_in_cutaway(10.0));
        assert!(flight.touches(0.0) && flight.touches(5.0) && !flight.touches(10.0));
        assert!(Band::storey(5.0).visible_in_cutaway(5.0) && !Band::storey(5.0).visible_in_cutaway(0.0));
    }
}
