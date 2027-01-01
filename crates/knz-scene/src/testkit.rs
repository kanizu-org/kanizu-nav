//! Synthetic 3D fixtures.
//!
//! A GLB writer that produces the exporter's layouts (`KHR_mesh_quantization`
//! with separate or 20-byte interleaved views, or plain floats, with
//! `EXT_structural_metadata` feature tables, optionally under
//! `EXT_meshopt_compression`), and a four-storey invented station built with it. Tests, the benchmark's self-test and the reference
//! renders use these instead of binary fixtures, so no real station data ever
//! enters the repository.

use std::collections::HashMap;

use knz_core::testkit::{rfc3339, Fixture, Geo, GraphAuthor, ANCHOR, NOW_MS};
use serde_json::{json, Value};

use crate::math::{vec3, Mat4, Vec3};
use crate::mesh::{MaterialClass, SoupVertex, TriSoup, NO_FEATURE};
use crate::meshopt::encode;
use crate::palette::Palette;
use crate::props::CATALOG_VERSION;

mod world;
pub use world::{synthetic_world, TransitFixture};

/// How vertex data is laid out in the written GLB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlbEncoding {
    /// `SHORT×3` / `BYTE×3` / `UNSIGNED_BYTE×4` / `UNSIGNED_SHORT`, one padded buffer view each.
    Quantized,
    /// The same attributes in one 20-byte interleaved view (v1.2 Layer C).
    Interleaved,
    /// `FLOAT` positions, normals and RGB colours in metres, no dequantisation node.
    Float,
}

/// One mesh node. Geometry is authored in world space (glTF Y-up metres).
#[derive(Debug, Clone, Default)]
pub struct GlbNode {
    /// The node's `extras` (`null` for none).
    pub extras: Value,
    pub soup: TriSoup,
    /// `extras` of mesh-less child nodes: circulation feature `i` ↔ child `i`.
    pub child_extras: Vec<Value>,
}

#[derive(Debug, Clone)]
struct GlbFeature {
    id: String,
    kind: &'static str,
}

/// Builds a GLB the way the exporter does: a Z-up → Y-up root, one
/// dequantising mesh node per [`GlbNode`], one primitive per material.
#[derive(Debug, Clone)]
pub struct GlbAuthor {
    pub encoding: GlbEncoding,
    /// Write `UNSIGNED_INT` indices even when 16 bits would do.
    pub wide_indices: bool,
    /// Compress vertex and index buffer views with `EXT_meshopt_compression` (v1.2 Layer C).
    pub meshopt: bool,
    pub nodes: Vec<GlbNode>,
    features: Vec<GlbFeature>,
}

const MATERIALS: [(MaterialClass, &str); 6] = [
    (MaterialClass::Matte, "matte"),
    (MaterialClass::Paper, "paper"),
    (MaterialClass::Glass, "glass"),
    (MaterialClass::Metal, "metal"),
    (MaterialClass::Ao, "ao"),
    (MaterialClass::Edge, "edge"),
];

struct Buffers {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
    meshopt: bool,
    /// Size of the fallback buffer that compressed views nominally occupy.
    fallback_len: usize,
}

impl Buffers {
    fn view(&mut self, bytes: &[u8], stride: Option<usize>) -> usize {
        self.bin.resize(self.bin.len().next_multiple_of(4), 0);
        let mut view = json!({ "buffer": 0, "byteOffset": self.bin.len(), "byteLength": bytes.len() });
        if let Some(stride) = stride {
            view["byteStride"] = json!(stride);
        }
        self.bin.extend_from_slice(bytes);
        self.views.push(view);
        self.views.len() - 1
    }

    /// A view whose bytes live compressed in the binary chunk; `stream` inflates to `byte_length` bytes.
    fn compressed_view(&mut self, stream: &[u8], byte_length: usize, element: usize, mode: &str, stride: Option<usize>) -> usize {
        let index = self.view(stream, None);
        let packed = std::mem::take(&mut self.views[index]);
        let mut view = json!({
            "buffer": 1,
            "byteOffset": self.fallback_len,
            "byteLength": byte_length,
            "extensions": { "EXT_meshopt_compression": {
                "buffer": 0, "byteOffset": packed["byteOffset"], "byteLength": packed["byteLength"],
                "byteStride": element, "count": byte_length / element, "mode": mode,
            } },
        });
        if let Some(stride) = stride {
            view["byteStride"] = json!(stride);
        }
        self.fallback_len += byte_length.next_multiple_of(4);
        self.views[index] = view;
        index
    }

    /// Vertex data of `element`-byte elements; `stride` is the view's `byteStride`, if it declares one.
    fn vertex_view(&mut self, bytes: &[u8], element: usize, stride: Option<usize>) -> usize {
        if self.meshopt && element % 4 == 0 {
            self.compressed_view(&encode::attributes(bytes, element), bytes.len(), element, "ATTRIBUTES", stride)
        } else {
            self.view(bytes, stride)
        }
    }

    /// A triangle list as `UNSIGNED_SHORT` or `UNSIGNED_INT` indices; returns its accessor.
    fn index_accessor(&mut self, indices: &[u32], wide: bool) -> usize {
        let (size, component) = if wide { (4, 5125) } else { (2, 5123) };
        let view = if self.meshopt {
            self.compressed_view(&encode::triangles(indices), indices.len() * size, size, "TRIANGLES", None)
        } else if wide {
            self.view(&indices.iter().flat_map(|i| i.to_le_bytes()).collect::<Vec<u8>>(), None)
        } else {
            self.view(&indices.iter().flat_map(|i| (*i as u16).to_le_bytes()).collect::<Vec<u8>>(), None)
        };
        self.accessor(view, 0, component, indices.len(), "SCALAR", false)
    }

    fn accessor(&mut self, view: usize, offset: usize, component: u32, count: usize, kind: &str, normalized: bool) -> usize {
        let mut accessor = json!({ "bufferView": view, "byteOffset": offset, "componentType": component, "count": count, "type": kind });
        if normalized {
            accessor["normalized"] = json!(true);
        }
        self.accessors.push(accessor);
        self.accessors.len() - 1
    }
}

/// Wraps a glTF JSON document and its binary chunk in a GLB container.
pub fn glb_container(gltf: &Value, bin: &[u8]) -> Vec<u8> {
    let mut json = serde_json::to_vec(gltf).expect("gltf json");
    json.resize(json.len().next_multiple_of(4), b' ');
    let mut bin = bin.to_vec();
    bin.resize(bin.len().next_multiple_of(4), 0);
    let total = 12 + 8 + json.len() + if bin.is_empty() { 0 } else { 8 + bin.len() };
    let mut glb = Vec::with_capacity(total);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total as u32).to_le_bytes());
    glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"JSON");
    glb.extend_from_slice(&json);
    if !bin.is_empty() {
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(b"BIN\0");
        glb.extend_from_slice(&bin);
    }
    glb
}

fn snorm16(v: f32) -> i16 {
    (v.clamp(-1.0, 1.0) * 32_767.0).round() as i16
}

fn snorm8(v: f32) -> i8 {
    (v.clamp(-1.0, 1.0) * 127.0).round() as i8
}

impl GlbAuthor {
    pub fn new(encoding: GlbEncoding) -> Self {
        Self { encoding, wide_indices: false, meshopt: false, nodes: Vec::new(), features: Vec::new() }
    }

    /// Registers a feature and returns its id (`_FEATURE_ID_0`). `kind` is the
    /// exporter's `kanizuKind` (`unit`, `wall`, `guard`, `flight`, `shaft`, …).
    pub fn feature(&mut self, id: &str, kind: &'static str) -> u16 {
        self.features.push(GlbFeature { id: id.to_owned(), kind });
        (self.features.len() - 1) as u16
    }

    pub fn feature_count(&self) -> usize {
        self.features.len()
    }

    pub fn node(&mut self, extras: Value, soup: TriSoup) -> &mut GlbNode {
        self.nodes.push(GlbNode { extras, soup, child_extras: Vec::new() });
        self.nodes.last_mut().expect("just pushed")
    }

    pub fn build(&self) -> Vec<u8> {
        // World (x, y, z) → the exporter's Z-up frame (east, north, up).
        self.build_in_frame(Mat4::Z_UP_TO_Y_UP, |p| vec3(p.x, -p.z, p.y))
    }

    fn build_in_frame(&self, root: Mat4, local: fn(Vec3) -> Vec3) -> Vec<u8> {
        let mut buffers = Buffers { bin: Vec::new(), views: Vec::new(), accessors: Vec::new(), meshopt: self.meshopt, fallback_len: 0 };
        let mut nodes = vec![json!({ "name": "root", "matrix": root.0, "children": [] })];
        let mut meshes = Vec::new();

        for node in &self.nodes {
            let bounds = node.soup.bounds();
            if bounds.is_empty() {
                continue;
            }
            let center = local(bounds.center());
            let e = bounds.extent();
            let half = (e.x.max(e.y).max(e.z) * 0.5).max(1e-3);
            let quantize = |p: Vec3| {
                let q = (local(p) - center) * (1.0 / half);
                [snorm16(q.x), snorm16(q.y), snorm16(q.z)]
            };

            let mut primitives = Vec::new();
            for (material, (class, _)) in MATERIALS.iter().enumerate() {
                let mut remap: HashMap<u32, u32> = HashMap::new();
                let mut vertices: Vec<SoupVertex> = Vec::new();
                let mut indices: Vec<u32> = Vec::new();
                for tri in node.soup.triangles().filter(|t| node.soup.vertices[t[0] as usize].class == *class) {
                    for i in tri {
                        indices.push(*remap.entry(i).or_insert_with(|| {
                            vertices.push(node.soup.vertices[i as usize]);
                            (vertices.len() - 1) as u32
                        }));
                    }
                }
                if indices.is_empty() {
                    continue;
                }
                let count = vertices.len();
                let mut attributes = serde_json::Map::new();
                match self.encoding {
                    GlbEncoding::Quantized | GlbEncoding::Interleaved => {
                        let record = |v: &SoupVertex| {
                            let n = local(v.normal);
                            let mut bytes = [0u8; 20];
                            for (k, q) in quantize(v.position).into_iter().enumerate() {
                                bytes[k * 2..k * 2 + 2].copy_from_slice(&q.to_le_bytes());
                            }
                            bytes[8..11].copy_from_slice(&[snorm8(n.x) as u8, snorm8(n.y) as u8, snorm8(n.z) as u8]);
                            bytes[12..16].copy_from_slice(&v.color);
                            bytes[16..18].copy_from_slice(&v.feature.to_le_bytes());
                            bytes
                        };
                        let layout = [
                            ("POSITION", 0, 8, 5122, "VEC3", true),
                            ("NORMAL", 8, 4, 5120, "VEC3", true),
                            ("COLOR_0", 12, 4, 5121, "VEC4", true),
                            ("_FEATURE_ID_0", 16, 4, 5123, "SCALAR", false),
                        ];
                        if self.encoding == GlbEncoding::Interleaved {
                            let bytes: Vec<u8> = vertices.iter().flat_map(record).collect();
                            let view = buffers.vertex_view(&bytes, 20, Some(20));
                            for (name, offset, _, component, kind, normalized) in layout {
                                attributes.insert(name.to_owned(), json!(buffers.accessor(view, offset, component, count, kind, normalized)));
                            }
                        } else {
                            for (name, offset, size, component, kind, normalized) in layout {
                                let bytes: Vec<u8> = vertices.iter().flat_map(|v| record(v)[offset..offset + size].to_vec()).collect();
                                let view = buffers.vertex_view(&bytes, size, Some(size));
                                attributes.insert(name.to_owned(), json!(buffers.accessor(view, 0, component, count, kind, normalized)));
                            }
                        }
                    }
                    GlbEncoding::Float => {
                        let floats = |values: Vec<f32>| values.into_iter().flat_map(f32::to_le_bytes).collect::<Vec<u8>>();
                        let position = buffers.vertex_view(&floats(vertices.iter().flat_map(|v| local(v.position).to_array()).collect()), 12, None);
                        let normal = buffers.vertex_view(&floats(vertices.iter().flat_map(|v| local(v.normal).to_array()).collect()), 12, None);
                        let color = buffers.vertex_view(
                            &floats(
                                vertices
                                    .iter()
                                    .flat_map(|v| [f32::from(v.color[0]) / 255.0, f32::from(v.color[1]) / 255.0, f32::from(v.color[2]) / 255.0])
                                    .collect(),
                            ),
                            12,
                            None,
                        );
                        let feature = buffers.view(&vertices.iter().flat_map(|v| v.feature.to_le_bytes()).collect::<Vec<u8>>(), None);
                        attributes.insert("POSITION".to_owned(), json!(buffers.accessor(position, 0, 5126, count, "VEC3", false)));
                        attributes.insert("NORMAL".to_owned(), json!(buffers.accessor(normal, 0, 5126, count, "VEC3", false)));
                        attributes.insert("COLOR_0".to_owned(), json!(buffers.accessor(color, 0, 5126, count, "VEC3", false)));
                        attributes.insert("_FEATURE_ID_0".to_owned(), json!(buffers.accessor(feature, 0, 5123, count, "SCALAR", false)));
                    }
                }
                let index_accessor = buffers.index_accessor(&indices, count > 65_535 || self.wide_indices);
                primitives.push(json!({ "attributes": attributes, "indices": index_accessor, "material": material, "mode": 4 }));
            }
            if primitives.is_empty() {
                continue;
            }
            meshes.push(json!({ "primitives": primitives }));
            let index = nodes.len();
            let children: Vec<usize> = (0..node.child_extras.len()).map(|k| index + 1 + k).collect();
            let mut mesh_node = json!({ "mesh": meshes.len() - 1 });
            if self.encoding != GlbEncoding::Float {
                mesh_node["translation"] = json!(center.to_array());
                mesh_node["scale"] = json!([half, half, half]);
            }
            if !node.extras.is_null() {
                mesh_node["extras"] = node.extras.clone();
            }
            if !children.is_empty() {
                mesh_node["children"] = json!(children);
            }
            nodes.push(mesh_node);
            nodes.extend(node.child_extras.iter().map(|extras| json!({ "extras": extras })));
            nodes[0]["children"].as_array_mut().expect("root children").push(json!(index));
        }

        let mut gltf = json!({
            "asset": { "version": "2.0", "generator": "knz-scene testkit" },
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "materials": MATERIALS.iter().map(|(class, name)| match class {
                MaterialClass::Glass => json!({ "name": name, "alphaMode": "BLEND", "doubleSided": true }),
                MaterialClass::Edge => json!({ "name": name, "extensions": { "KHR_materials_unlit": {} } }),
                _ => json!({ "name": name }),
            }).collect::<Vec<_>>(),
            "extensionsUsed": ["KHR_mesh_quantization", "KHR_materials_unlit", "EXT_mesh_features", "EXT_structural_metadata"],
        });
        let mut required = Vec::new();
        if self.encoding != GlbEncoding::Float {
            required.push("KHR_mesh_quantization");
        }
        if self.meshopt {
            required.push("EXT_meshopt_compression");
            gltf["extensionsUsed"].as_array_mut().expect("extensionsUsed").push(json!("EXT_meshopt_compression"));
        }
        if !required.is_empty() {
            gltf["extensionsRequired"] = json!(required);
        }

        if !self.features.is_empty() {
            // Height range of every feature, in metres above the package datum.
            let mut z_range = vec![(f32::INFINITY, f32::NEG_INFINITY); self.features.len()];
            for v in self.nodes.iter().flat_map(|n| &n.soup.vertices) {
                if let Some(range) = z_range.get_mut(usize::from(v.feature)) {
                    *range = (range.0.min(v.position.y), range.1.max(v.position.y));
                }
            }
            let mut strings = |texts: Vec<&str>| {
                let mut offsets = vec![0u32];
                let mut values = Vec::new();
                for text in texts {
                    values.extend_from_slice(text.as_bytes());
                    offsets.push(values.len() as u32);
                }
                let values = buffers.view(&values, None);
                let offsets = buffers.view(&offsets.iter().flat_map(|o| o.to_le_bytes()).collect::<Vec<u8>>(), None);
                json!({ "values": values, "stringOffsets": offsets, "stringOffsetType": "UINT32" })
            };
            let ids = strings(self.features.iter().map(|f| f.id.as_str()).collect());
            let kinds = strings(self.features.iter().map(|f| f.kind).collect());
            let mut floats = |values: Vec<f32>| json!({ "values": buffers.view(&values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>(), None) });
            let min_z = floats(z_range.iter().map(|r| if r.0.is_finite() { r.0 } else { 0.0 }).collect());
            let max_z = floats(z_range.iter().map(|r| if r.1.is_finite() { r.1 } else { 0.0 }).collect());
            gltf["extensions"] = json!({ "EXT_structural_metadata": {
                "schema": { "classes": { "feature": { "properties": {
                    "kanizuId": { "type": "STRING" }, "kanizuKind": { "type": "STRING" },
                    "minZMeters": { "type": "SCALAR", "componentType": "FLOAT32" }, "maxZMeters": { "type": "SCALAR", "componentType": "FLOAT32" },
                } } } },
                "propertyTables": [{ "class": "feature", "count": self.features.len(), "properties": { "kanizuId": ids, "kanizuKind": kinds, "minZMeters": min_z, "maxZMeters": max_z } }],
            } });
        }
        gltf["nodes"] = json!(nodes);
        gltf["meshes"] = json!(meshes);
        gltf["accessors"] = json!(buffers.accessors);
        gltf["bufferViews"] = json!(buffers.views);
        gltf["buffers"] = json!([{ "byteLength": buffers.bin.len().next_multiple_of(4) }]);
        if self.meshopt {
            // The uncompressed bytes exist only for readers without the extension; a GLB does not carry them.
            let fallback = json!({ "byteLength": buffers.fallback_len, "extensions": { "EXT_meshopt_compression": { "fallback": true } } });
            gltf["buffers"].as_array_mut().expect("buffers").push(fallback);
        }
        glb_container(&gltf, &buffers.bin)
    }
}

// ---------------------------------------------------------------------------
// The synthetic station
// ---------------------------------------------------------------------------

pub const LEVEL_B1: (&str, f64) = ("level-b1f", -6.0);
pub const LEVEL_1F: (&str, f64) = ("level-1f", 0.0);
pub const LEVEL_1F_ANNEX: (&str, f64) = ("level-1f-annex", 0.0);
pub const LEVEL_2F: (&str, f64) = ("level-2f", 6.0);
pub const LEVEL_3F: (&str, f64) = ("level-3f", 11.0);

/// Graph nodes the fixtures' routes run between.
pub mod nodes {
    /// South-west street entrance, 1F.
    pub const ENTRANCE: u64 = 100;
    /// East end of the elevated platform, 3F.
    pub const PLATFORM_3F: u64 = 304;
    /// West end of the underground platform, B1F.
    pub const PLATFORM_B1: u64 = 411;
    /// Food court at the south end of the 2F east wing.
    pub const FOOD_COURT_2F: u64 = 206;
    /// Annex concourse (its own IMDF level on the 1F mesh).
    pub const ANNEX: u64 = 151;
}

/// A unit that exists on 1F, for selection tests.
pub const UNIT_TICKET_OFFICE: &str = "unit-1f-ticket-office";
/// The 1F locker room: the coin-locker POI and its bays stand in it.
pub const UNIT_LOCKERS: &str = "unit-1f-lockers";

#[derive(Debug, Clone, Copy)]
pub struct StationOptions {
    /// `true`: v1.2 with `circulation_spec.json` and `instances.json`.
    /// `false`: v1.1 with a baked `circulation.glb` (one monolithic shaft per elevator).
    pub v1_2: bool,
    pub encoding: GlbEncoding,
    /// Compress every GLB's vertex and index views with `EXT_meshopt_compression`.
    pub meshopt: bool,
    /// Ship `3d/context.glb` (railway tracks attached per floor).
    pub context: bool,
    /// Ship the IMDF a 2D plan is drawn from ([`synthetic_imdf`]).
    pub imdf: bool,
    /// Ship the background maps of a Kanizu `--ground` export:
    /// `3d/context_ground.glb` ([`GROUND_TILES`]) and `context/plan.geojson`
    /// ([`context_plan_geojson`]), with `manifest.context_ground`.
    pub ground: bool,
    /// Ship building name labels: `context/labels.geojson`
    /// ([`context_labels_geojson`]) and its logo ([`LABEL_LOGO_PATH`]).
    pub labels: bool,
    /// A Pacific demo station with a routable six-car platform.
    pub transit: Option<TransitFixture>,
}

impl StationOptions {
    /// v1.2 with all three size layers: parametric circulation, instanced
    /// props, and meshopt-compressed 20-byte interleaved meshes.
    pub fn v1_2() -> Self {
        Self { v1_2: true, encoding: GlbEncoding::Interleaved, meshopt: true, context: true, imdf: true, ground: false, labels: false, transit: None }
    }

    pub fn legacy() -> Self {
        Self { v1_2: false, encoding: GlbEncoding::Quantized, meshopt: false, context: true, imdf: false, ground: false, labels: false, transit: None }
    }

    fn author(&self) -> GlbAuthor {
        GlbAuthor { meshopt: self.meshopt, ..GlbAuthor::new(self.encoding) }
    }
}

/// `[east0, north0, east1, north1]` in metres.
type Rect = [f32; 4];

#[derive(Clone, Copy, PartialEq)]
enum Side {
    North,
    South,
    East,
    West,
}

const WALL_H: f32 = 2.9;
const WALL_T: f32 = 0.28;
const SLAB_T: f32 = 0.4;

/// One storey under construction, authored in `(east, north)` metres.
struct Plan<'a> {
    palette: &'a Palette,
    z: f32,
    author: GlbAuthor,
    soup: TriSoup,
    /// `(rect, colour, feature)`; later zones paint over earlier ones.
    zones: Vec<(Rect, [u8; 4], Option<u16>)>,
    holes: Vec<Rect>,
    wall_feature: u16,
    guard_feature: u16,
}

impl<'a> Plan<'a> {
    fn new(palette: &'a Palette, options: &StationOptions, name: &str, z: f32) -> Self {
        let mut author = options.author();
        let wall_feature = author.feature(&format!("walls-{name}"), "wall");
        let guard_feature = author.feature(&format!("guards-{name}"), "guard");
        Self { palette, z, author, soup: TriSoup::new(), zones: Vec::new(), holes: Vec::new(), wall_feature, guard_feature }
    }

    fn p(&self, east: f32, north: f32, up: f32) -> Vec3 {
        vec3(east, self.z + up, -north)
    }

    /// Paints floor. With `unit`, the area becomes a pickable feature.
    fn zone(&mut self, rect: Rect, color: crate::palette::Srgb, unit: Option<&str>) {
        let feature = unit.map(|id| self.author.feature(id, "unit"));
        self.zones.push((rect, color.vertex(), feature));
    }

    fn hole(&mut self, rect: Rect) {
        self.holes.push(rect);
    }

    /// An axis-aligned box standing on the slab.
    fn block(&mut self, rect: Rect, base: f32, height: f32, side: [u8; 4], top: [u8; 4], class: MaterialClass) {
        let (min, max) = (vec3(rect[0], self.z + base, -rect[3]), vec3(rect[2], self.z + base + height, -rect[1]));
        self.soup.aabb(min, max, side, top, class);
    }

    /// A wall between two points on an axis, with a capped top and hairlines.
    fn wall(&mut self, a: [f32; 2], b: [f32; 2], height: f32) {
        let t = WALL_T * 0.5;
        let rect = [a[0].min(b[0]) - t, a[1].min(b[1]) - t, a[0].max(b[0]) + t, a[1].max(b[1]) + t];
        self.soup.feature = self.wall_feature;
        let (side, cap, line) = (self.palette.wall.vertex(), self.palette.wall_cap.vertex(), self.palette.wall_line.vertex());
        self.block(rect, 0.0, height, side, cap, MaterialClass::Paper);
        // Hairlines along the two long edges of the cap.
        let along_east = (rect[2] - rect[0]) >= (rect[3] - rect[1]);
        let (w, lift) = (0.05, height + 0.006);
        let strips = if along_east {
            [[rect[0], rect[1], rect[2], rect[1] + w], [rect[0], rect[3] - w, rect[2], rect[3]]]
        } else {
            [[rect[0], rect[1], rect[0] + w, rect[3]], [rect[2] - w, rect[1], rect[2], rect[3]]]
        };
        for s in strips {
            let (a, b, c, d) = (self.p(s[0], s[1], lift), self.p(s[2], s[1], lift), self.p(s[2], s[3], lift), self.p(s[0], s[3], lift));
            self.soup.quad(a, b, c, d, line, MaterialClass::Edge);
        }
    }

    /// A glass balustrade with a metal top rail.
    fn glass(&mut self, a: [f32; 2], b: [f32; 2], height: f32) {
        self.soup.feature = self.guard_feature;
        let glass = self.palette.glass.vertex_alpha(110);
        let (p0, p1, p2, p3) = (self.p(a[0], a[1], 0.0), self.p(b[0], b[1], 0.0), self.p(b[0], b[1], height), self.p(a[0], a[1], height));
        self.soup.quad_two_sided(p0, p1, p2, p3, glass, MaterialClass::Glass);
        let t = 0.05;
        let rect = [a[0].min(b[0]) - t, a[1].min(b[1]) - t, a[0].max(b[0]) + t, a[1].max(b[1]) + t];
        let rail = self.palette.rail.vertex();
        self.block(rect, height, 0.07, rail, rail, MaterialClass::Metal);
    }

    /// A low metal fence (paid-zone boundary).
    fn fence(&mut self, a: [f32; 2], b: [f32; 2]) {
        self.soup.feature = self.guard_feature;
        let t = 0.06;
        let rect = [a[0].min(b[0]) - t, a[1].min(b[1]) - t, a[0].max(b[0]) + t, a[1].max(b[1]) + t];
        let rail = self.palette.rail.vertex();
        self.block(rect, 0.0, 1.05, rail, rail, MaterialClass::Metal);
    }

    /// A tenant: tinted floor, three walls and a front with a door gap.
    fn room(&mut self, rect: Rect, color: crate::palette::Srgb, unit: &str, door: Side) {
        self.zone(rect, color, Some(unit));
        let [e0, n0, e1, n1] = rect;
        let gap = 2.6f32;
        for side in [Side::North, Side::South, Side::East, Side::West] {
            let (a, b) = match side {
                Side::North => ([e0, n1], [e1, n1]),
                Side::South => ([e0, n0], [e1, n0]),
                Side::East => ([e1, n0], [e1, n1]),
                Side::West => ([e0, n0], [e0, n1]),
            };
            if side != door {
                self.wall(a, b, WALL_H);
                continue;
            }
            // Split the front around a centred doorway.
            let mid = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
            let dir = [(b[0] - a[0]).signum(), (b[1] - a[1]).signum()];
            let (left, right) = ([mid[0] - dir[0] * gap * 0.5, mid[1] - dir[1] * gap * 0.5], [mid[0] + dir[0] * gap * 0.5, mid[1] + dir[1] * gap * 0.5]);
            self.wall(a, left, WALL_H);
            self.wall(right, b, WALL_H);
        }
    }

    /// Emits the slab (zones minus holes) and returns the finished GLB.
    fn finish(mut self, ordinal: i32) -> Vec<u8> {
        let (zones, holes, z) = (std::mem::take(&mut self.zones), std::mem::take(&mut self.holes), self.z);
        let mut soup = std::mem::take(&mut self.soup);
        let mut xs: Vec<f32> = zones.iter().map(|z| &z.0).chain(&holes).flat_map(|r| [r[0], r[2]]).collect();
        let mut ns: Vec<f32> = zones.iter().map(|z| &z.0).chain(&holes).flat_map(|r| [r[1], r[3]]).collect();
        for v in [&mut xs, &mut ns] {
            v.sort_by(f32::total_cmp);
            v.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
        }
        let inside = |r: &Rect, e: f32, n: f32| e > r[0] && e < r[2] && n > r[1] && n < r[3];
        let cell = |i: usize, j: usize| -> Option<([u8; 4], u16)> {
            let (e, n) = ((xs[i] + xs[i + 1]) * 0.5, (ns[j] + ns[j + 1]) * 0.5);
            if holes.iter().any(|h| inside(h, e, n)) {
                return None;
            }
            let mut found = None;
            for (rect, color, feature) in &zones {
                if inside(rect, e, n) {
                    let (_, previous) = found.unwrap_or((*color, NO_FEATURE));
                    found = Some((*color, feature.unwrap_or(previous)));
                }
            }
            found
        };
        let p = |east: f32, north: f32, up: f32| vec3(east, z + up, -north);
        let side = self.palette.slab_side.vertex();
        let (cols, rows) = (xs.len().saturating_sub(1), ns.len().saturating_sub(1));
        for i in 0..cols {
            for j in 0..rows {
                let Some((color, feature)) = cell(i, j) else { continue };
                let (e0, e1, n0, n1) = (xs[i], xs[i + 1], ns[j], ns[j + 1]);
                soup.feature = feature;
                soup.quad(p(e0, n0, 0.0), p(e1, n0, 0.0), p(e1, n1, 0.0), p(e0, n1, 0.0), color, MaterialClass::Matte);
                soup.feature = NO_FEATURE;
                soup.quad(p(e0, n1, -SLAB_T), p(e1, n1, -SLAB_T), p(e1, n0, -SLAB_T), p(e0, n0, -SLAB_T), side, MaterialClass::Matte);
                let open = |di: i32, dj: i32| {
                    let (ni, nj) = (i as i32 + di, j as i32 + dj);
                    ni < 0 || nj < 0 || ni >= cols as i32 || nj >= rows as i32 || cell(ni as usize, nj as usize).is_none()
                };
                let edges = [
                    (-1, 0, [e0, n0], [e0, n1], vec3(-1.0, 0.0, 0.0)),
                    (1, 0, [e1, n0], [e1, n1], vec3(1.0, 0.0, 0.0)),
                    (0, -1, [e0, n0], [e1, n0], vec3(0.0, 0.0, 1.0)),
                    (0, 1, [e0, n1], [e1, n1], vec3(0.0, 0.0, -1.0)),
                ];
                for (di, dj, a, b, out) in edges {
                    if open(di, dj) {
                        soup.quad_facing(
                            p(a[0], a[1], -SLAB_T),
                            p(b[0], b[1], -SLAB_T),
                            p(b[0], b[1], 0.0),
                            p(a[0], a[1], 0.0),
                            out,
                            side,
                            MaterialClass::Matte,
                        );
                    }
                }
            }
        }
        self.author.node(json!({ "kanizu": { "ordinal": ordinal, "tpM": z } }), soup);
        self.author.build()
    }
}

// Holes the vertical circulation needs in the slab above it.
const HOLE_STAIRS_A: Rect = [-5.0, 13.9, 9.0, 16.5];
const HOLE_ESC_AB: Rect = [-27.0, 17.2, -13.0, 20.4];
const HOLE_STAIRS_B: Rect = [-45.0, 30.7, -35.0, 33.3];
const HOLE_ESC_C: Rect = [13.0, 31.3, 27.0, 32.7];
const HOLE_STAIRS_C: Rect = [-36.0, -1.5, -24.0, 1.5];
const HOLE_ESC_D: Rect = [22.5, -0.8, 37.5, 0.8];
const SHAFT_A: Rect = [50.0, 30.0, 54.0, 34.0];
const SHAFT_B: Rect = [-38.0, 18.0, -34.0, 22.0];

const B1_PAID: [(&str, Rect); 2] = [("unit-b1f-paid", [-42.0, -10.0, 60.0, -2.5]), ("unit-b1f-paid-east", [10.0, -2.5, 60.0, 36.0])];

fn floor_b1(p: &Palette, options: &StationOptions) -> Vec<u8> {
    let mut plan = Plan::new(p, options, "b1f", LEVEL_B1.1 as f32);
    plan.zone([-42.0, -10.0, 60.0, 36.0], p.zone_free, Some("unit-b1f-concourse"));
    if options.transit.is_some() {
        for (id, rect) in B1_PAID {
            plan.zone(rect, p.zone_paid, Some(id));
        }
    }
    plan.zone([-75.0, -24.0, 75.0, -10.0], p.zone_platform, Some("unit-b1f-platform"));
    plan.zone([-75.0, -23.5, 75.0, -23.0], p.tactile, None);
    plan.room([0.0, 25.0, 19.0, 35.8], p.zone_facilities, "unit-b1f-bakery", Side::South);
    plan.room([21.0, 25.0, 40.0, 35.8], p.zone_facilities, "unit-b1f-noodles", Side::South);
    plan.room([-22.0, 26.0, -4.0, 35.8], p.zone_facilities, "unit-b1f-restroom", Side::South);
    plan.wall([-42.0, -10.0], [-42.0, 36.0], WALL_H);
    plan.wall([60.0, -10.0], [60.0, 36.0], WALL_H);
    plan.wall([-42.0, 36.0], [-22.0, 36.0], WALL_H);
    plan.wall([40.0, 36.0], [60.0, 36.0], WALL_H);
    plan.wall([-75.0, -10.0], [-42.0, -10.0], WALL_H);
    plan.wall([60.0, -10.0], [75.0, -10.0], WALL_H);
    plan.finish(-1)
}

fn floor_1f(p: &Palette, options: &StationOptions) -> Vec<u8> {
    let mut plan = Plan::new(p, options, "1f", LEVEL_1F.1 as f32);
    plan.zone([-80.0, -40.0, 60.0, 40.0], p.zone_free, Some("unit-1f-concourse"));
    plan.zone([60.0, -40.0, 80.0, 40.0], p.zone_outdoor, Some("unit-1f-annex"));
    plan.zone([20.0, -22.0, 60.0, 22.0], p.zone_paid, Some("unit-1f-paid-concourse"));
    for hole in [HOLE_STAIRS_C, HOLE_ESC_D, SHAFT_A, SHAFT_B] {
        plan.hole(hole);
    }
    for i in 0..6 {
        let e0 = -78.0 + 20.0 * i as f32;
        plan.room([e0, 30.0, e0 + 19.0, 39.8], p.zone_facilities, &format!("unit-1f-shop-{}", i + 1), Side::South);
    }
    plan.room([-30.0, -39.8, -10.0, -30.0], p.zone_facilities, UNIT_TICKET_OFFICE, Side::North);
    plan.room([-8.0, -39.8, 8.0, -30.0], p.zone_facilities, "unit-1f-restroom", Side::North);
    plan.room([10.0, -39.8, 24.0, -30.0], p.zone_facilities, "unit-1f-lockers", Side::North);
    // Perimeter: glazed west front, entrances on the south side.
    plan.glass([-80.0, -40.0], [-80.0, 30.0], 2.6);
    plan.wall([-80.0, -40.0], [-56.0, -40.0], WALL_H);
    plan.wall([-44.0, -40.0], [-30.0, -40.0], WALL_H);
    plan.wall([24.0, -40.0], [30.0, -40.0], WALL_H);
    plan.wall([40.0, -40.0], [80.0, -40.0], WALL_H);
    plan.wall([80.0, -40.0], [80.0, 40.0], WALL_H);
    plan.wall([44.0, 40.0], [80.0, 40.0], WALL_H);
    // Paid concourse behind the gate line at east = 20.
    plan.fence([20.0, -22.0], [20.0, 1.6]);
    plan.fence([20.0, 14.4], [20.0, 22.0]);
    plan.fence([20.0, -22.0], [60.0, -22.0]);
    plan.fence([20.0, 22.0], [60.0, 22.0]);
    plan.fence([60.0, -22.0], [60.0, 22.0]);
    plan.finish(0)
}

fn floor_2f(p: &Palette, options: &StationOptions) -> Vec<u8> {
    let mut plan = Plan::new(p, options, "2f", LEVEL_2F.1 as f32);
    plan.zone([-60.0, 10.0, 70.0, 40.0], p.zone_free, Some("unit-2f-gallery"));
    plan.zone([30.0, -30.0, 70.0, 10.0], p.zone_free, Some("unit-2f-east-wing"));
    for hole in [HOLE_STAIRS_A, HOLE_ESC_AB, SHAFT_A, SHAFT_B] {
        plan.hole(hole);
    }
    plan.room([-28.0, 34.5, -9.0, 39.8], p.zone_facilities, "unit-2f-books", Side::South);
    plan.room([-7.0, 34.5, 10.0, 39.8], p.zone_facilities, "unit-2f-cafe", Side::South);
    plan.room([30.0, 34.5, 46.0, 39.8], p.zone_facilities, "unit-2f-clinic", Side::South);
    plan.room([56.0, -28.0, 69.8, -14.0], p.zone_facilities, "unit-2f-curry", Side::West);
    plan.room([56.0, -12.0, 69.8, 2.0], p.zone_facilities, "unit-2f-sushi", Side::West);
    plan.wall([70.0, -30.0], [70.0, 40.0], WALL_H);
    plan.wall([46.0, 40.0], [70.0, 40.0], WALL_H);
    plan.wall([-60.0, 40.0], [-28.0, 40.0], WALL_H);
    // Balustrades along the open edges overlooking 1F.
    plan.glass([-60.0, 10.0], [30.0, 10.0], 1.15);
    plan.glass([30.0, -30.0], [30.0, 10.0], 1.15);
    plan.glass([-60.0, 10.0], [-60.0, 40.0], 1.15);
    plan.glass([30.0, -30.0], [70.0, -30.0], 1.15);
    plan.finish(1)
}

fn floor_3f(p: &Palette, options: &StationOptions) -> Vec<u8> {
    let mut plan = Plan::new(p, options, "3f", LEVEL_3F.1 as f32);
    plan.zone([-70.0, 26.0, 70.0, 38.0], p.zone_platform, Some("unit-3f-platform"));
    plan.zone([-70.0, 26.6, 70.0, 27.1], p.tactile, None);
    plan.zone([-70.0, 36.9, 70.0, 37.4], p.tactile, None);
    for hole in [HOLE_STAIRS_B, HOLE_ESC_C, SHAFT_A] {
        plan.hole(hole);
    }
    plan.room([-12.0, 30.0, 2.0, 34.4], p.zone_restricted, "unit-3f-waiting-room", Side::East);
    plan.finish(2)
}

/// A closed GeoJSON ring around `r`, anticlockwise (`hole`: clockwise).
fn geo_ring(geo: &knz_core::testkit::Geo, r: Rect, hole: bool) -> Value {
    let [e0, n0, e1, n1] = r.map(f64::from);
    let mut corners = [[e0, n0], [e1, n0], [e1, n1], [e0, n1], [e0, n0]];
    if hole {
        corners.reverse();
    }
    json!(corners.iter().map(|&[e, n]| geo.lon_lat(e, n)).map(|(lon, lat)| [lon, lat]).collect::<Vec<_>>())
}

/// A rectangle with rectangular holes, or the L-shaped outline `outline` (east, north corners) with them.
fn geo_polygon(geo: &knz_core::testkit::Geo, outline: &[[f32; 2]], holes: &[Rect]) -> Value {
    let mut outer: Vec<[f64; 2]> = outline.iter().map(|&[e, n]| geo.lon_lat(f64::from(e), f64::from(n))).map(|(lon, lat)| [lon, lat]).collect();
    outer.push(outer[0]);
    let mut rings = vec![json!(outer)];
    rings.extend(holes.iter().map(|&h| geo_ring(geo, h, true)));
    json!({ "type": "Polygon", "coordinates": rings })
}

fn corners(r: Rect) -> [[f32; 2]; 4] {
    let [e0, n0, e1, n1] = r;
    [[e0, n0], [e1, n0], [e1, n1], [e0, n1]]
}

fn geo_line(geo: &knz_core::testkit::Geo, points: &[[f32; 2]]) -> Value {
    json!({ "type": "LineString", "coordinates": points.iter().map(|&[e, n]| { let (lon, lat) = geo.lon_lat(f64::from(e), f64::from(n)); [lon, lat] }).collect::<Vec<_>>() })
}

/// The station's IMDF, as the files `imdf/*.geojson` and `imdf/manifest.json`:
/// a level polygon per level (with the stair, escalator and lift openings as
/// holes), the units the floor meshes paint (each concourse with the same
/// holes, the openings filled by stairs, escalator and lift units), ticket
/// gates and machines as fixtures, fences, balustrades and tactile strips as
/// details, and the doors as openings, under one venue.
pub fn synthetic_imdf() -> Vec<(String, Vec<u8>)> {
    station_imdf(Geo::default(), None)
}

const VENUE: Rect = [-82.0, -42.0, 82.0, 42.0];

fn station_imdf(geo: Geo, transit: Option<TransitFixture>) -> Vec<(String, Vec<u8>)> {
    let feature = |kind: &str, id: &str, properties: Value, geometry: Value| json!({ "type": "Feature", "id": id, "feature_type": kind, "geometry": geometry, "properties": properties });
    let collection = |features: Vec<Value>| serde_json::to_vec(&json!({ "type": "FeatureCollection", "features": features })).expect("geojson");
    let (mut levels, mut units, mut fixtures, mut details, mut openings) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());

    let mut level = |level: (&str, f64), ordinal: i32, outline: &[[f32; 2]], holes: &[Rect]| {
        let properties = json!({ "category": "unspecified", "ordinal": ordinal, "outdoor": false, "short_name": { "en": level.0 } });
        levels.push(feature("level", level.0, properties, geo_polygon(&geo, outline, holes)));
    };
    level(LEVEL_B1, -1, &[[-75.0, -24.0], [75.0, -24.0], [75.0, 36.0], [-75.0, 36.0]], &[]);
    let holes_1f = [HOLE_STAIRS_C, HOLE_ESC_D, SHAFT_A, SHAFT_B];
    level(LEVEL_1F, 0, &corners([-80.0, -40.0, 60.0, 40.0]), &holes_1f);
    level(LEVEL_1F_ANNEX, 0, &corners([60.0, -40.0, 80.0, 40.0]), &[]);
    let holes_2f = [HOLE_STAIRS_A, HOLE_ESC_AB, SHAFT_A, SHAFT_B];
    level(LEVEL_2F, 1, &[[-60.0, 10.0], [30.0, 10.0], [30.0, -30.0], [70.0, -30.0], [70.0, 40.0], [-60.0, 40.0]], &holes_2f);
    let holes_3f = [HOLE_STAIRS_B, HOLE_ESC_C, SHAFT_A];
    level(LEVEL_3F, 2, &corners([-70.0, 26.0, 70.0, 38.0]), &holes_3f);

    // A unit, and with `door` an opening across the middle of that side of it.
    let mut unit = |level: (&str, f64), id: &str, category: &str, r: Rect, holes: &[Rect], door: Option<Side>| {
        units.push(feature("unit", id, json!({ "category": category, "level_id": level.0, "name": null }), geo_polygon(&geo, &corners(r), holes)));
        let Some(side) = door else { return };
        let [e0, n0, e1, n1] = r;
        let (a, b) = match side {
            Side::North => ([e0, n1], [e1, n1]),
            Side::South => ([e0, n0], [e1, n0]),
            Side::East => ([e1, n0], [e1, n1]),
            Side::West => ([e0, n0], [e0, n1]),
        };
        let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
        let length = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        let half = [(b[0] - a[0]) / length * 1.3, (b[1] - a[1]) / length * 1.3];
        let line = geo_line(&geo, &[[mid[0] - half[0], mid[1] - half[1]], [mid[0] + half[0], mid[1] + half[1]]]);
        openings.push(feature("opening", &format!("door-{id}"), json!({ "category": "pedestrian", "level_id": level.0 }), line));
    };

    // B1F: concourse, platform, three tenants.
    unit(LEVEL_B1, "unit-b1f-concourse", "walkway", [-42.0, -10.0, 60.0, 36.0], &[], None);
    if transit.is_some() {
        for (id, rect) in B1_PAID {
            unit(LEVEL_B1, id, "walkway_sta", rect, &[], None);
        }
    }
    unit(LEVEL_B1, "unit-b1f-platform", "platform", [-75.0, -24.0, 75.0, -10.0], &[], None);
    unit(LEVEL_B1, "unit-b1f-bakery", "foodservice", [0.0, 25.0, 19.0, 35.8], &[], Some(Side::South));
    unit(LEVEL_B1, "unit-b1f-noodles", "foodservice", [21.0, 25.0, 40.0, 35.8], &[], Some(Side::South));
    unit(LEVEL_B1, "unit-b1f-restroom", "restroom.unisex", [-22.0, 26.0, -4.0, 35.8], &[], Some(Side::South));

    // 1F: the concourse around the openings, the gated concourse, tenants, the annex.
    unit(LEVEL_1F, "unit-1f-concourse", "walkway", [-80.0, -40.0, 60.0, 40.0], &holes_1f, None);
    unit(LEVEL_1F, "unit-1f-paid-concourse", "walkway_sta", [20.0, -22.0, 60.0, 22.0], &[HOLE_ESC_D], None);
    for i in 0..6 {
        let e0 = -78.0 + 20.0 * i as f32;
        unit(LEVEL_1F, &format!("unit-1f-shop-{}", i + 1), "retail", [e0, 30.0, e0 + 19.0, 39.8], &[], Some(Side::South));
    }
    unit(LEVEL_1F, UNIT_TICKET_OFFICE, "tickets", [-30.0, -39.8, -10.0, -30.0], &[], Some(Side::North));
    unit(LEVEL_1F, "unit-1f-restroom", "restroom.female", [-8.0, -39.8, 8.0, -30.0], &[], Some(Side::North));
    unit(LEVEL_1F, "unit-1f-lockers", "room", [10.0, -39.8, 24.0, -30.0], &[], Some(Side::North));
    unit(LEVEL_1F, "unit-1f-stairs-c", "stairs", HOLE_STAIRS_C, &[], None);
    unit(LEVEL_1F, "unit-1f-esc-d", "escalator", HOLE_ESC_D, &[], None);
    unit(LEVEL_1F, "unit-1f-ev-a", "elevator", SHAFT_A, &[], None);
    unit(LEVEL_1F, "unit-1f-ev-b", "elevator", SHAFT_B, &[], None);
    unit(LEVEL_1F_ANNEX, "unit-1f-annex", "walkway", [60.0, -40.0, 80.0, 40.0], &[], None);

    // 2F: the gallery and east wing, tenants, the openings.
    unit(LEVEL_2F, "unit-2f-gallery", "walkway", [-60.0, 10.0, 70.0, 40.0], &holes_2f, None);
    unit(LEVEL_2F, "unit-2f-east-wing", "walkway", [30.0, -30.0, 70.0, 10.0], &[], None);
    unit(LEVEL_2F, "unit-2f-books", "retail", [-28.0, 34.5, -9.0, 39.8], &[], Some(Side::South));
    unit(LEVEL_2F, "unit-2f-cafe", "foodservice", [-7.0, 34.5, 10.0, 39.8], &[], Some(Side::South));
    unit(LEVEL_2F, "unit-2f-clinic", "clinic", [30.0, 34.5, 46.0, 39.8], &[], Some(Side::South));
    unit(LEVEL_2F, "unit-2f-curry", "foodservice", [56.0, -28.0, 69.8, -14.0], &[], Some(Side::West));
    unit(LEVEL_2F, "unit-2f-sushi", "foodservice", [56.0, -12.0, 69.8, 2.0], &[], Some(Side::West));
    unit(LEVEL_2F, "unit-2f-stairs-a", "stairs", HOLE_STAIRS_A, &[], None);
    unit(LEVEL_2F, "unit-2f-esc-ab", "escalator", HOLE_ESC_AB, &[], None);
    unit(LEVEL_2F, "unit-2f-ev-a", "elevator", SHAFT_A, &[], None);
    unit(LEVEL_2F, "unit-2f-ev-b", "elevator", SHAFT_B, &[], None);

    // 3F: the platform around its openings and a waiting room.
    unit(LEVEL_3F, "unit-3f-platform", "platform", [-70.0, 26.0, 70.0, 38.0], &holes_3f, None);
    unit(LEVEL_3F, "unit-3f-waiting-room", "waitingroom", [-12.0, 30.0, 2.0, 34.4], &[], Some(Side::East));
    unit(LEVEL_3F, "unit-3f-stairs-b", "stairs", HOLE_STAIRS_B, &[], None);
    unit(LEVEL_3F, "unit-3f-esc-c", "escalator", HOLE_ESC_C, &[], None);
    unit(LEVEL_3F, "unit-3f-ev-a", "elevator", SHAFT_A, &[], None);

    // 1F fixtures: five gate cabinets on the gate line and two ticket machines.
    let mut fixture = |id: String, category: &str, r: Rect| {
        fixtures.push(feature("fixture", &id, json!({ "category": category, "level_id": LEVEL_1F.0 }), geo_polygon(&geo, &corners(r), &[])));
    };
    for k in 0..5 {
        let n0 = 2.2 + 2.6 * k as f32;
        fixture(format!("fixture-gate-{k}"), "obstruction", [19.6, n0, 20.4, n0 + 1.4]);
    }
    for k in 0..2 {
        let e0 = -28.0 + 4.0 * k as f32;
        fixture(format!("fixture-machine-{k}"), "obstruction", [e0, -29.6, e0 + 2.0, -28.8]);
    }

    let mut detail = |level: (&str, f64), id: &str, points: &[[f32; 2]]| {
        details.push(feature("detail", id, json!({ "level_id": level.0 }), geo_line(&geo, points)));
    };
    detail(LEVEL_B1, "detail-b1f-tactile", &[[-75.0, -23.25], [75.0, -23.25]]);
    detail(LEVEL_1F, "detail-1f-fence-south", &[[20.0, 1.6], [20.0, -22.0], [60.0, -22.0], [60.0, 22.0], [20.0, 22.0], [20.0, 14.4]]);
    detail(LEVEL_2F, "detail-2f-balustrade", &[[-60.0, 40.0], [-60.0, 10.0], [30.0, 10.0], [30.0, -30.0], [70.0, -30.0]]);
    detail(LEVEL_3F, "detail-3f-tactile-south", &[[-70.0, 26.85], [70.0, 26.85]]);
    detail(LEVEL_3F, "detail-3f-tactile-north", &[[-70.0, 37.15], [70.0, 37.15]]);

    for (id, a, b) in [("entrance-sw", [-56.0, -40.0], [-44.0, -40.0]), ("entrance-se", [30.0, -40.0], [40.0, -40.0])] {
        openings.push(feature("opening", id, json!({ "category": "pedestrian", "level_id": LEVEL_1F.0 }), geo_line(&geo, &[a, b])));
    }

    let venue = feature(
        "venue",
        "venue-synthetic",
        json!({ "category": "transitstation", "name": transit.map_or_else(|| json!({"en":"Sample Interchange"}), TransitFixture::name) }),
        geo_polygon(&geo, &corners(VENUE), &[]),
    );
    vec![
        ("imdf/manifest.json".to_owned(), br#"{"version":"1.0.0","language":"en"}"#.to_vec()),
        ("imdf/venue.geojson".to_owned(), collection(vec![venue])),
        ("imdf/level.geojson".to_owned(), collection(levels)),
        ("imdf/unit.geojson".to_owned(), collection(units)),
        ("imdf/fixture.geojson".to_owned(), collection(fixtures)),
        ("imdf/detail.geojson".to_owned(), collection(details)),
        ("imdf/opening.geojson".to_owned(), collection(openings)),
    ]
}

/// A straight ballasted track along the east axis, centred on `north`.
fn track(soup: &mut TriSoup, p: &Palette, east: [f32; 2], north: f32, z: f32, deck: bool) {
    let bed_top = z - 1.1;
    let block = |soup: &mut TriSoup, rect: Rect, base: f32, height: f32, color: crate::palette::Srgb, class: MaterialClass| {
        soup.aabb(vec3(rect[0], base, -rect[3]), vec3(rect[2], base + height, -rect[1]), color.vertex(), color.vertex(), class);
    };
    if deck {
        block(soup, [east[0], north - 2.6, east[1], north + 2.6], bed_top - 0.9, 0.6, p.coping, MaterialClass::Matte);
    }
    block(soup, [east[0], north - 2.3, east[1], north + 2.3], bed_top - 0.3, 0.3, p.ballast, MaterialClass::Matte);
    let mut e = east[0] + 0.6;
    while e < east[1] - 0.4 {
        block(soup, [e, north - 1.25, e + 0.26, north + 1.25], bed_top, 0.1, p.sleeper, MaterialClass::Matte);
        e += 1.3;
    }
    for offset in [-0.72, 0.72] {
        block(soup, [east[0], north + offset - 0.04, east[1], north + offset + 0.04], bed_top + 0.1, 0.16, p.rail_head, MaterialClass::Metal);
    }
}

fn context_glb(p: &Palette, options: &StationOptions) -> Vec<u8> {
    let mut author = options.author();
    let mut below = TriSoup::new();
    track(&mut below, p, [-78.0, 78.0], -26.6, LEVEL_B1.1 as f32, false);
    author.node(json!({ "kanizu": { "floor": -1, "kind": "track" } }), below);
    let mut above = TriSoup::new();
    track(&mut above, p, [-78.0, 78.0], 23.4, LEVEL_3F.1 as f32, true);
    track(&mut above, p, [-78.0, 78.0], 40.6, LEVEL_3F.1 as f32, true);
    author.node(json!({ "kanizu": { "floor": 2, "kind": "track" } }), above);
    author.build()
}

/// World `y` of the background streetscape's surface: just under the 1F slab.
pub const STREET_Y: f32 = -0.08;

/// The streetscape's chunks, `[east0, north0, east1, north1]`: four tiles
/// of 200 m by 150 m that meet under the station.
pub const GROUND_TILES: [Rect; 4] = [[-200.0, -150.0, 0.0, 0.0], [0.0, -150.0, 200.0, 0.0], [-200.0, 0.0, 0.0, 150.0], [0.0, 0.0, 200.0, 150.0]];

/// Height of the neighbouring block that stands in each tile's outer corner.
pub const GROUND_BLOCK_H: f32 = 12.0;

/// `3d/context_ground.glb`: one node per [`GROUND_TILES`] tile, a road sheet
/// with a neighbouring block on it, colours baked as Kanizu bakes them.
fn context_ground_glb(options: &StationOptions) -> Vec<u8> {
    use crate::palette::Srgb;
    let mut author = options.author();
    let (road, green, block) = (Srgb(0xd9dadb), Srgb(0x9fc48f), Srgb(0xdeddd8));
    for (i, [e0, n0, e1, n1]) in GROUND_TILES.into_iter().enumerate() {
        let mut soup = TriSoup::new();
        soup.aabb(
            vec3(e0, STREET_Y - 0.2, -n1),
            vec3(e1, STREET_Y, -n0),
            road.vertex(),
            if i == 3 { green.vertex() } else { road.vertex() },
            MaterialClass::Matte,
        );
        let be = if e0 < 0.0 { e0 + 10.0 } else { e1 - 40.0 };
        let bn = if n0 < 0.0 { n0 + 10.0 } else { n1 - 40.0 };
        soup.aabb(vec3(be, STREET_Y, -(bn + 30.0)), vec3(be + 30.0, STREET_Y + GROUND_BLOCK_H, -bn), block.vertex(), block.vertex(), MaterialClass::Matte);
        author.node(json!({ "kanizu": { "kind": "context_ground", "chunk": format!("ground_{i}") } }), soup);
    }
    author.build()
}

/// `manifest.context_ground` for [`GROUND_TILES`].
fn context_ground_manifest() -> Value {
    let chunks: Vec<Value> = GROUND_TILES
        .iter()
        .enumerate()
        .map(|(i, &[e0, n0, e1, n1])| json!({ "node": format!("ground_{i}"), "min": [e0, STREET_Y - 0.2, -n1], "max": [e1, STREET_Y + GROUND_BLOCK_H, -n0] }))
        .collect();
    json!({ "glb": "3d/context_ground.glb", "slab_mask_excluded": true, "chunk_size_m": 200.0, "chunks": chunks })
}

/// Surfaces of [`context_plan_geojson`] a reader draws.
pub const CONTEXT_PLAN_DRAWN: usize = 16;

/// `context/plan.geojson`: one surface of every Kanizu `OutdoorSurfaceKind`
/// around the station (keyed `surface_kind`, one by its alias `kind`), a
/// plaza with a hole, a green in two parts, a deck one storey up, and the
/// oddities a reader must survive: an unknown kind, a kind that is not a
/// string, a feature without geometry, and a line.
pub fn context_plan_geojson() -> Vec<u8> {
    context_plan_at(Geo::default())
}

fn context_plan_at(geo: Geo) -> Vec<u8> {
    let poly = |r: Rect| geo_polygon(&geo, &corners(r), &[]);
    let surface = |kind: Value, geometry: Value, ordinal: i32| json!({ "type": "Feature", "geometry": geometry, "properties": { "surface_kind": kind, "ordinal": ordinal, "elevation_m": f64::from(ordinal) * 6.0 } });
    let two_greens = json!({ "type": "MultiPolygon", "coordinates": [poly([-190.0, 70.0, -120.0, 140.0])["coordinates"], poly([-100.0, 90.0, -60.0, 140.0])["coordinates"]] });
    let features = vec![
        surface(json!("open_parcel"), poly([-200.0, -150.0, 200.0, 150.0]), 0),
        surface(json!("green"), two_greens, 0),
        surface(json!("water"), poly([120.0, 80.0, 190.0, 140.0]), 0),
        surface(json!("carriageway"), poly([-200.0, -70.0, 200.0, -55.0]), 0),
        surface(json!("intersection"), poly([-110.0, -70.0, -95.0, -55.0]), 0),
        surface(json!("shared_road"), poly([-200.0, 55.0, 200.0, 62.0]), 0),
        surface(json!("island"), poly([-60.0, -64.0, -40.0, -61.0]), 0),
        surface(json!("sidewalk"), poly([-200.0, -55.0, 200.0, -48.0]), 0),
        surface(json!("plaza"), geo_polygon(&geo, &corners([-110.0, -48.0, -84.0, 40.0]), &[[-100.0, -20.0, -92.0, -10.0]]), 0),
        surface(json!("crosswalk"), poly([-30.0, -70.0, -24.0, -55.0]), 0),
        surface(json!("pedestrian_deck"), poly([82.0, -10.0, 120.0, 10.0]), 1),
        surface(json!("subway_hatch"), poly([90.0, -40.0, 96.0, -34.0]), -1),
        surface(json!("rail_corridor"), poly([40.0, 70.0, 70.0, 78.0]), 0),
        json!({ "type": "Feature", "geometry": poly([-180.0, -140.0, -130.0, -90.0]), "properties": { "surface_kind": "neighbor_building", "ordinal": 0, "base_z_m": 0.0, "height_m": 24.0 } }),
        json!({ "type": "Feature", "geometry": poly([130.0, -140.0, 180.0, -90.0]), "properties": { "kind": "neighbor_building", "base_z_m": 1.5, "height_m": 36.0 } }),
        json!({
            "type": "Feature",
            "geometry": geo_polygon(&geo, &corners([88.0, 20.0, 126.0, 52.0]), &[[100.0, 30.0, 114.0, 42.0]]),
            "properties": { "surface_kind": "neighbor_building", "ordinal": 0, "base_z_m": 0.0, "height_m": 28.0 }
        }),
        surface(json!("lava_field"), poly([0.0, 100.0, 20.0, 120.0]), 0),
        surface(json!(7), poly([30.0, 100.0, 50.0, 120.0]), 0),
        surface(json!("green"), Value::Null, 0),
        surface(json!("carriageway"), geo_line(&geo, &[[0.0, -62.0], [10.0, -62.0]]), 0),
    ];
    serde_json::to_vec(&json!({ "type": "FeatureCollection", "features": features })).expect("geojson")
}

/// Where [`StationOptions::labels`] puts the building labels.
pub const CONTEXT_LABELS_PATH: &str = "context/labels.geojson";
/// The one logo of [`context_labels_geojson`], named by content as an exporter names it.
pub const LABEL_LOGO_PATH: &str = "context/logos/0123456789abcdef.svg";
/// A placeholder logo: a rounded square.
pub const LABEL_LOGO_SVG: &[u8] =
    br##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" rx="6" fill="#286"/></svg>"##;

/// `context/labels.geojson`, highest priority first: the station over its
/// own footprint, three labels on the neighbour buildings of
/// [`context_plan_geojson`] (one with a logo, one English only), and a
/// Japanese-only label 3 m from the tallest one, which a collision hides at
/// any overview zoom.
pub fn context_labels_geojson() -> Vec<u8> {
    context_labels_at(Geo::default(), None)
}

fn context_labels_at(geo: Geo, transit: Option<TransitFixture>) -> Vec<u8> {
    let point = |east: f64, north: f64, props: Value| {
        let (lon, lat) = geo.lon_lat(east, north);
        json!({ "type": "Feature", "geometry": { "type": "Point", "coordinates": [lon, lat] }, "properties": props })
    };
    let mut features = vec![
        point(
            0.0,
            0.0,
            json!({ "name_ja": "サンプル総合駅", "name_en": "Sample Interchange", "kind": "station", "source": "station", "priority": 900000.0, "height_m": 18.0, "building_id": "building-main" }),
        ),
        point(
            155.0,
            -115.0,
            json!({ "name_ja": "東タワー", "name_en": "East Tower", "kind": "building", "source": "manual", "priority": 90000.0, "area_m2": 2500.0, "height_m": 36.0, "logo": LABEL_LOGO_PATH, "plateau_ids": ["bldg_synthetic_e"] }),
        ),
        point(
            -155.0,
            -115.0,
            json!({ "name_ja": "西ホール", "name_en": "West Hall", "kind": "building", "source": "plateau", "priority": 60000.0, "area_m2": 2500.0, "height_m": 24.0 }),
        ),
        point(
            107.0,
            36.0,
            json!({ "name_en": "North Annex", "kind": "building", "source": "plateau", "priority": 30000.0, "area_m2": 1216.0, "height_m": 28.0 }),
        ),
        point(158.0, -115.0, json!({ "name_ja": "東別館", "kind": "building", "source": "plateau", "priority": 500.0, "area_m2": 50.0 })),
    ];
    if let Some(station) = transit {
        features[0]["properties"]["name_ja"] = station.name()["ja"].clone();
        features[0]["properties"]["name_en"] = station.name()["en"].clone();
    }
    serde_json::to_vec(&json!({ "type": "FeatureCollection", "features": features })).expect("geojson")
}

/// `context/props.json`: stylized outdoor streetscape props along the synthetic
/// south sidewalk, west plaza, and north-west park (cleanly outside the station core).
pub fn context_props_json() -> Vec<u8> {
    let props = vec![
        json!({ "kind": "street_tree_broadleaf", "pos": [-92.0, -51.0, STREET_Y], "yaw_rad": 0.0, "height_m": 6.0, "radius_m": 2.1, "source": "synthetic" }),
        json!({ "kind": "street_tree_broadleaf", "pos": [-70.0, -51.0, STREET_Y], "yaw_rad": 0.5, "height_m": 6.2, "radius_m": 2.2, "source": "synthetic" }),
        json!({ "kind": "street_tree_conifer", "pos": [-135.0, 88.0, STREET_Y], "yaw_rad": 0.0, "height_m": 7.5, "radius_m": 1.8, "source": "synthetic" }),
        json!({ "kind": "shrub_bed", "pos": [-98.0, -30.0, STREET_Y], "yaw_rad": 0.0, "height_m": 0.9, "radius_m": 1.8, "source": "synthetic" }),
        json!({ "kind": "street_lamp", "pos": [-80.0, -53.0, STREET_Y], "yaw_rad": -1.57, "height_m": 6.0, "radius_m": 0.6, "source": "synthetic" }),
        json!({ "kind": "street_lamp", "pos": [-55.0, -53.0, STREET_Y], "yaw_rad": -1.57, "height_m": 6.0, "radius_m": 0.6, "source": "synthetic" }),
        json!({ "kind": "street_lamp", "pos": [-10.0, -53.0, STREET_Y], "yaw_rad": -1.57, "height_m": 6.0, "radius_m": 0.6, "source": "synthetic" }),
        json!({ "kind": "street_lamp", "pos": [25.0, -53.0, STREET_Y], "yaw_rad": -1.57, "height_m": 6.0, "radius_m": 0.6, "source": "synthetic" }),
        json!({ "kind": "traffic_signal", "pos": [-96.0, -54.0, STREET_Y], "yaw_rad": -1.57, "height_m": 5.0, "radius_m": 0.8, "source": "synthetic" }),
        json!({ "kind": "bus_shelter", "pos": [-35.0, -51.5, STREET_Y], "yaw_rad": -1.57, "height_m": 2.8, "radius_m": 2.2, "source": "synthetic" }),
        json!({ "kind": "statue", "pos": [-96.0, 10.0, STREET_Y], "yaw_rad": 0.0, "height_m": 1.8, "radius_m": 1.0, "source": "synthetic" }),
        json!({ "kind": "bench", "pos": [-94.0, -2.0, STREET_Y], "yaw_rad": 0.0, "height_m": 0.8, "radius_m": 0.9, "source": "synthetic" }),
        json!({ "kind": "bollard", "pos": [-86.0, -48.0, STREET_Y], "yaw_rad": 0.0, "height_m": 0.9, "radius_m": 0.18, "source": "synthetic" }),
        json!({ "kind": "kiosk", "pos": [-98.0, 26.0, STREET_Y], "yaw_rad": 0.0, "height_m": 2.6, "radius_m": 1.5, "source": "synthetic" }),
    ];
    serde_json::to_vec(&json!({ "schema_version": "1.0", "props": props })).expect("context props json")
}

/// `(asset id, bottom ordinal, top ordinal, start east, end east, north, half width, escalator)`.
type Flight = (&'static str, i32, i32, f32, f32, f32, f32, bool);

/// Every flight of the station runs east, rising with it.
const FLIGHTS: [Flight; 7] = [
    ("stairs-a", 0, 1, -5.0, 9.0, 15.2, 1.2, false),
    ("stairs-b", 1, 2, -45.0, -35.0, 32.0, 1.2, false),
    ("stairs-c", -1, 0, -36.0, -24.0, 0.0, 1.4, false),
    ("esc-a", 0, 1, -27.0, -13.0, 18.0, 0.6, true),
    ("esc-b", 0, 1, -27.0, -13.0, 19.6, 0.6, true),
    ("esc-c", 1, 2, 13.0, 27.0, 32.0, 0.6, true),
    ("esc-d", -1, 0, 22.5, 37.5, 0.0, 0.6, true),
];

fn ordinal_z(ordinal: i32) -> f32 {
    [LEVEL_B1.1, LEVEL_1F.1, LEVEL_2F.1, LEVEL_3F.1][(ordinal + 1).clamp(0, 3) as usize] as f32
}

fn ring_of(r: Rect) -> Value {
    json!([[r[0], r[1]], [r[2], r[1]], [r[2], r[3]], [r[0], r[3]]])
}

/// v1.2 `3d/circulation_spec.json`.
pub fn circulation_spec() -> Value {
    let obb = |e0: f32, e1: f32, north: f32, hv: f32| json!({ "center": [(e0 + e1) * 0.5, north], "u": [1.0, 0.0], "v": [0.0, 1.0], "hu": (e1 - e0) * 0.5, "hv": hv });
    let mut stairs = Vec::new();
    let mut escalators = Vec::new();
    for (id, from, to, e0, e1, north, hv, escalator) in FLIGHTS {
        let (z0, z1) = (ordinal_z(from), ordinal_z(to));
        if escalator {
            let direction = match id {
                "esc-b" => "down",
                "esc-d" => "reversible",
                _ => "up",
            };
            escalators.push(json!({ "asset_id": id, "unit_id": format!("unit-{id}"), "from_floor": from, "to_floor": to, "obb": obb(e0, e1, north, hv), "z0": z0, "z1": z1, "direction": direction }));
        } else if id == "stairs-a" {
            // Two runs around a mid landing.
            let mid = (z0 + z1) * 0.5;
            stairs.push(json!({
                "asset_id": id, "unit_id": format!("unit-{id}"), "kind": "straight", "from_floor": from, "to_floor": to,
                "runs": [
                    { "obb": obb(e0, e0 + 6.0, north, hv), "z0": z0, "z1": mid, "steps": 18 },
                    { "obb": obb(e1 - 6.0, e1, north, hv), "z0": mid, "z1": z1, "steps": 18 },
                ],
                "landings": [{ "ring": ring_of([e0 + 6.0, north - hv, e1 - 6.0, north + hv]), "z_m": mid }],
            }));
        } else {
            let steps = ((z1 - z0) / 0.165).round() as u32;
            stairs.push(json!({
                "asset_id": id, "unit_id": format!("unit-{id}"), "kind": "straight", "from_floor": from, "to_floor": to,
                "runs": [{ "obb": obb(e0, e1, north, hv), "z0": z0, "z1": z1, "steps": steps, "has_center_rail": id == "stairs-c" }],
                "landings": [],
            }));
        }
    }
    let stop = |ordinal: i32, door: [f32; 2]| json!({ "floor_ordinal": ordinal, "z_m": ordinal_z(ordinal), "door_sides": [door] });
    json!({
        "schema_version": 1,
        "coordinate_frame": "local_z_up_m",
        "stairs": stairs,
        "escalators": escalators,
        "elevators": [
            { "asset_id": "ev-a", "unit_id": "unit-ev-a", "footprint_ring": ring_of(SHAFT_A), "z_min": LEVEL_B1.1, "z_max": LEVEL_3F.1 + 2.7,
              "stops": [stop(-1, [-1.0, 0.0]), stop(0, [-1.0, 0.0]), stop(1, [-1.0, 0.0]), stop(2, [-1.0, 0.0])] },
            { "asset_id": "ev-b", "unit_id": "unit-ev-b", "footprint_ring": ring_of(SHAFT_B), "z_min": LEVEL_B1.1, "z_max": LEVEL_2F.1 + 2.7,
              "stops": [stop(-1, [1.0, 0.0]), stop(0, [1.0, 0.0]), stop(1, [1.0, 0.0])] },
        ],
        "ramps": [
            { "asset_id": "ramp-a", "from_floor": 0, "to_floor": 0, "obb": { "center": [-50.0, -44.0], "u": [0.0, 1.0], "v": [-1.0, 0.0], "hu": 4.0, "hv": 1.8 }, "z0": -0.8, "z1": 0.0 },
        ],
    })
}

/// Legacy baked `3d/circulation.glb`: one mesh, feature `i` ↔ child node `i`,
/// each elevator a single shaft running the full height of the building.
fn circulation_glb(p: &Palette, options: &StationOptions) -> Vec<u8> {
    let mut author = options.author();
    let mut soup = TriSoup::new();
    let mut children = Vec::new();
    for (id, from, to, e0, e1, north, hv, escalator) in FLIGHTS {
        soup.feature = author.feature(id, "flight");
        let (z0, z1) = (ordinal_z(from), ordinal_z(to));
        let (side, top) = if escalator { (p.escalator_side.vertex(), p.escalator_tread.vertex()) } else { (p.stair_side.vertex(), p.stair.vertex()) };
        soup.boxed(
            vec3(e0, z0 - 0.35, -(north - hv)),
            vec3(e1 - e0, z1 - z0, 0.0),
            vec3(0.0, 0.0, -2.0 * hv),
            vec3(0.0, 0.35, 0.0),
            side,
            top,
            MaterialClass::Matte,
        );
        children.push(json!({ "kanizu": { "kind": if escalator { "escalator" } else { "stairs" }, "fromOrdinal": from, "toOrdinal": to } }));
    }
    for (id, rect, served) in [("ev-a", SHAFT_A, vec![-1, 0, 1, 2]), ("ev-b", SHAFT_B, vec![-1, 0, 1])] {
        soup.feature = author.feature(id, "shaft");
        let top = ordinal_z(*served.last().expect("stops")) + 2.7;
        let ring = [[rect[0], -rect[1]], [rect[2], -rect[1]], [rect[2], -rect[3]], [rect[0], -rect[3]]];
        soup.prism(&ring, LEVEL_B1.1 as f32, top, p.shaft.vertex(), p.shaft_cap_base.vertex(), MaterialClass::Paper);
        children.push(json!({ "kanizu": { "kind": "elevator", "servedOrdinals": served } }));
    }
    author.node(Value::Null, soup).child_extras = children;
    author.build()
}

/// v1.2 `3d/instances.json` (`gltf_y_up_m`).
pub fn prop_instances() -> Value {
    station_props(false)
}

fn station_props(transit: bool) -> Value {
    let mut instances: Vec<Value> = Vec::new();
    let mut put = |catalog: &str, level: (&str, f64), ordinal: i32, east: f32, north: f32, yaw: f32| {
        instances.push(json!({ "catalog_id": catalog, "floor_ordinal": ordinal, "level_id": level.0, "position": [east, level.1, -north], "yaw_rad": yaw }));
    };
    let quarter = std::f32::consts::FRAC_PI_2;
    // Gate line at east = 20.
    for i in 0..7 {
        let north = 2.2 + 1.9 * i as f32;
        put("ticket_gate_cabinet", LEVEL_1F, 0, 20.0, north, 0.0);
        if i < 6 {
            put("ticket_gate_flapper_pair", LEVEL_1F, 0, 20.0, north + 0.95, 0.0);
        }
    }
    if transit {
        for east in [-40.0, -38.0] {
            put("ticket_gate_cabinet", LEVEL_B1, -1, east, -2.5, quarter);
        }
        put("ticket_gate_flapper_pair", LEVEL_B1, -1, -39.0, -2.5, quarter);
    }
    for i in 0..5 {
        put("ticket_machine", LEVEL_1F, 0, -27.0 + 1.4 * i as f32, -29.2, quarter);
    }
    put("fare_adjuster", LEVEL_1F, 0, 23.5, 17.0, quarter * 2.0);
    put("fare_adjuster", LEVEL_1F, 0, 23.5, 18.2, quarter * 2.0);
    put("coin_locker_bay_l", LEVEL_1F, 0, 12.5, -38.9, quarter);
    put("coin_locker_bay_m", LEVEL_1F, 0, 16.0, -38.9, quarter);
    put("coin_locker_bay_s", LEVEL_1F, 0, 18.6, -38.9, quarter);
    put("coin_locker_kiosk", LEVEL_1F, 0, 21.5, -38.9, quarter);
    for k in 0..9 {
        let east = -64.0 + 16.0 * k as f32;
        put("column_round", LEVEL_1F, 0, east, -16.0, 0.0);
        put("column_round", LEVEL_1F, 0, east, 25.0, 0.0);
    }
    for k in 0..7 {
        put("column_square", LEVEL_B1, -1, -60.0 + 20.0 * k as f32, -15.5, 0.0);
    }
    for k in 0..30 {
        put("psd_module_5m", LEVEL_B1, -1, -72.5 + 5.0 * k as f32, -23.8, 0.0);
    }
    for k in 0..6 {
        let east = -58.0 + 22.0 * k as f32;
        put("bench", LEVEL_3F, 2, east, 35.4, -quarter);
        put("bench", LEVEL_B1, -1, east, -12.2, quarter);
    }
    for (level, ordinal, east, north) in
        [(LEVEL_1F, 0, -44.0, 8.0), (LEVEL_1F, 0, 6.0, 8.0), (LEVEL_2F, 1, 0.0, 24.0), (LEVEL_B1, -1, 10.0, -5.0), (LEVEL_3F, 2, 40.0, 30.5)]
    {
        put("signboard_hanging", level, ordinal, east, north, 0.0);
    }
    let mut train = |catalog: &str, level: (&str, f64), ordinal: i32, north: f32, first_east: f32, cars: usize| {
        for car in 0..cars {
            let east = first_east + 20.6 * car as f32;
            instances.push(json!({ "catalog_id": catalog, "floor_ordinal": ordinal, "level_id": level.0, "position": [east, level.1 - 1.0, -north], "yaw_rad": 0.0, "variant": "synthetic" }));
        }
    };
    if !transit {
        train("train_car_commuter", LEVEL_B1, -1, -26.6, -51.5, 6);
    }
    train("train_car_express", LEVEL_3F, 2, 40.6, -30.0, 4);
    train("train_car_commuter", LEVEL_3F, 2, 23.4, -62.0, 3);
    // The bank and its kiosk belong to the locker room.
    for instance in instances.iter_mut().filter(|i| i["catalog_id"].as_str().is_some_and(|c| c.starts_with("coin_locker_"))) {
        instance["unit_id"] = json!(UNIT_LOCKERS);
    }
    json!({ "schema_version": 1, "asset_catalog_version": CATALOG_VERSION, "coordinate_frame": "gltf_y_up_m", "instances": instances })
}

/// A four-storey invented interchange: an underground platform (B1F), a
/// gated concourse (1F, shared by an annex level), a shopping gallery (2F)
/// and an elevated platform (3F), joined by three stairs, four escalators and
/// two elevators (one stopping at every floor).
pub fn synthetic_station(options: &StationOptions) -> Fixture {
    let palette = Palette::STA_NAVI;
    let p = &palette;
    let mut g = GraphAuthor::new();
    let transit = options.transit.is_some();
    if let Some(station) = options.transit {
        g.geo = station.geo();
    }
    let wide = json!({ "width_m": 3.0, "indoor": true });
    for (id, east, north, level, kind) in [
        (100, -50.0, -38.0, LEVEL_1F, "entrance"),
        (101, -50.0, 8.0, LEVEL_1F, "walk"),
        (102, -30.0, 8.0, LEVEL_1F, "walk"),
        (107, -18.0, 8.0, LEVEL_1F, "walk"),
        (103, -7.0, 8.0, LEVEL_1F, "walk"),
        (104, 16.0, 8.0, LEVEL_1F, "walk"),
        (105, 24.0, 8.0, LEVEL_1F, "walk"),
        (106, 44.0, 8.0, LEVEL_1F, "walk"),
        (120, -29.0, 18.0, LEVEL_1F, "landing"),
        (121, -7.0, 15.2, LEVEL_1F, "landing"),
        (122, -22.0, 0.0, LEVEL_1F, "landing"),
        (123, 40.0, 0.0, LEVEL_1F, "landing"),
        (124, 48.0, 32.0, LEVEL_1F, "elevator"),
        (125, -32.0, 20.0, LEVEL_1F, "elevator"),
        (152, -7.0, -26.0, LEVEL_1F, "walk"),
        (150, 70.0, -26.0, LEVEL_1F_ANNEX, "walk"),
        (151, 70.0, 8.0, LEVEL_1F_ANNEX, "walk"),
        (200, -47.0, 24.0, LEVEL_2F, "walk"),
        (201, -32.0, 24.0, LEVEL_2F, "walk"),
        (202, -10.0, 24.0, LEVEL_2F, "walk"),
        (203, 11.0, 24.0, LEVEL_2F, "walk"),
        (204, 48.0, 24.0, LEVEL_2F, "walk"),
        (205, 50.0, 0.0, LEVEL_2F, "walk"),
        (206, 50.0, -20.0, LEVEL_2F, "walk"),
        (220, -10.0, 18.0, LEVEL_2F, "landing"),
        (221, 11.0, 15.2, LEVEL_2F, "landing"),
        (222, -47.0, 32.0, LEVEL_2F, "landing"),
        (223, 11.0, 32.0, LEVEL_2F, "landing"),
        (224, 48.0, 32.0, LEVEL_2F, "elevator"),
        (225, -32.0, 20.0, LEVEL_2F, "elevator"),
        (300, -60.0, 28.6, LEVEL_3F, "platform"),
        (301, -33.0, 28.6, LEVEL_3F, "walk"),
        (302, 29.0, 28.6, LEVEL_3F, "walk"),
        (303, 48.0, 28.6, LEVEL_3F, "walk"),
        (304, 62.0, 28.6, LEVEL_3F, "platform"),
        (320, -33.0, 32.0, LEVEL_3F, "landing"),
        (321, 29.0, 32.0, LEVEL_3F, "landing"),
        (322, 48.0, 32.0, LEVEL_3F, "elevator"),
        (400, -39.0, -5.0, LEVEL_B1, "walk"),
        (401, 0.0, -5.0, LEVEL_B1, "walk"),
        (402, 20.0, -5.0, LEVEL_B1, "walk"),
        (403, 48.0, -5.0, LEVEL_B1, "walk"),
        (404, -39.0, 10.0, LEVEL_B1, "walk"),
        (410, 0.0, -17.0, LEVEL_B1, "platform"),
        (411, -50.0, -17.0, LEVEL_B1, "platform"),
        (412, 50.0, -17.0, LEVEL_B1, "platform"),
        (420, -39.0, 0.0, LEVEL_B1, "landing"),
        (421, 20.0, 0.0, LEVEL_B1, "landing"),
        (422, 48.0, 32.0, LEVEL_B1, "elevator"),
        (423, -32.0, 20.0, LEVEL_B1, "elevator"),
    ] {
        g.node(id, east, north, level, kind);
    }
    let walks = [
        (100, 101),
        (101, 102),
        (102, 107),
        (107, 103),
        (103, 104),
        (105, 106),
        (102, 120),
        (103, 121),
        (107, 122),
        (106, 123),
        (106, 124),
        (102, 125),
        (103, 152),
        (152, 150),
        (150, 151),
        (200, 201),
        (201, 202),
        (202, 203),
        (203, 204),
        (204, 205),
        (205, 206),
        (202, 220),
        (203, 221),
        (200, 222),
        (203, 223),
        (204, 224),
        (201, 225),
        (300, 301),
        (301, 302),
        (302, 303),
        (303, 304),
        (301, 320),
        (302, 321),
        (303, 322),
        (400, 401),
        (401, 402),
        (402, 403),
        (400, 420),
        (420, 404),
        (404, 423),
        (402, 421),
        (403, 422),
    ];
    for (a, b) in walks {
        g.edge(a, b, wide.clone());
    }
    if transit {
        world::platform(&mut g, &wide);
    } else {
        for (a, b) in [(401, 410), (410, 411), (410, 412)] {
            g.edge(a, b, wide.clone());
        }
    }
    g.edge(104, 105, json!({ "fare_gate": true, "asset_id": "gate-main", "width_m": 0.9, "name": { "ja": "中央改札", "en": "the Main Gate" } }));
    let flight = |id: &str, escalator: bool, via: Value| {
        let mut extra = json!({ "connector": if escalator { "escalator" } else { "stairs" }, "step_free": false, "asset_id": id, "unit_id": format!("unit-{id}"), "via_m": via });
        if escalator {
            extra["one_way"] = json!(true);
        }
        extra
    };
    g.edge(120, 220, flight("esc-a", true, json!([[-27.0, 18.0, 0.0], [-13.0, 18.0, 6.0]])));
    g.edge(121, 221, flight("stairs-a", false, json!([[-5.0, 15.2, 0.0], [1.0, 15.2, 3.0], [3.0, 15.2, 3.0], [9.0, 15.2, 6.0]])));
    g.edge(222, 320, flight("stairs-b", false, json!([[-45.0, 32.0, 6.0], [-35.0, 32.0, 11.0]])));
    g.edge(223, 321, flight("esc-c", true, json!([[13.0, 32.0, 6.0], [27.0, 32.0, 11.0]])));
    g.edge(420, 122, flight("stairs-c", false, json!([[-36.0, 0.0, -6.0], [-24.0, 0.0, 0.0]])));
    g.edge(421, 123, flight("esc-d", true, json!([[22.5, 0.0, -6.0], [37.5, 0.0, 0.0]])));
    let cab = |asset: &str| json!({ "connector": "elevator", "asset_id": asset, "unit_id": format!("unit-{asset}"), "width_m": 0.9 });
    for (a, b) in [(422, 124), (124, 224), (224, 322), (422, 224), (124, 322), (422, 322)] {
        // Separate the paid B1–1F lift from the public 2F–3F lift. Through
        // rides to the gallery would let passengers bypass both fare gates.
        if !transit || matches!((a, b), (422, 124) | (224, 322)) {
            g.edge(a, b, cab("ev-a"));
        }
    }
    for (a, b) in [(423, 125), (125, 225), (423, 225)] {
        g.edge(a, b, cab("ev-b"));
    }

    if transit {
        world::fare_zone(&mut g);
    }

    let l10n = |ja: &str, en: &str| json!({ "ja": ja, "en": en });
    let mut pois = vec![
        g.poi("poi-entrance-sw", l10n("南西口", "South-West Entrance"), "exit", LEVEL_1F, (-50.0, -38.0), 100),
        g.poi("poi-ticket-office", l10n("きっぷうりば", "Ticket Office"), "ticketing", LEVEL_1F, (-20.0, -34.0), 152),
        g.poi("poi-restroom-1f", l10n("お手洗い", "Restrooms"), "restroom", LEVEL_1F, (0.0, -34.0), 152),
        g.poi("poi-lockers", l10n("コインロッカー", "Coin Lockers"), "coinlocker", LEVEL_1F, (17.0, -34.0), 152),
        g.poi("poi-gate", l10n("中央改札", "Main Gate"), "faregate", LEVEL_1F, (20.0, 8.0), 104),
        g.poi("poi-info", l10n("案内所", "Information"), "information", LEVEL_1F, (-40.0, 4.0), 101),
        g.poi("poi-ev-a", l10n("エレベーター", "Elevator"), "elevator", LEVEL_1F, (48.0, 32.0), 124),
        g.poi("poi-esc-a", l10n("エスカレーター", "Escalator"), "escalator", LEVEL_1F, (-29.0, 18.0), 120),
        g.poi("poi-flowers", l10n("はなや", "Hanaya Flowers"), "room", LEVEL_1F, (-68.0, 35.0), 101),
        g.poi("poi-kiosk", l10n("売店", "Kiosk"), "room", LEVEL_1F, (-48.0, 35.0), 101),
        g.poi("poi-annex", l10n("別館", "Annex Hall"), "room", LEVEL_1F_ANNEX, (70.0, 8.0), 151),
        g.poi("poi-books", l10n("ほんや", "Honya Books"), "room", LEVEL_2F, (-18.0, 37.0), 202),
        g.poi("poi-cafe", l10n("カフェ そら", "Cafe Sora"), "room", LEVEL_2F, (1.0, 37.0), 203),
        g.poi("poi-clinic", l10n("クリニック", "Clinic"), "firstaid", LEVEL_2F, (38.0, 37.0), 204),
        g.poi("poi-curry", l10n("カレー", "Curry House"), "room", LEVEL_2F, (63.0, -21.0), 206),
        g.poi("poi-sushi", l10n("すし", "Sushi Bar"), "room", LEVEL_2F, (63.0, -5.0), 205),
        g.poi("poi-platform-3", l10n("３番線", "Platform 3"), "platform", LEVEL_3F, (62.0, 28.6), 304),
        g.poi("poi-platform-4", l10n("４番線", "Platform 4"), "platform", LEVEL_3F, (-60.0, 28.6), 300),
        g.poi("poi-waiting", l10n("待合室", "Waiting Room"), "information", LEVEL_3F, (-5.0, 32.0), 301),
        g.poi("poi-platform-1", l10n("１番線", "Platform 1"), "platform", LEVEL_B1, (-50.0, -17.0), 411),
        g.poi("poi-bakery", l10n("ぱんや", "Panya Bakery"), "room", LEVEL_B1, (9.5, 30.0), 401),
        g.poi("poi-noodles", l10n("めんや", "Menya Noodles"), "room", LEVEL_B1, (30.5, 30.0), 402),
        g.poi("poi-restroom-b1", l10n("お手洗い", "Restrooms"), "restroom", LEVEL_B1, (-13.0, 31.0), 404),
    ];
    if transit {
        pois.push(g.poi("poi-ev-b", l10n("西エレベーター", "West Elevator"), "elevator", LEVEL_1F, (-32.0, 20.0), 125));
        pois.push(g.poi("poi-gate-west", l10n("西改札", "West Gate"), "faregate", LEVEL_B1, (-39.0, -2.5), 420));
    }
    // The ticket office is a tenant: its POI names the room it sits in. The
    // others are point POIs, with no polygon of their own.
    pois[1]["unit_id"] = json!(UNIT_TICKET_OFFICE);
    pois[3]["unit_id"] = json!(UNIT_LOCKERS);

    let floor = |level: (&str, f64), ordinal: i32, short: &str, glb: &str| json!({ "level_id": level.0, "ordinal": ordinal, "short_name": short, "name": { "ja": short, "en": short }, "z_m": level.1, "glb_path": glb });
    let mut floors = vec![
        floor(LEVEL_3F, 2, "3F", "3d/floors/3f.glb"),
        floor(LEVEL_2F, 1, "2F", "3d/floors/2f.glb"),
        floor(LEVEL_1F, 0, "1F", "3d/floors/1f.glb"),
        // The annex is its own IMDF level but shares the main building's 1F mesh.
        floor(LEVEL_1F_ANNEX, 0, "1F", "3d/floors/1f.glb"),
        floor(LEVEL_B1, -1, "B1F", "3d/floors/b1f.glb"),
    ];
    floors[2]["display_order"] = json!(0);
    floors[3]["display_order"] = json!(1);

    let mut entries = json!({ "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" });
    let mut blobs = vec![
        ("3d/floors/b1f.glb".to_owned(), floor_b1(p, options)),
        ("3d/floors/1f.glb".to_owned(), floor_1f(p, options)),
        ("3d/floors/2f.glb".to_owned(), floor_2f(p, options)),
        ("3d/floors/3f.glb".to_owned(), floor_3f(p, options)),
    ];
    let mut texts = Vec::new();
    if options.context {
        entries["context_glb"] = json!("3d/context.glb");
        blobs.push(("3d/context.glb".to_owned(), context_glb(p, options)));
    }
    if options.imdf {
        entries["imdf_manifest"] = json!("imdf/manifest.json");
        texts.extend(station_imdf(g.geo, options.transit));
    }
    if options.ground {
        entries["context_ground_glb"] = json!("3d/context_ground.glb");
        entries["context_plan_geojson"] = json!("context/plan.geojson");
        entries["context_props"] = json!("context/props.json");
        blobs.push(("3d/context_ground.glb".to_owned(), context_ground_glb(options)));
        texts.push(("context/plan.geojson".to_owned(), context_plan_at(g.geo)));
        texts.push(("context/props.json".to_owned(), context_props_json()));
    }
    if options.labels {
        entries["context_labels"] = json!(CONTEXT_LABELS_PATH);
        texts.push((CONTEXT_LABELS_PATH.to_owned(), context_labels_at(g.geo, options.transit)));
        texts.push((LABEL_LOGO_PATH.to_owned(), LABEL_LOGO_SVG.to_vec()));
    }
    let schema_version = if options.v1_2 { "1.2" } else { "1.1" };
    let mut manifest = json!({
        "schema_version": schema_version,
        "station_id": "synthetic-interchange",
        "name": { "ja": "サンプル総合駅", "en": "Sample Interchange" },
        "generated_at": rfc3339(NOW_MS - 86_400_000),
        "generator": { "tool": "kanizu", "version": "0.0.0-testkit" },
        "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
        "frame": "station-local-tp",
        "vertical_datum": "TP",
        "floors": floors,
        "credits": ["Synthetic fixture generated by knz-scene testkit"],
    });
    if let Some(station) = options.transit {
        let (lon, lat) = g.geo.lon_lat(0.0, 0.0);
        manifest["station_id"] = json!(station.id());
        manifest["name"] = station.name();
        manifest["anchor"] = json!({"lon":lon, "lat":lat, "elev_m":0.0});
    }
    if options.v1_2 {
        entries["circulation_spec"] = json!("3d/circulation_spec.json");
        entries["prop_instances"] = json!("3d/instances.json");
        manifest["asset_catalog_version"] = json!(CATALOG_VERSION);
        texts.push(("3d/circulation_spec.json".to_owned(), serde_json::to_vec(&circulation_spec()).expect("spec json")));
        texts.push(("3d/instances.json".to_owned(), serde_json::to_vec(&station_props(transit)).expect("instances json")));
    } else {
        entries["circulation_glb"] = json!("3d/circulation.glb");
        blobs.push(("3d/circulation.glb".to_owned(), circulation_glb(p, options)));
    }
    manifest["entries"] = entries;
    if options.ground {
        manifest["context_ground"] = context_ground_manifest();
    }

    Fixture {
        manifest,
        graph: g.graph(schema_version),
        pois: json!({ "schema_version": schema_version, "pois": pois }),
        blobs,
        texts,
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    }
}

/// Opens [`synthetic_station`] as a loaded package.
pub fn open_station(options: &StationOptions) -> std::sync::Arc<knz_core::LoadedPackage> {
    let bytes = synthetic_station(options).build();
    std::sync::Arc::new(knz_core::LoadedPackage::from_vec(bytes, &knz_core::OpenOptions::default()).expect("synthetic station opens"))
}

/// Plans a walking route between two graph node ids of a fixture.
pub fn plan_route(pkg: &std::sync::Arc<knz_core::LoadedPackage>, from: u64, to: u64) -> crate::route::RoutePath {
    let graph = pkg.graph();
    let (from, to) = (graph.node_index(from as u32).expect("from node"), graph.node_index(to as u32).expect("to node"));
    let mut session = knz_core::NavSession::new(pkg.clone());
    let outcome = session.route(&knz_core::RouteRequest::new(from, to, knz_core::Profile::Shortest), NOW_MS).expect("route request");
    crate::route::RoutePath::from_route(outcome.route().expect("a route exists"), pkg)
}
