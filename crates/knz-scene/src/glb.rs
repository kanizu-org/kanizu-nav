//! GLB → [`MeshChunk`] decoder.
//!
//! Reads accessors straight out of the package's `STORE` slice (the `mmap`
//! for native packages) and writes the shared 20-byte vertex once; nothing is
//! staged in an intermediate scene graph. Covers what `.knznav` v1.0 – v1.2
//! floors, context and circulation use:
//!
//! - `EXT_meshopt_compression` (v1.2 Layer C): compressed buffer views are
//!   inflated once by [`crate::meshopt`] and read like any other view.
//! - `KHR_mesh_quantization`: `SHORT × 3` positions, `BYTE × 3` normals,
//!   `UNSIGNED_BYTE × 4` colours, `UNSIGNED_SHORT` feature ids — separate
//!   buffer views or one 20-byte interleaved view — plus plain `FLOAT` data.
//! - `IDX16` / `IDX32` / unindexed primitives, re-chunked to `IDX16`.
//! - Node hierarchies with `matrix` or TRS transforms (the exporter's Z-up →
//!   Y-up root and per-mesh dequantisation node).
//! - `EXT_structural_metadata` property tables (`kanizuId`, `kanizuKind`,
//!   `minZMeters` / `maxZMeters`) keyed by `_FEATURE_ID_0`.
//!
//! A GLB that requires a compression scheme this decoder lacks is refused
//! with a typed error instead of being read as garbage.

use std::collections::HashMap;

use crate::error::SceneError;
use crate::json_val as jv;
use crate::math::{vec3, Mat4, Vec3};
use crate::mesh::{
    quantize_normal, quantize_snorm16, snorm_position, Band, Chunker, Layer, MaterialClass, MeshChunk, Vertex, LEVEL_EPS, MAX_CHUNK_VERTICES, NO_FEATURE,
    VERTEX_STRIDE,
};
use crate::meshopt;
use crate::palette::Palette;

#[derive(Default)]
struct Gltf {
    scene: Option<usize>,
    scenes: Vec<GltfScene>,
    nodes: Vec<Node>,
    meshes: Vec<Mesh>,
    accessors: Vec<Accessor>,
    buffer_views: Vec<BufferView>,
    materials: Vec<Material>,
    extensions_required: Vec<String>,
    extensions: Option<TopExtensions>,
}

#[derive(Default)]
struct GltfScene {
    nodes: Vec<usize>,
}

#[derive(Default)]
struct NodeExtras {
    unit_id: Option<String>,
    floor_ordinal: Option<i32>,
    bus_stops: Vec<String>,
    is_shaft: bool,
    from_ordinal: Option<i64>,
    to_ordinal: Option<i64>,
}

#[derive(Default)]
struct Node {
    children: Vec<usize>,
    mesh: Option<usize>,
    matrix: Option<[f32; 16]>,
    translation: Option<[f32; 3]>,
    rotation: Option<[f32; 4]>,
    scale: Option<[f32; 3]>,
    extras: Option<Box<NodeExtras>>,
}

struct Mesh {
    primitives: Vec<Primitive>,
}

struct Primitive {
    attributes: Vec<(String, usize)>,
    indices: Option<usize>,
    material: Option<usize>,
    mode: Option<u32>,
}

impl Primitive {
    fn attr(&self, name: &str) -> Option<usize> {
        self.attributes.iter().find(|(k, _)| k == name).map(|(_, v)| *v)
    }
}

struct Accessor {
    buffer_view: Option<usize>,
    byte_offset: usize,
    component_type: u32,
    count: usize,
    kind: String,
    normalized: bool,
}

struct BufferView {
    buffer: usize,
    byte_offset: usize,
    byte_length: usize,
    byte_stride: Option<usize>,
    extensions: Option<ViewExtensions>,
}

struct ViewExtensions {
    meshopt: Option<CompressedView>,
}

/// Where a buffer view's compressed bytes are and how to inflate them. The
/// view's own `buffer` / `byteOffset` then describe a fallback buffer that a
/// GLB does not carry.
struct CompressedView {
    buffer: usize,
    byte_offset: usize,
    byte_length: usize,
    byte_stride: usize,
    count: usize,
    mode: String,
    filter: Option<String>,
}

#[derive(Default)]
struct Material {
    name: Option<String>,
    alpha_mode: Option<String>,
    pbr: Option<Pbr>,
    unlit: bool,
}

#[derive(Default)]
struct Pbr {
    base_color_factor: Option<[f32; 4]>,
}

struct TopExtensions {
    structural: Option<StructuralMetadata>,
}

struct StructuralMetadata {
    property_tables: Vec<PropertyTable>,
}

struct PropertyTable {
    count: usize,
    properties: Vec<(String, Property)>,
}

impl PropertyTable {
    fn prop(&self, name: &str) -> Option<&Property> {
        self.properties.iter().find(|(k, _)| k == name).map(|(_, v)| v)
    }
}

struct Property {
    values: usize,
    string_offsets: Option<usize>,
    string_offset_type: Option<String>,
}

#[inline(never)]
fn parse_node_extras(r: &mut jv::JsonSlice<'_>) -> Result<Option<Box<NodeExtras>>, String> {
    if r.peek() != Some(b'{') {
        r.skip_value()?;
        return Ok(None);
    }
    let mut top_unit: [Option<String>; 3] = [None, None, None];
    let mut kanizu_unit: [Option<String>; 3] = [None, None, None];
    let mut floor = None;
    let mut ordinal = None;
    let mut is_shaft = false;
    let mut from_ordinal = None;
    let mut to_ordinal = None;
    let mut bus_stops = Vec::new();
    let mut any = false;
    r.object(&mut |k, r| {
        match k {
            "unit_id" | "unitId" | "kanizuId" => {
                let idx = if k == "unit_id" {
                    0
                } else if k == "unitId" {
                    1
                } else {
                    2
                };
                if r.peek() == Some(b'"') {
                    top_unit[idx] = Some(r.read_string()?);
                    any = true;
                } else {
                    r.skip_value()?;
                }
            }
            "kanizu" => {
                if r.peek() == Some(b'{') {
                    r.object(&mut |kk, r| {
                        match kk {
                            "unit_id" | "unitId" | "kanizuId" => {
                                let idx = if kk == "unit_id" {
                                    0
                                } else if kk == "unitId" {
                                    1
                                } else {
                                    2
                                };
                                if r.peek() == Some(b'"') {
                                    kanizu_unit[idx] = Some(r.read_string()?);
                                    any = true;
                                } else {
                                    r.skip_value()?;
                                }
                            }
                            "floor" => {
                                if let Some(v) = r.try_read_i64()? {
                                    floor = Some(v as i32);
                                    any = true;
                                }
                            }
                            "ordinal" => {
                                if let Some(v) = r.try_read_i64()? {
                                    ordinal = Some(v as i32);
                                    any = true;
                                }
                            }
                            "servedOrdinals" => {
                                is_shaft = true;
                                any = true;
                                r.skip_value()?;
                            }
                            "kind" => {
                                if r.peek() == Some(b'"') {
                                    if r.read_str()? == "elevator" {
                                        is_shaft = true;
                                        any = true;
                                    }
                                } else {
                                    r.skip_value()?;
                                }
                            }
                            "fromOrdinal" => {
                                if let Some(v) = r.try_read_i64()? {
                                    from_ordinal = Some(v);
                                    any = true;
                                }
                            }
                            "toOrdinal" => {
                                if let Some(v) = r.try_read_i64()? {
                                    to_ordinal = Some(v);
                                    any = true;
                                }
                            }
                            _ => r.skip_value()?,
                        }
                        Ok(())
                    })?;
                } else {
                    r.skip_value()?;
                }
            }
            "staNaviBus" => {
                if r.peek() == Some(b'{') {
                    r.object(&mut |bk, r| {
                        if bk == "stops" && r.peek() == Some(b'[') {
                            r.array(&mut |r| {
                                if r.peek() == Some(b'"') {
                                    bus_stops.push(r.read_string()?);
                                    any = true;
                                } else {
                                    r.skip_value()?;
                                }
                                Ok(())
                            })?;
                        } else {
                            r.skip_value()?;
                        }
                        Ok(())
                    })?;
                } else {
                    r.skip_value()?;
                }
            }
            _ => r.skip_value()?,
        }
        Ok(())
    })?;
    if !any {
        return Ok(None);
    }
    let unit_id = top_unit.into_iter().flatten().next().or_else(|| kanizu_unit.into_iter().flatten().next());
    Ok(Some(Box::new(NodeExtras { unit_id, floor_ordinal: floor.or(ordinal), bus_stops, is_shaft, from_ordinal, to_ordinal })))
}

#[inline(never)]
fn parse_compressed_view(r: &mut jv::JsonSlice<'_>) -> Result<CompressedView, String> {
    let (mut buffer, mut byte_offset) = (0usize, 0usize);
    let (mut byte_length, mut byte_stride, mut count, mut mode, mut filter) = (None, None, None, None, None);
    let mut seen = 0u32;
    r.object(&mut |k, r| {
        match k {
            "buffer" => {
                jv::mark(&mut seen, 0, k)?;
                buffer = r.read_usize()?;
            }
            "byteOffset" => {
                jv::mark(&mut seen, 1, k)?;
                byte_offset = r.read_usize()?;
            }
            "byteLength" => {
                jv::mark(&mut seen, 2, k)?;
                byte_length = Some(r.read_usize()?);
            }
            "byteStride" => {
                jv::mark(&mut seen, 3, k)?;
                byte_stride = Some(r.read_usize()?);
            }
            "count" => {
                jv::mark(&mut seen, 4, k)?;
                count = Some(r.read_usize()?);
            }
            "mode" => {
                jv::mark(&mut seen, 5, k)?;
                mode = Some(r.read_string()?);
            }
            "filter" => {
                jv::mark(&mut seen, 6, k)?;
                filter = r.opt_string()?;
            }
            _ => r.skip_value()?,
        }
        Ok(())
    })?;
    Ok(CompressedView {
        buffer,
        byte_offset,
        byte_length: byte_length.ok_or_else(|| "missing `byteLength`".to_owned())?,
        byte_stride: byte_stride.ok_or_else(|| "missing `byteStride`".to_owned())?,
        count: count.ok_or_else(|| "missing `count`".to_owned())?,
        mode: mode.ok_or_else(|| "missing `mode`".to_owned())?,
        filter,
    })
}

#[inline(never)]
fn parse_buffer_view(r: &mut jv::JsonSlice<'_>) -> Result<BufferView, String> {
    let (mut buffer, mut byte_offset) = (0usize, 0usize);
    let (mut byte_length, mut byte_stride, mut extensions) = (None, None, None);
    let mut seen = 0u32;
    r.object(&mut |k, r| {
        match k {
            "buffer" => {
                jv::mark(&mut seen, 0, k)?;
                buffer = r.read_usize()?;
            }
            "byteOffset" => {
                jv::mark(&mut seen, 1, k)?;
                byte_offset = r.read_usize()?;
            }
            "byteLength" => {
                jv::mark(&mut seen, 2, k)?;
                byte_length = Some(r.read_usize()?);
            }
            "byteStride" => {
                jv::mark(&mut seen, 3, k)?;
                byte_stride = r.opt_usize()?;
            }
            "extensions" => {
                jv::mark(&mut seen, 4, k)?;
                if !r.eat_null() {
                    let mut meshopt = None;
                    let mut eseen = 0u32;
                    r.object(&mut |ek, r| {
                        if ek == "EXT_meshopt_compression" {
                            jv::mark(&mut eseen, 0, ek)?;
                            if !r.eat_null() {
                                meshopt = Some(parse_compressed_view(r)?);
                            }
                        } else {
                            r.skip_value()?;
                        }
                        Ok(())
                    })?;
                    extensions = Some(ViewExtensions { meshopt });
                }
            }
            _ => r.skip_value()?,
        }
        Ok(())
    })?;
    Ok(BufferView { buffer, byte_offset, byte_length: byte_length.ok_or_else(|| "missing `byteLength`".to_owned())?, byte_stride, extensions })
}

#[inline(never)]
fn parse_gltf(bytes: &[u8]) -> Result<Gltf, String> {
    let mut r = jv::JsonSlice::new(bytes);
    let mut gltf = Gltf::default();
    let mut seen = 0u32;
    r.object(&mut |k, r| {
        match k {
            "scene" => {
                jv::mark(&mut seen, 0, k)?;
                gltf.scene = r.opt_usize()?;
            }
            "scenes" => {
                jv::mark(&mut seen, 1, k)?;
                r.array(&mut |r| {
                    let mut nodes = Vec::new();
                    let mut sseen = 0u32;
                    r.object(&mut |sk, r| {
                        if sk == "nodes" {
                            jv::mark(&mut sseen, 0, sk)?;
                            nodes = r.read_vec_usize()?;
                        } else {
                            r.skip_value()?;
                        }
                        Ok(())
                    })?;
                    gltf.scenes.push(GltfScene { nodes });
                    Ok(())
                })?;
            }
            "nodes" => {
                jv::mark(&mut seen, 2, k)?;
                r.array(&mut |r| {
                    let mut node = Node::default();
                    let mut nseen = 0u32;
                    r.object(&mut |nk, r| {
                        match nk {
                            "children" => {
                                jv::mark(&mut nseen, 0, nk)?;
                                node.children = r.read_vec_usize()?;
                            }
                            "mesh" => {
                                jv::mark(&mut nseen, 1, nk)?;
                                node.mesh = r.opt_usize()?;
                            }
                            "matrix" => {
                                jv::mark(&mut nseen, 2, nk)?;
                                node.matrix = r.opt_f32_arr("matrix")?;
                            }
                            "translation" => {
                                jv::mark(&mut nseen, 3, nk)?;
                                node.translation = r.opt_f32_arr("translation")?;
                            }
                            "rotation" => {
                                jv::mark(&mut nseen, 4, nk)?;
                                node.rotation = r.opt_f32_arr("rotation")?;
                            }
                            "scale" => {
                                jv::mark(&mut nseen, 5, nk)?;
                                node.scale = r.opt_f32_arr("scale")?;
                            }
                            "extras" => {
                                jv::mark(&mut nseen, 6, nk)?;
                                node.extras = parse_node_extras(r)?;
                            }
                            _ => r.skip_value()?,
                        }
                        Ok(())
                    })?;
                    gltf.nodes.push(node);
                    Ok(())
                })?;
            }
            "meshes" => {
                jv::mark(&mut seen, 3, k)?;
                r.array(&mut |r| {
                    let mut primitives = None;
                    let mut mseen = 0u32;
                    r.object(&mut |mk, r| {
                        if mk == "primitives" {
                            jv::mark(&mut mseen, 0, mk)?;
                            let mut list = Vec::new();
                            r.array(&mut |r| {
                                let (mut attributes, mut indices, mut material, mut mode) = (None, None, None, None);
                                let mut pseen = 0u32;
                                r.object(&mut |pk, r| {
                                    match pk {
                                        "attributes" => {
                                            jv::mark(&mut pseen, 0, pk)?;
                                            let mut attrs: Vec<(String, usize)> = Vec::new();
                                            r.object(&mut |ak, r| {
                                                let idx = r.read_usize()?;
                                                if let Some(slot) = attrs.iter_mut().find(|(k, _)| k == ak) {
                                                    slot.1 = idx;
                                                } else {
                                                    attrs.push((ak.to_owned(), idx));
                                                }
                                                Ok(())
                                            })?;
                                            attributes = Some(attrs);
                                        }
                                        "indices" => {
                                            jv::mark(&mut pseen, 1, pk)?;
                                            indices = r.opt_usize()?;
                                        }
                                        "material" => {
                                            jv::mark(&mut pseen, 2, pk)?;
                                            material = r.opt_usize()?;
                                        }
                                        "mode" => {
                                            jv::mark(&mut pseen, 3, pk)?;
                                            mode = r.opt_u32()?;
                                        }
                                        _ => r.skip_value()?,
                                    }
                                    Ok(())
                                })?;
                                list.push(Primitive { attributes: attributes.ok_or_else(|| "missing `attributes`".to_owned())?, indices, material, mode });
                                Ok(())
                            })?;
                            primitives = Some(list);
                        } else {
                            r.skip_value()?;
                        }
                        Ok(())
                    })?;
                    gltf.meshes.push(Mesh { primitives: primitives.ok_or_else(|| "missing `primitives`".to_owned())? });
                    Ok(())
                })?;
            }
            "accessors" => {
                jv::mark(&mut seen, 4, k)?;
                r.array(&mut |r| {
                    let (mut buffer_view, mut byte_offset, mut component_type, mut count, mut kind, mut normalized) = (None, 0usize, None, None, None, false);
                    let mut aseen = 0u32;
                    r.object(&mut |ak, r| {
                        match ak {
                            "bufferView" => {
                                jv::mark(&mut aseen, 0, ak)?;
                                buffer_view = r.opt_usize()?;
                            }
                            "byteOffset" => {
                                jv::mark(&mut aseen, 1, ak)?;
                                byte_offset = r.read_usize()?;
                            }
                            "componentType" => {
                                jv::mark(&mut aseen, 2, ak)?;
                                component_type = Some(r.read_u32()?);
                            }
                            "count" => {
                                jv::mark(&mut aseen, 3, ak)?;
                                count = Some(r.read_usize()?);
                            }
                            "type" => {
                                jv::mark(&mut aseen, 4, ak)?;
                                kind = Some(r.read_string()?);
                            }
                            "normalized" => {
                                jv::mark(&mut aseen, 5, ak)?;
                                normalized = r.read_bool()?;
                            }
                            _ => r.skip_value()?,
                        }
                        Ok(())
                    })?;
                    gltf.accessors.push(Accessor {
                        buffer_view,
                        byte_offset,
                        component_type: component_type.ok_or_else(|| "missing `componentType`".to_owned())?,
                        count: count.ok_or_else(|| "missing `count`".to_owned())?,
                        kind: kind.ok_or_else(|| "missing `type`".to_owned())?,
                        normalized,
                    });
                    Ok(())
                })?;
            }
            "bufferViews" => {
                jv::mark(&mut seen, 5, k)?;
                r.array(&mut |r| {
                    gltf.buffer_views.push(parse_buffer_view(r)?);
                    Ok(())
                })?;
            }
            "materials" => {
                jv::mark(&mut seen, 6, k)?;
                r.array(&mut |r| {
                    let mut mat = Material::default();
                    let mut mseen = 0u32;
                    r.object(&mut |mk, r| {
                        match mk {
                            "name" => {
                                jv::mark(&mut mseen, 0, mk)?;
                                mat.name = r.opt_string()?;
                            }
                            "alphaMode" => {
                                jv::mark(&mut mseen, 1, mk)?;
                                mat.alpha_mode = r.opt_string()?;
                            }
                            "pbrMetallicRoughness" => {
                                jv::mark(&mut mseen, 2, mk)?;
                                if !r.eat_null() {
                                    let mut base_color_factor = None;
                                    let mut pseen = 0u32;
                                    r.object(&mut |pk, r| {
                                        if pk == "baseColorFactor" {
                                            jv::mark(&mut pseen, 0, pk)?;
                                            base_color_factor = r.opt_f32_arr("baseColorFactor")?;
                                        } else {
                                            r.skip_value()?;
                                        }
                                        Ok(())
                                    })?;
                                    mat.pbr = Some(Pbr { base_color_factor });
                                }
                            }
                            "extensions" => {
                                jv::mark(&mut mseen, 3, mk)?;
                                if r.peek() == Some(b'{') {
                                    r.object(&mut |ek, r| {
                                        if ek == "KHR_materials_unlit" {
                                            mat.unlit = true;
                                        }
                                        r.skip_value()
                                    })?;
                                } else {
                                    r.skip_value()?;
                                }
                            }
                            _ => r.skip_value()?,
                        }
                        Ok(())
                    })?;
                    gltf.materials.push(mat);
                    Ok(())
                })?;
            }
            "extensionsRequired" => {
                jv::mark(&mut seen, 7, k)?;
                gltf.extensions_required = r.read_vec_str()?;
            }
            "extensions" => {
                jv::mark(&mut seen, 8, k)?;
                if !r.eat_null() {
                    let mut structural = None;
                    let mut eseen = 0u32;
                    r.object(&mut |ek, r| {
                        if ek == "EXT_structural_metadata" {
                            jv::mark(&mut eseen, 0, ek)?;
                            if !r.eat_null() {
                                let mut property_tables = Vec::new();
                                let mut sseen = 0u32;
                                r.object(&mut |sk, r| {
                                    if sk == "propertyTables" {
                                        jv::mark(&mut sseen, 0, sk)?;
                                        r.array(&mut |r| {
                                            let mut count = None;
                                            let mut properties: Vec<(String, Property)> = Vec::new();
                                            let mut tseen = 0u32;
                                            r.object(&mut |tk, r| {
                                                match tk {
                                                    "count" => {
                                                        jv::mark(&mut tseen, 0, tk)?;
                                                        count = Some(r.read_usize()?);
                                                    }
                                                    "properties" => {
                                                        jv::mark(&mut tseen, 1, tk)?;
                                                        r.object(&mut |pk, r| {
                                                            let (mut values, mut string_offsets, mut string_offset_type) = (None, None, None);
                                                            let mut pseen = 0u32;
                                                            r.object(&mut |fk, r| {
                                                                match fk {
                                                                    "values" => {
                                                                        jv::mark(&mut pseen, 0, fk)?;
                                                                        values = Some(r.read_usize()?);
                                                                    }
                                                                    "stringOffsets" => {
                                                                        jv::mark(&mut pseen, 1, fk)?;
                                                                        string_offsets = r.opt_usize()?;
                                                                    }
                                                                    "stringOffsetType" => {
                                                                        jv::mark(&mut pseen, 2, fk)?;
                                                                        string_offset_type = r.opt_string()?;
                                                                    }
                                                                    _ => r.skip_value()?,
                                                                }
                                                                Ok(())
                                                            })?;
                                                            let prop = Property {
                                                                values: values.ok_or_else(|| "missing `values`".to_owned())?,
                                                                string_offsets,
                                                                string_offset_type,
                                                            };
                                                            if let Some(slot) = properties.iter_mut().find(|(k, _)| k == pk) {
                                                                slot.1 = prop;
                                                            } else {
                                                                properties.push((pk.to_owned(), prop));
                                                            }
                                                            Ok(())
                                                        })?;
                                                    }
                                                    _ => r.skip_value()?,
                                                }
                                                Ok(())
                                            })?;
                                            property_tables.push(PropertyTable { count: count.ok_or_else(|| "missing `count`".to_owned())?, properties });
                                            Ok(())
                                        })?;
                                    } else {
                                        r.skip_value()?;
                                    }
                                    Ok(())
                                })?;
                                structural = Some(StructuralMetadata { property_tables });
                            }
                        } else {
                            r.skip_value()?;
                        }
                        Ok(())
                    })?;
                    gltf.extensions = Some(TopExtensions { structural });
                }
            }
            _ => r.skip_value()?,
        }
        Ok(())
    })?;
    r.finish()?;
    Ok(gltf)
}

/// Required extensions that change how buffers are stored, and that this decoder does not read.
const UNSUPPORTED_COMPRESSION: [&str; 2] = ["KHR_draco_mesh_compression", "KHR_meshopt_compression"];
const MODE_TRIANGLES: u32 = 4;
/// The most features one GLB can carry: `_FEATURE_ID_0` lands in a `u16`
/// vertex field whose top value is [`NO_FEATURE`].
pub const MAX_FEATURES: usize = NO_FEATURE as usize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Comp {
    I8,
    U8,
    I16,
    U16,
    U32,
    F32,
}

impl Comp {
    fn parse(code: u32) -> Option<Self> {
        Some(match code {
            5120 => Self::I8,
            5121 => Self::U8,
            5122 => Self::I16,
            5123 => Self::U16,
            5125 => Self::U32,
            5126 => Self::F32,
            _ => return None,
        })
    }

    fn size(self) -> usize {
        match self {
            Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::U32 | Self::F32 => 4,
        }
    }
}

/// A bounds-checked window over one accessor's elements.
#[derive(Clone, Copy)]
struct View<'a> {
    data: &'a [u8],
    stride: usize,
    count: usize,
    comp: Comp,
    comps: usize,
    normalized: bool,
}

impl<'a> View<'a> {
    #[inline]
    fn at(&self, i: usize) -> &'a [u8] {
        &self.data[i * self.stride..]
    }

    /// Component `c` of element `i` as a float, honouring `normalized`.
    fn f32(&self, i: usize, c: usize) -> f32 {
        let b = &self.at(i)[c * self.comp.size()..];
        match (self.comp, self.normalized) {
            (Comp::F32, _) => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            (Comp::I8, true) => (f32::from(b[0] as i8) / 127.0).max(-1.0),
            (Comp::I8, false) => f32::from(b[0] as i8),
            (Comp::U8, true) => f32::from(b[0]) / 255.0,
            (Comp::U8, false) => f32::from(b[0]),
            (Comp::I16, true) => (f32::from(i16::from_le_bytes([b[0], b[1]])) / 32_767.0).max(-1.0),
            (Comp::I16, false) => f32::from(i16::from_le_bytes([b[0], b[1]])),
            (Comp::U16, true) => f32::from(u16::from_le_bytes([b[0], b[1]])) / 65_535.0,
            (Comp::U16, false) => f32::from(u16::from_le_bytes([b[0], b[1]])),
            (Comp::U32, _) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32,
        }
    }

    fn u32(&self, i: usize) -> u32 {
        let b = self.at(i);
        match self.comp {
            Comp::U8 | Comp::I8 => u32::from(b[0]),
            Comp::U16 | Comp::I16 => u32::from(u16::from_le_bytes([b[0], b[1]])),
            Comp::U32 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            Comp::F32 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]).max(0.0) as u32,
        }
    }
}

/// What a feature id stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FeatureKind {
    /// A room, shop, walkway or other IMDF unit: pickable.
    Unit,
    Opening,
    Wall,
    Guard,
    Gate,
    /// A stair, escalator or moving-walkway flight.
    Flight,
    /// An elevator shaft.
    Shaft,
    #[default]
    Other,
}

impl FeatureKind {
    fn parse(kind: &str) -> Self {
        match kind {
            "unit" => Self::Unit,
            "opening" => Self::Opening,
            "wall" => Self::Wall,
            "guard" => Self::Guard,
            "gate" => Self::Gate,
            "flight" => Self::Flight,
            "shaft" => Self::Shaft,
            _ => Self::Other,
        }
    }
}

/// Per-feature metadata of one GLB, indexed by `_FEATURE_ID_0`.
#[derive(Debug, Clone, Default)]
pub struct FeatureTable {
    /// Stable ids (`unit_id` for units, `asset`/element id otherwise).
    pub ids: Vec<Box<str>>,
    pub kinds: Vec<FeatureKind>,
}

impl FeatureTable {
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn id(&self, feature: u32) -> Option<&str> {
        self.ids.get(feature as usize).map(|s| &**s)
    }

    pub fn kind(&self, feature: u32) -> FeatureKind {
        self.kinds.get(feature as usize).copied().unwrap_or_default()
    }

    pub fn find(&self, id: &str) -> Option<u32> {
        self.ids.iter().position(|s| &**s == id).map(|i| i as u32)
    }

    /// Seeds a floor's feature table in Stage 0 from its 2D plan's unit ids.
    pub fn from_units(units: &[Box<str>]) -> Self {
        let count = units.len().min(MAX_FEATURES);
        Self { ids: units[..count].to_vec(), kinds: vec![FeatureKind::Unit; count] }
    }

    /// Merges `incoming` (decoded from a Stage 2 floor GLB) into `prefix`
    /// (seeded in Stage 0/1 from 2D plan units) while keeping every index in
    /// `0..prefix.len()` at its exact original id. Remaps vertex `_FEATURE_ID_0`
    /// values in `chunks` and feature ids in `pick_soups` to the merged indices.
    pub fn intern_preserving_prefix(prefix: &FeatureTable, incoming: FeatureTable, chunks: &mut [MeshChunk], pick_soups: &mut [PickSoup]) -> FeatureTable {
        if prefix.is_empty() {
            return incoming;
        }
        let mut merged = prefix.clone();
        merged.kinds.resize(merged.ids.len(), FeatureKind::Unit);
        let mut index: HashMap<Box<str>, u16> = HashMap::with_capacity(merged.ids.len() + incoming.ids.len());
        for (i, id) in merged.ids.iter().enumerate() {
            if i < MAX_FEATURES {
                index.entry(id.clone()).or_insert(i as u16);
            }
        }
        let mut remap = Vec::with_capacity(incoming.ids.len());
        for (old, id) in incoming.ids.into_iter().enumerate() {
            let kind = incoming.kinds.get(old).copied().unwrap_or_default();
            let mapped = if let Some(&existing) = index.get(&id) {
                if merged.kinds[usize::from(existing)] == FeatureKind::Other && kind != FeatureKind::Other {
                    merged.kinds[usize::from(existing)] = kind;
                }
                existing
            } else if merged.ids.len() < MAX_FEATURES {
                let next = merged.ids.len() as u16;
                index.insert(id.clone(), next);
                merged.ids.push(id);
                merged.kinds.push(kind);
                next
            } else {
                NO_FEATURE
            };
            remap.push(mapped);
        }
        for chunk in chunks.iter_mut() {
            for v in &mut chunk.vertices {
                let f = v.feature[0];
                if f != NO_FEATURE {
                    v.feature[0] = remap.get(usize::from(f)).copied().unwrap_or(NO_FEATURE);
                }
            }
        }
        for soup in pick_soups.iter_mut() {
            for f in &mut soup.features {
                let mapped = remap.get(*f as usize).copied().unwrap_or(NO_FEATURE);
                *f = u32::from(mapped);
            }
        }
        merged
    }

    /// The feature `id`, added with `kind` if the table lacks it. `index`
    /// maps every id of the table to its feature and grows with it.
    fn intern(&mut self, index: &mut HashMap<Box<str>, u32>, id: &str, kind: FeatureKind) -> u32 {
        if let Some(&i) = index.get(id) {
            return i;
        }
        let i = self.ids.len() as u32;
        self.ids.push(id.into());
        self.kinds.push(kind);
        index.insert(id.into(), i);
        i
    }
}

/// A floor's elevation, for mapping circulation features to storeys.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloorRef {
    pub ordinal: i32,
    /// World `y` in metres at explode factor 1.
    pub y: f32,
}

#[derive(Debug, Clone, Copy, Default)]
pub enum Banding<'a> {
    /// Visibility follows the owning floor (floors, context).
    #[default]
    None,
    /// Legacy baked `circulation.glb`: every feature is assigned the storeys
    /// it spans, and elevator shafts are sliced into storey-high segments so
    /// a cutaway keeps the part of a shaft below the cut. `floors` is sorted
    /// bottom-up.
    Circulation { floors: &'a [FloorRef] },
}

#[derive(Debug, Clone, Copy)]
pub struct DecodeOptions<'a> {
    pub banding: Banding<'a>,
    /// Keep the triangles of pickable features for the CPU pick index.
    pub collect_pick: bool,
    pub palette: &'a Palette,
}

impl Default for DecodeOptions<'_> {
    fn default() -> Self {
        Self { banding: Banding::None, collect_pick: false, palette: &Palette::STA_NAVI }
    }
}

/// Metadata of the mesh node a part came from.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeTag {
    /// `extras.kanizu.floor` (context tracks) or `extras.kanizu.ordinal` (floors).
    pub floor_ordinal: Option<i32>,
    /// POI ids of the bus stops whose artwork this node already draws: its own
    /// `extras.staNaviBus.stops` and those of its ancestors in the scene.
    pub bus_stops: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct MeshPart {
    pub tag: NodeTag,
    pub chunks: Vec<MeshChunk>,
}

/// Triangles of pickable features in a mesh node's quantised local space.
#[derive(Debug, Clone, Default)]
pub struct PickSoup {
    /// Normalised local position → world (explode factor 1).
    pub model: Mat4,
    pub triangles: Vec<[[i16; 3]; 3]>,
    /// Feature id of each triangle.
    pub features: Vec<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct DecodedGlb {
    pub parts: Vec<MeshPart>,
    pub features: FeatureTable,
    /// One entry per mesh node, when `collect_pick` was set.
    pub pick: Vec<PickSoup>,
    /// Source primitives that were not `TRIANGLES` and were skipped.
    pub skipped_primitives: usize,
}

struct Reader<'a> {
    entry: &'a str,
    gltf: Gltf,
    bin: &'a [u8],
    /// Every `EXT_meshopt_compression` view, checked, by view index.
    packed: Vec<Option<Packed<'a>>>,
    /// The inflated bytes of compressed views while something reads them
    /// ([`inflate`](Self::inflate), [`release`](Self::release)), by view index.
    inflated: Vec<Option<Vec<u8>>>,
}

/// A compressed view's stream and how to inflate it.
#[derive(Clone, Copy)]
struct Packed<'a> {
    source: &'a [u8],
    count: usize,
    stride: usize,
    mode: meshopt::Mode,
    filter: meshopt::Filter,
}

impl Packed<'_> {
    fn decode_into(&self, out: &mut [u8]) -> Result<(), meshopt::MeshoptError> {
        meshopt::decode_into(self.source, self.stride, self.mode, self.filter, out)
    }
}

/// Checks the `EXT_meshopt_compression` views of a GLB, without inflating
/// any. Together they may inflate to at most `budget` bytes, however many
/// views share the file.
fn packed_views<'a>(entry: &str, views: &[BufferView], bin: &'a [u8], mut budget: usize) -> Result<Vec<Option<Packed<'a>>>, SceneError> {
    views
        .iter()
        .enumerate()
        .map(|(index, view)| {
            let Some(packed) = view.extensions.as_ref().and_then(|e| e.meshopt.as_ref()) else { return Ok(None) };
            let fail = |reason: &dyn std::fmt::Display| SceneError::glb(entry, format!("bufferView {index}: {reason}"));
            if packed.buffer != 0 {
                return Err(fail(&"compressed data must be in the GLB-embedded buffer"));
            }
            let source = packed
                .byte_offset
                .checked_add(packed.byte_length)
                .and_then(|end| bin.get(packed.byte_offset..end))
                .ok_or_else(|| fail(&"compressed data exceeds the BIN chunk"))?;
            if packed.count.checked_mul(packed.byte_stride) != Some(view.byte_length) {
                return Err(fail(&"meshopt count × byteStride must equal the view's byteLength"));
            }
            budget = budget.checked_sub(view.byte_length).ok_or_else(|| fail(&meshopt::MeshoptError::TooLarge))?;
            let mode = meshopt::Mode::parse(&packed.mode).map_err(|e| fail(&e))?;
            let filter = meshopt::Filter::parse(packed.filter.as_deref()).map_err(|e| fail(&e))?;
            // Both the inflated and the direct path allocate the output before
            // decoding into it: refuse a stream that cannot fill it first.
            meshopt::check(source, packed.count, packed.byte_stride, mode, filter).map_err(|e| fail(&e))?;
            Ok(Some(Packed { source, count: packed.count, stride: packed.byte_stride, mode, filter }))
        })
        .collect()
}

/// Inflates every compressed view of `views` at once.
#[cfg(test)]
fn inflate_views(entry: &str, views: &[BufferView], bin: &[u8], budget: usize) -> Result<Vec<Option<Vec<u8>>>, SceneError> {
    let packed = packed_views(entry, views, bin, budget)?;
    packed
        .iter()
        .enumerate()
        .map(|(index, packed)| {
            let Some(p) = packed else { return Ok(None) };
            meshopt::decode(p.source, p.count, p.stride, p.mode, p.filter).map(Some).map_err(|e| SceneError::glb(entry, format!("bufferView {index}: {e}")))
        })
        .collect()
}

impl<'a> Reader<'a> {
    fn parse(entry: &'a str, bytes: &'a [u8]) -> Result<Self, SceneError> {
        let fail = |reason: &str| SceneError::glb(entry, reason);
        let u32_at = |o: usize| bytes.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
        if bytes.len() < 20 || &bytes[0..4] != b"glTF" {
            return Err(fail("missing glTF header"));
        }
        if u32_at(4) != Some(2) {
            return Err(fail("not a glTF 2.0 binary"));
        }
        let total = u32_at(8).unwrap_or(0).min(bytes.len());
        let json_len = u32_at(12).ok_or_else(|| fail("truncated JSON chunk header"))?;
        if &bytes[16..20] != b"JSON" {
            return Err(fail("first chunk is not JSON"));
        }
        let json_end = 20usize.checked_add(json_len).filter(|&e| e <= total).ok_or_else(|| fail("JSON chunk exceeds the file"))?;
        let gltf: Gltf = parse_gltf(&bytes[20..json_end]).map_err(|e| SceneError::glb(entry, format!("glTF JSON: {e}")))?;
        let bin = match u32_at(json_end) {
            Some(len) if bytes.get(json_end + 4..json_end + 8) == Some(b"BIN\0") => {
                let start = json_end + 8;
                let end = start.checked_add(len).filter(|&e| e <= total).ok_or_else(|| fail("BIN chunk exceeds the file"))?;
                &bytes[start..end]
            }
            _ => &[][..],
        };
        if let Some(extension) = gltf.extensions_required.iter().find(|e| UNSUPPORTED_COMPRESSION.contains(&e.as_str())) {
            return Err(SceneError::UnsupportedExtension { entry: entry.to_owned(), extension: extension.clone() });
        }
        let packed = packed_views(entry, &gltf.buffer_views, bin, meshopt::MAX_DECODED_BYTES)?;
        let inflated = gltf.buffer_views.iter().map(|_| None).collect();
        Ok(Self { entry, gltf, bin, packed, inflated })
    }

    fn fail(&self, reason: impl Into<String>) -> SceneError {
        SceneError::glb(self.entry, reason)
    }

    /// Inflates the compressed views among `views` that are not inflated yet.
    fn inflate(&mut self, views: impl IntoIterator<Item = usize>) -> Result<(), SceneError> {
        for index in views {
            let Some(Some(packed)) = self.packed.get(index).copied() else { continue };
            if self.inflated[index].is_none() {
                let mut bytes = Vec::new();
                bytes.try_reserve_exact(packed.count * packed.stride).map_err(|_| self.fail(format!("bufferView {index}: out of memory")))?;
                bytes.resize(packed.count * packed.stride, 0);
                packed.decode_into(&mut bytes).map_err(|e| self.fail(format!("bufferView {index}: {e}")))?;
                self.inflated[index] = Some(bytes);
            }
        }
        Ok(())
    }

    /// Lets go of the inflated bytes of `views`.
    fn release(&mut self, views: impl IntoIterator<Item = usize>) {
        for index in views {
            if let Some(slot) = self.inflated.get_mut(index) {
                *slot = None;
            }
        }
    }

    /// The buffer views the accessors read.
    fn views_of(&self, accessors: impl IntoIterator<Item = usize>) -> Vec<usize> {
        accessors.into_iter().filter_map(|a| self.gltf.accessors.get(a)?.buffer_view).collect()
    }

    fn view_bytes(&self, index: usize) -> Result<(&[u8], Option<usize>), SceneError> {
        let view = self.gltf.buffer_views.get(index).ok_or_else(|| self.fail("bufferView index out of range"))?;
        if let Some(bytes) = &self.inflated[index] {
            return Ok((bytes, view.byte_stride));
        }
        if self.packed[index].is_some() {
            return Err(self.fail(format!("bufferView {index} read before it was inflated")));
        }
        if view.buffer != 0 {
            return Err(self.fail("only the GLB-embedded buffer is supported"));
        }
        let end =
            view.byte_offset.checked_add(view.byte_length).filter(|&e| e <= self.bin.len()).ok_or_else(|| self.fail("bufferView exceeds the BIN chunk"))?;
        Ok((&self.bin[view.byte_offset..end], view.byte_stride))
    }

    fn accessor(&self, index: usize) -> Result<View<'_>, SceneError> {
        let acc = self.gltf.accessors.get(index).ok_or_else(|| self.fail("accessor index out of range"))?;
        let comp = Comp::parse(acc.component_type).ok_or_else(|| self.fail("unknown accessor componentType"))?;
        let comps = match acc.kind.as_str() {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            _ => return Err(self.fail("unsupported accessor type")),
        };
        let size = comp.size() * comps;
        let (bytes, stride) = match acc.buffer_view {
            Some(view) => self.view_bytes(view)?,
            None => return Err(self.fail("sparse / view-less accessors are not supported")),
        };
        let stride = stride.filter(|&s| s > 0).unwrap_or(size);
        if stride < size {
            return Err(self.fail("byteStride is smaller than the element"));
        }
        let data = bytes.get(acc.byte_offset..).ok_or_else(|| self.fail("accessor byteOffset exceeds its bufferView"))?;
        if acc.count > 0 && (acc.count - 1).checked_mul(stride).and_then(|n| n.checked_add(size)).is_none_or(|need| need > data.len()) {
            return Err(self.fail("accessor exceeds its bufferView"));
        }
        Ok(View { data, stride, count: acc.count, comp, comps, normalized: acc.normalized })
    }

    fn node_matrix(&self, node: &Node) -> Mat4 {
        match node.matrix {
            Some(m) => Mat4(m),
            None => Mat4::from_trs(node.translation.unwrap_or([0.0; 3]), node.rotation.unwrap_or([0.0, 0.0, 0.0, 1.0]), node.scale.unwrap_or([1.0; 3])),
        }
    }

    /// Every mesh node reachable from the scene, in scene order.
    fn mesh_nodes(&self) -> Result<Vec<SceneNode>, SceneError> {
        let roots: Vec<usize> = match self.gltf.scenes.get(self.gltf.scene.unwrap_or(0)) {
            Some(scene) => scene.nodes.clone(),
            None => (0..self.gltf.nodes.len()).collect(),
        };
        let mut out = Vec::new();
        // Each entry: the node to visit, carrying what it inherits from its parent.
        let mut stack: Vec<(SceneNode, u32)> =
            roots.into_iter().rev().map(|index| (SceneNode { index, world: Mat4::IDENTITY, unit: None, tag: NodeTag::default() }, 0)).collect();
        let mut visited = 0usize;
        while let Some((mut visit, depth)) = stack.pop() {
            let node = self.gltf.nodes.get(visit.index).ok_or_else(|| self.fail("node index out of range"))?;
            visited += 1;
            if depth > 64 || visited > self.gltf.nodes.len().saturating_mul(2) + 16 {
                return Err(self.fail("node hierarchy is cyclic or too deep"));
            }
            visit.world = visit.world * self.node_matrix(node);
            visit.unit = node_unit_id(node).or(visit.unit);
            // A group node's list covers the artwork of every mesh below it.
            for id in node_bus_stops(node) {
                if !visit.tag.bus_stops.contains(&id) {
                    visit.tag.bus_stops.push(id);
                }
            }
            for &child in node.children.iter().rev() {
                let inherited = NodeTag { floor_ordinal: None, bus_stops: visit.tag.bus_stops.clone() };
                stack.push((SceneNode { index: child, world: visit.world, unit: visit.unit.clone(), tag: inherited }, depth + 1));
            }
            if node.mesh.is_some() {
                visit.tag.floor_ordinal = node_floor_ordinal(node);
                out.push(visit);
            }
        }
        Ok(out)
    }

    fn strings(&self, table: &PropertyTable, name: &str) -> Result<Option<Vec<Box<str>>>, SceneError> {
        let Some(prop) = table.prop(name) else { return Ok(None) };
        let Some(offsets_view) = prop.string_offsets else { return Ok(None) };
        let (values, _) = self.view_bytes(prop.values)?;
        let (offsets, _) = self.view_bytes(offsets_view)?;
        let width = match prop.string_offset_type.as_deref() {
            Some("UINT8") => 1,
            Some("UINT16") => 2,
            Some("UINT64") => 8,
            _ => 4,
        };
        // `count` comes straight from the file: no arithmetic on it may wrap.
        let needed = table.count.checked_add(1).and_then(|n| n.checked_mul(width));
        let offsets = needed.and_then(|n| offsets.get(..n)).ok_or_else(|| self.fail("property table string offsets are truncated"))?;
        // A `UINT64` offset must not be cut down to a 32-bit `usize`: an offset that
        // does not fit cannot lie inside the values view either.
        let mut ends = offsets.chunks_exact(width).map(|b| {
            let wide = b.iter().rev().fold(0u64, |v, byte| (v << 8) | u64::from(*byte));
            usize::try_from(wide).map_err(|_| self.fail("property table string exceeds its values view"))
        });
        let mut start = ends.next().transpose()?.unwrap_or(0);
        let mut out = Vec::with_capacity(table.count);
        for end in ends {
            let end = end?;
            let bytes = values.get(start..end).ok_or_else(|| self.fail("property table string exceeds its values view"))?;
            out.push(String::from_utf8_lossy(bytes).into_owned().into_boxed_str());
            start = end;
        }
        Ok(Some(out))
    }

    fn floats(&self, table: &PropertyTable, name: &str) -> Result<Option<Vec<f32>>, SceneError> {
        let Some(prop) = table.prop(name) else { return Ok(None) };
        let (values, _) = self.view_bytes(prop.values)?;
        if table.count.checked_mul(4).is_none_or(|needed| values.len() < needed) {
            return Ok(None);
        }
        Ok(Some(values.chunks_exact(4).take(table.count).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()))
    }
}

fn node_unit_id(node: &Node) -> Option<String> {
    node.extras.as_deref()?.unit_id.clone()
}

/// A mesh node reachable from the scene.
struct SceneNode {
    index: usize,
    world: Mat4,
    /// Its own unit id, or the nearest ancestor's.
    unit: Option<String>,
    /// Its own metadata. Bus stops listed on its ancestors apply to it too.
    tag: NodeTag,
}

/// The bus stops a floor GLB's scene already draws, read without inflating any mesh buffers:
/// ground and floor jobs can finish in either order. Nodes outside the scene are not drawn and do not count.
pub(crate) fn authored_bus_stops(path: &str, data: &[u8]) -> Result<Vec<String>, SceneError> {
    let reader = Reader::parse(path, data)?;
    Ok(reader.mesh_nodes()?.into_iter().flat_map(|n| n.tag.bus_stops).collect())
}

fn node_floor_ordinal(node: &Node) -> Option<i32> {
    node.extras.as_deref()?.floor_ordinal
}

fn node_bus_stops(node: &Node) -> Vec<String> {
    node.extras.as_deref().map_or_else(Vec::new, |e| e.bus_stops.clone())
}

/// Storeys spanned by one circulation feature.
#[derive(Debug, Clone, Copy)]
enum Span {
    /// Hidden as a whole once it rises above the cut.
    Flight(Band),
    /// Sliced per storey.
    Shaft,
}

fn floor_y(floors: &[FloorRef], ordinal: i64) -> Option<f32> {
    floors.iter().find(|f| i64::from(f.ordinal) == ordinal).map(|f| f.y)
}

/// The highest floor at or below `y` (the lowest floor when `y` is under all).
fn floor_at_or_below(floors: &[FloorRef], y: f32) -> f32 {
    floors.iter().rev().find(|f| f.y <= y + LEVEL_EPS).or(floors.first()).map_or(y, |f| f.y)
}

fn circulation_spans(
    reader: &Reader<'_>,
    mesh_node: usize,
    feature_count: usize,
    floors: &[FloorRef],
    kinds: &[FeatureKind],
    z_range: Option<(&[f32], &[f32])>,
) -> Vec<Span> {
    let children = &reader.gltf.nodes[mesh_node].children;
    (0..feature_count)
        .map(|f| {
            if let Some(meta) = children.get(f).and_then(|&c| reader.gltf.nodes.get(c)).and_then(|n| n.extras.as_deref()) {
                if meta.is_shaft {
                    return Span::Shaft;
                }
                if let (Some(a), Some(b)) = (meta.from_ordinal.and_then(|o| floor_y(floors, o)), meta.to_ordinal.and_then(|o| floor_y(floors, o))) {
                    return Span::Flight(Band { lo_y: a.min(b), hi_y: a.max(b) });
                }
            }
            if kinds.get(f) == Some(&FeatureKind::Shaft) {
                return Span::Shaft;
            }
            // No authored span: infer it from the feature's height range. Anything
            // under two metres tall is furniture standing on one floor.
            match z_range {
                Some((lo, hi)) if f < lo.len() && f < hi.len() => {
                    let lo_y = floor_at_or_below(floors, lo[f] + 0.3);
                    let hi_y = if hi[f] - lo[f] > 2.0 { floor_at_or_below(floors, hi[f] + 0.05).max(lo_y) } else { lo_y };
                    Span::Flight(Band { lo_y, hi_y })
                }
                _ => Span::Flight(Band { lo_y: f32::NEG_INFINITY, hi_y: f32::NEG_INFINITY }),
            }
        })
        .collect()
}

/// Decodes one GLB. `entry` only labels errors.
pub fn decode_glb(entry: &str, bytes: &[u8], options: &DecodeOptions<'_>) -> Result<DecodedGlb, SceneError> {
    let mut reader = Reader::parse(entry, bytes)?;
    let mut out = DecodedGlb::default();

    let table_views: Vec<usize> = reader
        .gltf
        .extensions
        .as_ref()
        .and_then(|e| e.structural.as_ref())
        .and_then(|s| s.property_tables.first())
        .map(|table| table.properties.iter().flat_map(|(_, p)| [Some(p.values), p.string_offsets]).flatten().collect())
        .unwrap_or_default();
    let mut z_min = None;
    let mut z_max = None;
    if let Some(table) = reader.gltf.extensions.as_ref().and_then(|e| e.structural.as_ref()).and_then(|s| s.property_tables.first()) {
        // Checked before a single id is read or invented: the count sizes every table below.
        if table.count > MAX_FEATURES {
            return Err(reader.fail(format!("property table declares {} features, more than the {MAX_FEATURES} a vertex can address", table.count)));
        }
    }
    reader.inflate(table_views.iter().copied())?;
    if let Some(table) = reader.gltf.extensions.as_ref().and_then(|e| e.structural.as_ref()).and_then(|s| s.property_tables.first()) {
        let ids = reader.strings(table, "kanizuId")?;
        let kinds = reader.strings(table, "kanizuKind")?;
        out.features.ids = ids.unwrap_or_else(|| (0..table.count).map(|i| i.to_string().into_boxed_str()).collect());
        out.features.kinds = match kinds {
            Some(kinds) => kinds.iter().map(|k| FeatureKind::parse(k)).collect(),
            None => vec![FeatureKind::Other; table.count],
        };
        z_min = reader.floats(table, "minZMeters")?;
        z_max = reader.floats(table, "maxZMeters")?;
    }
    reader.release(table_views);
    let authored_features = out.features.len();
    // Ids interned from node extras, which only a GLB without a property table has.
    let mut interned: HashMap<Box<str>, u32> = HashMap::new();

    for SceneNode { index: node_index, world, unit, tag } in reader.mesh_nodes()? {
        let mesh_index = reader.gltf.nodes[node_index].mesh.unwrap_or(usize::MAX);
        if reader.gltf.meshes.get(mesh_index).is_none() {
            return Err(reader.fail("mesh index out of range"));
        }
        let node_feature = match &unit {
            Some(unit) if authored_features == 0 => Some(out.features.intern(&mut interned, unit, FeatureKind::Unit)),
            _ => None,
        };
        let spans = match options.banding {
            Banding::Circulation { floors } => {
                Some((floors, circulation_spans(&reader, node_index, authored_features, floors, &out.features.kinds, z_min.as_deref().zip(z_max.as_deref()))))
            }
            Banding::None => None,
        };

        // The triangle primitives, with their material class and base colour.
        let mut drawn: Vec<(MaterialClass, [f32; 4], usize)> = Vec::new();
        for (k, prim) in reader.gltf.meshes[mesh_index].primitives.iter().enumerate() {
            if prim.mode.unwrap_or(MODE_TRIANGLES) != MODE_TRIANGLES {
                out.skipped_primitives += 1;
                continue;
            }
            let material = prim.material.and_then(|m| reader.gltf.materials.get(m));
            let class =
                material.map_or(MaterialClass::Matte, |m| MaterialClass::classify(m.name.as_deref(), m.alpha_mode.as_deref() == Some("BLEND"), m.unlit));
            let base_color = material.and_then(|m| m.pbr.as_ref()).and_then(|p| p.base_color_factor).unwrap_or([1.0; 4]);
            drawn.push((class, base_color, k));
        }
        let pickable = |features: &FeatureTable, f: u16| f != NO_FEATURE && (authored_features == 0 || features.kind(u32::from(f)) == FeatureKind::Unit);

        // The exporter's own layout: decoded straight into the chunks.
        let direct = match spans {
            None => direct_node(&reader, &reader.gltf.meshes[mesh_index].primitives, &drawn),
            Some(_) => None,
        };
        if let Some((frame, direct)) = direct {
            // Opaque first so each chunk has at most one opaque and one glass run.
            let direct = partition_opaque_first(direct);
            let model = world * frame.matrix();
            let mut chunker = Chunker::new(model);
            let mut pick = PickSoup { model, ..PickSoup::default() };
            for k in 0..direct.len() {
                let (class, prim) = &direct[k];
                // What the chunk this primitive opens will hold, should it open one.
                let mut fresh = (0, 0);
                for (_, next) in &direct[k..] {
                    if fresh.0 + next.count > MAX_CHUNK_VERTICES {
                        break;
                    }
                    fresh = (fresh.0 + next.count, fresh.1 + next.index_count() - next.index_count() % 3);
                }
                chunker.begin_group(class.layer(), None);
                chunker.append_direct(prim.count, prim.index_count(), fresh, |vertices, indices| {
                    prim.read(&reader, *class, vertices, indices)?;
                    if options.collect_pick {
                        let limit = prim.count;
                        for t in indices.chunks_exact(3).filter(|t| t.iter().all(|&i| usize::from(i) < limit)) {
                            let feature = vertices[usize::from(t[0])].feature[0];
                            if pickable(&out.features, feature) {
                                let p = |i: u16| {
                                    let v = &vertices[usize::from(i)];
                                    [v.position[0], v.position[1], v.position[2]]
                                };
                                pick.triangles.push([p(t[0]), p(t[1]), p(t[2])]);
                                pick.features.push(u32::from(feature));
                            }
                        }
                    }
                    Ok::<(), SceneError>(())
                })?;
            }
            out.parts.push(MeshPart { tag, chunks: chunker.finish() });
            if options.collect_pick && !pick.triangles.is_empty() {
                out.pick.push(pick);
            }
            continue;
        }

        let views = {
            let primitives = &reader.gltf.meshes[mesh_index].primitives;
            reader.views_of(drawn.iter().flat_map(|&(_, _, k)| primitives[k].attributes.iter().map(|(_, v)| *v).chain(primitives[k].indices)))
        };
        reader.inflate(views.iter().copied())?;
        let mut prims: Vec<(MaterialClass, DecodedPrimitive)> = Vec::new();
        for &(class, base_color, k) in &drawn {
            prims.push((class, decode_primitive(&reader, &reader.gltf.meshes[mesh_index].primitives[k], class, base_color, node_feature)?));
        }
        // Copied out: the inflated views are not read again.
        reader.release(views);
        // Opaque first so each chunk has at most one opaque and one glass run.
        let mut prims = partition_opaque_first(prims);

        // All primitives of a node share one model matrix, so they must share
        // one quantisation frame too.
        let frame = merged_frame(prims.iter().map(|(_, p)| p.frame));
        for (_, prim) in &mut prims {
            prim.requantise(frame);
        }
        // Banded meshes are regrouped by storey, so fold the primitives of a
        // layer into one first: bands then sort across materials and a
        // cutaway draws a single prefix of the index buffer.
        if spans.is_some() {
            let mut merged: Vec<(MaterialClass, DecodedPrimitive)> = Vec::new();
            for (class, mut prim) in prims.drain(..) {
                // Drop out-of-range triangles while the indices still refer to this
                // primitive alone: after the fold they would name a neighbour's vertices.
                prim.indices = prim.triangles().flatten().collect();
                match merged.last_mut() {
                    Some((last, into)) if last.layer() == class.layer() => {
                        // Every kept index is below `prim.vertices.len()`, so none can pass `end`.
                        let base = u32::try_from(into.vertices.len()).ok();
                        let end = base.zip(u32::try_from(prim.vertices.len()).ok()).and_then(|(base, count)| base.checked_add(count));
                        let (Some(base), Some(_)) = (base, end) else {
                            return Err(reader.fail("circulation mesh has more vertices than 32-bit indices can address"));
                        };
                        into.indices.extend(prim.indices.iter().map(|i| i + base));
                        into.vertices.extend(prim.vertices);
                    }
                    _ => merged.push((class, prim)),
                }
            }
            prims = merged;
        }
        let model = world * frame.matrix();
        let mut chunker = Chunker::new(model);
        let mut pick = PickSoup { model, ..PickSoup::default() };

        for (class, prim) in &mut prims {
            let layer = class.layer();
            match &spans {
                None => {
                    chunker.begin_group(layer, None);
                    chunker.begin_source(prim.vertices.len());
                    if !chunker.append_whole(&prim.vertices, prim.index_iter()) {
                        chunker.begin_source(prim.vertices.len());
                        for tri in prim.triangles() {
                            chunker.triangle(&prim.vertices, tri);
                        }
                    }
                }
                Some((floors, spans)) => band_primitive(&mut chunker, prim, layer, floors, spans, &model, options.palette),
            }
            if options.collect_pick {
                for [a, b, c] in prim.triangles() {
                    let v = |i: u32| &prim.vertices[i as usize];
                    let feature = v(a).feature[0];
                    if pickable(&out.features, feature) {
                        let p = |i: u32| [v(i).position[0], v(i).position[1], v(i).position[2]];
                        pick.triangles.push([p(a), p(b), p(c)]);
                        pick.features.push(u32::from(feature));
                    }
                }
            }
        }
        out.parts.push(MeshPart { tag, chunks: chunker.finish() });
        if options.collect_pick && !pick.triangles.is_empty() {
            out.pick.push(pick);
        }
    }
    Ok(out)
}

/// Where a direct primitive's vertex or index bytes are.
#[derive(Clone, Copy)]
enum Source<'a> {
    /// A compressed view, inflated straight into its destination.
    Packed { view: usize, packed: Packed<'a> },
    /// Exactly the bytes, in the BIN chunk.
    Plain(&'a [u8]),
}

impl Source<'_> {
    fn read(&self, reader: &Reader<'_>, out: &mut [u8]) -> Result<(), SceneError> {
        match self {
            Self::Packed { view, packed } => packed.decode_into(out).map_err(|e| reader.fail(format!("bufferView {view}: {e}"))),
            Self::Plain(bytes) => {
                out.copy_from_slice(bytes);
                Ok(())
            }
        }
    }
}

/// A primitive the exporter wrote in the shared vertex layout: `SHORT`
/// positions, normalised `BYTE` normals, normalised `UNSIGNED_BYTE × 4`
/// colours and `UNSIGNED_SHORT` feature ids interleaved in one 20-byte view
/// of exactly its vertices, `UNSIGNED_SHORT` indices, and no more vertices
/// than one chunk holds. Its bytes are the chunk's bytes but for the two pad
/// lanes and the material class, so it is decoded straight into a chunk.
struct DirectPrim<'a> {
    count: usize,
    vertices: Source<'a>,
    /// `None`: unindexed.
    indices: Option<(Source<'a>, usize)>,
    /// The position accessor's `normalized`, which sets the quantisation frame.
    normalized: bool,
}

impl DirectPrim<'_> {
    fn index_count(&self) -> usize {
        self.indices.as_ref().map_or(self.count, |&(_, count)| count)
    }

    /// Fills the primitive's vertices and its own (not yet rebased) indices.
    fn read(&self, reader: &Reader<'_>, class: MaterialClass, vertices: &mut [Vertex], indices: &mut [u16]) -> Result<(), SceneError> {
        self.vertices.read(reader, bytemuck::cast_slice_mut(vertices))?;
        for v in vertices.iter_mut() {
            v.position[3] = 0;
            v.normal[3] = 0;
            v.feature[1] = class as u16;
        }
        match &self.indices {
            Some((source, _)) => source.read(reader, bytemuck::cast_slice_mut(indices))?,
            None => indices.iter_mut().enumerate().for_each(|(i, index)| *index = i as u16),
        }
        Ok(())
    }
}

/// The layout of `prim` when it is the exporter's own; see [`DirectPrim`].
fn direct_prim<'a>(reader: &Reader<'a>, prim: &Primitive) -> Option<DirectPrim<'a>> {
    let accessor = |name: &str| reader.gltf.accessors.get(prim.attr(name)?);
    let (position, normal, color, feature) = (accessor("POSITION")?, accessor("NORMAL")?, accessor("COLOR_0")?, accessor("_FEATURE_ID_0")?);
    let (count, view) = (position.count, position.buffer_view?);
    // (accessor, componentType, type, byteOffset, normalized if it matters)
    let lanes =
        [(position, 5122, "VEC3", 0, None), (normal, 5120, "VEC3", 8, Some(true)), (color, 5121, "VEC4", 12, Some(true)), (feature, 5123, "SCALAR", 16, None)];
    let interleaved = lanes.iter().all(|(a, component, kind, offset, normalized)| {
        a.buffer_view == Some(view)
            && a.component_type == *component
            && a.kind == *kind
            && a.byte_offset == *offset
            && a.count == count
            && normalized.is_none_or(|n| a.normalized == n)
    });
    if !interleaved || count > MAX_CHUNK_VERTICES || reader.gltf.buffer_views.get(view)?.byte_stride != Some(VERTEX_STRIDE) {
        return None;
    }
    // Exactly `count` elements of `size` bytes, compressed or plain.
    let exact = |view: usize, size: usize, count: usize, modes: &[meshopt::Mode]| -> Option<Source<'a>> {
        let bytes = count.checked_mul(size)?;
        match reader.packed.get(view)?.as_ref() {
            Some(packed) => {
                (packed.stride == size && packed.count == count && modes.contains(&packed.mode)).then_some(Source::Packed { view, packed: *packed })
            }
            None => {
                let plain = reader.gltf.buffer_views.get(view)?;
                (plain.buffer == 0 && plain.byte_length >= bytes)
                    .then(|| reader.bin.get(plain.byte_offset..plain.byte_offset.checked_add(bytes)?))
                    .flatten()
                    .map(Source::Plain)
            }
        }
    };
    let vertices = exact(view, VERTEX_STRIDE, count, &[meshopt::Mode::Attributes])?;
    let indices = match prim.indices {
        None => None,
        Some(index) => {
            let a = reader.gltf.accessors.get(index)?;
            let view = a.buffer_view?;
            let stride = reader.gltf.buffer_views.get(view)?.byte_stride.unwrap_or(0);
            if a.component_type != 5123 || a.kind != "SCALAR" || a.byte_offset != 0 || !(stride == 0 || stride == 2) {
                return None;
            }
            let packed_ok = reader.packed.get(view)?.as_ref().is_none_or(|p| p.filter == meshopt::Filter::None);
            Some((exact(view, 2, a.count, &[meshopt::Mode::Triangles, meshopt::Mode::Indices]).filter(|_| packed_ok)?, a.count))
        }
    };
    Some(DirectPrim { count, vertices, indices, normalized: position.normalized })
}

/// The quantisation frame and the primitives of a node whose triangle
/// primitives are all [direct](DirectPrim) and share one frame; `None`
/// otherwise, and the node takes the general path.
fn direct_node<'a>(
    reader: &Reader<'a>,
    primitives: &[Primitive],
    drawn: &[(MaterialClass, [f32; 4], usize)],
) -> Option<(Frame, Vec<(MaterialClass, DirectPrim<'a>)>)> {
    let prims: Vec<(MaterialClass, DirectPrim<'a>)> =
        drawn.iter().map(|&(class, _, k)| Some((class, direct_prim(reader, &primitives[k])?))).collect::<Option<_>>()?;
    let normalized = prims.first()?.1.normalized;
    if prims.iter().any(|(_, p)| p.normalized != normalized) {
        return None;
    }
    // Non-normalised SHORT stores integer units; the GPU always reads snorm.
    Some((Frame { center: Vec3::ZERO, half: if normalized { 1.0 } else { 32_767.0 } }, prims))
}

/// How a primitive's stored positions map to mesh-local units:
/// `local = center + half * snorm`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Frame {
    center: Vec3,
    half: f32,
}

impl Frame {
    const UNIT: Self = Self { center: Vec3::ZERO, half: 1.0 };

    fn matrix(self) -> Mat4 {
        Mat4::translation(self.center) * Mat4::scale(Vec3::splat(self.half))
    }
}

fn merged_frame(mut frames: impl Iterator<Item = Frame>) -> Frame {
    let Some(first) = frames.next() else { return Frame::UNIT };
    let (mut lo, mut hi) = (first.center - Vec3::splat(first.half), first.center + Vec3::splat(first.half));
    let mut same = true;
    for f in frames {
        same &= f == first;
        lo = lo.min(f.center - Vec3::splat(f.half));
        hi = hi.max(f.center + Vec3::splat(f.half));
    }
    if same {
        return first;
    }
    let e = hi - lo;
    Frame { center: (lo + hi) * 0.5, half: (e.x.max(e.y).max(e.z) * 0.5).max(1e-6) }
}

struct DecodedPrimitive {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    frame: Frame,
}

impl DecodedPrimitive {
    fn index_iter(&self) -> impl ExactSizeIterator<Item = u32> + '_ {
        self.indices.iter().copied()
    }

    fn triangles(&self) -> impl Iterator<Item = [u32; 3]> + '_ {
        let limit = self.vertices.len() as u32;
        self.indices.chunks_exact(3).filter(move |t| t.iter().all(|&i| i < limit)).map(|t| [t[0], t[1], t[2]])
    }

    /// Re-expresses positions in another quantisation frame (no-op when equal).
    fn requantise(&mut self, to: Frame) {
        if self.frame == to {
            return;
        }
        let from = self.frame;
        let inv = 1.0 / to.half;
        for v in &mut self.vertices {
            let p = (from.center + snorm_position(v.position) * from.half - to.center) * inv;
            v.position = [quantize_snorm16(p.x), quantize_snorm16(p.y), quantize_snorm16(p.z), 0];
        }
        self.frame = to;
    }
}

fn decode_primitive(
    reader: &Reader<'_>,
    prim: &Primitive,
    class: MaterialClass,
    base_color: [f32; 4],
    node_feature: Option<u32>,
) -> Result<DecodedPrimitive, SceneError> {
    let position = reader.accessor(prim.attr("POSITION").ok_or_else(|| reader.fail("primitive has no POSITION"))?)?;
    if position.comps != 3 {
        return Err(reader.fail("POSITION must be VEC3"));
    }
    let count = position.count;
    let attribute = |name: &str| -> Result<Option<View<'_>>, SceneError> {
        match prim.attr(name) {
            Some(index) => {
                let view = reader.accessor(index)?;
                if view.count < count {
                    return Err(reader.fail(format!("{name} has fewer elements than POSITION")));
                }
                Ok(Some(view))
            }
            None => Ok(None),
        }
    };
    let normal = attribute("NORMAL")?.filter(|v| v.comps == 3);
    let color = attribute("COLOR_0")?.filter(|v| v.comps >= 3);
    let feature = attribute("_FEATURE_ID_0")?;

    let default_feature = node_feature.map_or(NO_FEATURE, |f| f.min(u32::from(NO_FEATURE)) as u16);
    let q8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let default_color = [q8(base_color[0]), q8(base_color[1]), q8(base_color[2]), q8(base_color[3])];
    let mut vertices = vec![Vertex { position: [0; 4], normal: [0; 4], color: default_color, feature: [default_feature, class as u16] }; count];

    // POSITION
    let frame = if position.comp == Comp::I16 {
        for (i, v) in vertices.iter_mut().enumerate() {
            let b = position.at(i);
            v.position = [i16::from_le_bytes([b[0], b[1]]), i16::from_le_bytes([b[2], b[3]]), i16::from_le_bytes([b[4], b[5]]), 0];
        }
        // Non-normalised SHORT stores integer units; the GPU always reads snorm.
        Frame { center: Vec3::ZERO, half: if position.normalized { 1.0 } else { 32_767.0 } }
    } else {
        let read = |i: usize| vec3(position.f32(i, 0), position.f32(i, 1), position.f32(i, 2));
        let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
        for i in 0..count {
            let p = read(i);
            if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
                return Err(reader.fail("POSITION contains a non-finite value"));
            }
            lo = lo.min(p);
            hi = hi.max(p);
        }
        let frame = if count == 0 {
            Frame::UNIT
        } else {
            let e = hi - lo;
            Frame { center: (lo + hi) * 0.5, half: (e.x.max(e.y).max(e.z) * 0.5).max(1e-6) }
        };
        let inv = 1.0 / frame.half;
        for (i, v) in vertices.iter_mut().enumerate() {
            let p = (read(i) - frame.center) * inv;
            v.position = [quantize_snorm16(p.x), quantize_snorm16(p.y), quantize_snorm16(p.z), 0];
        }
        frame
    };

    // NORMAL
    match normal {
        Some(n) if n.comp == Comp::I8 && n.normalized => {
            for (i, v) in vertices.iter_mut().enumerate() {
                let b = n.at(i);
                v.normal = [b[0] as i8, b[1] as i8, b[2] as i8, 0];
            }
        }
        Some(n) => {
            for (i, v) in vertices.iter_mut().enumerate() {
                v.normal = quantize_normal(vec3(n.f32(i, 0), n.f32(i, 1), n.f32(i, 2)).normalize_or(vec3(0.0, 0.0, 1.0)));
            }
        }
        None => {}
    }

    // COLOR_0 (linear RGB[A])
    if let Some(c) = color {
        if c.comp == Comp::U8 && c.normalized && c.comps == 4 {
            for (i, v) in vertices.iter_mut().enumerate() {
                let b = c.at(i);
                v.color = [b[0], b[1], b[2], b[3]];
            }
        } else {
            let float = View { normalized: c.normalized || c.comp == Comp::F32, ..c };
            for (i, v) in vertices.iter_mut().enumerate() {
                let a = if c.comps == 4 { float.f32(i, 3) } else { 1.0 };
                v.color = [q8(float.f32(i, 0)), q8(float.f32(i, 1)), q8(float.f32(i, 2)), q8(a)];
            }
        }
    }

    // _FEATURE_ID_0
    if let Some(f) = feature {
        if f.comp == Comp::U16 {
            for (i, v) in vertices.iter_mut().enumerate() {
                let b = f.at(i);
                v.feature[0] = u16::from_le_bytes([b[0], b[1]]);
            }
        } else {
            for (i, v) in vertices.iter_mut().enumerate() {
                v.feature[0] = f.u32(i).min(u32::from(NO_FEATURE)) as u16;
            }
        }
    }

    // Indices
    let indices: Vec<u32> = match prim.indices {
        Some(index) => {
            let view = reader.accessor(index)?;
            if view.comps != 1 || view.comp == Comp::F32 {
                return Err(reader.fail("indices must be an unsigned integer SCALAR accessor"));
            }
            match view.comp {
                Comp::U16 if view.stride == 2 => view.data[..view.count * 2].chunks_exact(2).map(|b| u32::from(u16::from_le_bytes([b[0], b[1]]))).collect(),
                Comp::U32 if view.stride == 4 => view.data[..view.count * 4].chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect(),
                _ => (0..view.count).map(|i| view.u32(i)).collect(),
            }
        }
        None => (0..count as u32).collect(),
    };

    let mut prim = DecodedPrimitive { vertices, indices, frame };
    if normal.is_none() {
        compute_normals(&mut prim);
    }
    Ok(prim)
}

/// Area-weighted vertex normals for sources that ship none.
fn compute_normals(prim: &mut DecodedPrimitive) {
    let mut acc = vec![Vec3::ZERO; prim.vertices.len()];
    let tris: Vec<[u32; 3]> = prim.triangles().collect();
    for [a, b, c] in tris {
        let p = |i: u32| snorm_position(prim.vertices[i as usize].position);
        let n = (p(b) - p(a)).cross(p(c) - p(a));
        for i in [a, b, c] {
            acc[i as usize] += n;
        }
    }
    for (v, n) in prim.vertices.iter_mut().zip(acc) {
        v.normal = quantize_normal(n.normalize_or(vec3(0.0, 0.0, 1.0)));
    }
}

/// Routes a circulation primitive's triangles into storey bands, slicing
/// elevator shafts at every floor plane they cross and capping each slice.
fn band_primitive(chunker: &mut Chunker, prim: &mut DecodedPrimitive, layer: Layer, floors: &[FloorRef], spans: &[Span], model: &Mat4, palette: &Palette) {
    let (row, d) = model.row_y();
    let world_y = |v: &Vertex| row.dot(snorm_position(v.position)) + d;
    let band_index = |y: f32| floors.iter().rposition(|f| f.y <= y + LEVEL_EPS).unwrap_or(0);

    let mut groups: Vec<(Band, Vec<[u32; 3]>)> = Vec::new();
    let mut slot: HashMap<(u32, u32), usize> = HashMap::new();
    let mut group_of = |band: Band, groups: &mut Vec<(Band, Vec<[u32; 3]>)>| -> usize {
        *slot.entry((band.lo_y.to_bits(), band.hi_y.to_bits())).or_insert_with(|| {
            groups.push((band, Vec::new()));
            groups.len() - 1
        })
    };
    // (feature, band) → cut points on the band's upper plane, for capping.
    let mut caps: HashMap<(u16, usize), Vec<u32>> = HashMap::new();

    let triangles: Vec<[u32; 3]> = prim.triangles().collect();
    for tri in triangles {
        let feature = prim.vertices[tri[0] as usize].feature[0];
        match spans.get(usize::from(feature)).copied().unwrap_or(Span::Flight(Band { lo_y: f32::NEG_INFINITY, hi_y: f32::NEG_INFINITY })) {
            Span::Flight(band) => {
                let g = group_of(band, &mut groups);
                groups[g].1.push(tri);
            }
            Span::Shaft if floors.is_empty() => {
                let g = group_of(Band::storey(f32::NEG_INFINITY), &mut groups);
                groups[g].1.push(tri);
            }
            Span::Shaft => {
                let ys = tri.map(|i| world_y(&prim.vertices[i as usize]));
                let lo = band_index(ys[0].min(ys[1]).min(ys[2]) + 2.0 * LEVEL_EPS);
                let hi = band_index(ys[0].max(ys[1]).max(ys[2]) - 2.0 * LEVEL_EPS).max(lo);
                if lo == hi {
                    let g = group_of(Band::storey(floors[lo].y), &mut groups);
                    groups[g].1.push(tri);
                    continue;
                }
                for band in lo..=hi {
                    let floor = if band == lo { f32::NEG_INFINITY } else { floors[band].y };
                    let ceiling = if band == hi { f32::INFINITY } else { floors[band + 1].y };
                    let polygon = clip_slab(&mut prim.vertices, tri, &world_y, floor, ceiling);
                    if polygon.len() < 3 {
                        continue;
                    }
                    let g = group_of(Band::storey(floors[band].y), &mut groups);
                    for k in 1..polygon.len() - 1 {
                        groups[g].1.push([polygon[0], polygon[k], polygon[k + 1]]);
                    }
                    if band != hi {
                        let on_plane = polygon.iter().filter(|&&i| (world_y(&prim.vertices[i as usize]) - ceiling).abs() < 0.05);
                        caps.entry((feature, band)).or_default().extend(on_plane);
                    }
                }
            }
        }
    }

    // Close every slice with a lid so a cut shaft reads as a solid block.
    if layer == Layer::Opaque {
        let up_local = vec3(row.x, row.y, row.z).normalize_or(vec3(0.0, 0.0, 1.0));
        let normal = quantize_normal(up_local);
        let color = palette.shaft_cap_base.vertex();
        let mut cap_keys: Vec<_> = caps.keys().copied().collect();
        knz_core::sort::shell_sort(&mut cap_keys);
        for key in cap_keys {
            let points = &caps[&key];
            let world: Vec<[f32; 2]> = points
                .iter()
                .map(|&i| {
                    let p = model.transform_point(snorm_position(prim.vertices[i as usize].position));
                    [p.x, p.z]
                })
                .collect();
            let hull = convex_hull(&world);
            if hull.len() < 3 {
                continue;
            }
            let lid: Vec<u32> = hull
                .iter()
                .map(|&h| {
                    let src = prim.vertices[points[h] as usize];
                    prim.vertices.push(Vertex { normal, color, feature: [key.0, MaterialClass::Matte as u16], ..src });
                    (prim.vertices.len() - 1) as u32
                })
                .collect();
            let g = group_of(Band::storey(floors[key.1].y), &mut groups);
            // The hull is counter-clockwise in (x, z), which is clockwise seen
            // from above: reverse the fan so the lid faces up.
            for k in 1..lid.len() - 1 {
                groups[g].1.push([lid[0], lid[k + 1], lid[k]]);
            }
        }
    }

    knz_core::sort::shell_sort_by(&mut groups, |a, b| a.0.hi_y.total_cmp(&b.0.hi_y).then(a.0.lo_y.total_cmp(&b.0.lo_y)));
    chunker.begin_source(prim.vertices.len());
    for (band, tris) in &groups {
        chunker.begin_group(layer, Some(*band));
        for tri in tris {
            chunker.triangle(&prim.vertices, *tri);
        }
    }
}

/// Stable O(N) partition placing `Layer::Opaque` primitives before `Layer::Glass`.
fn partition_opaque_first<T>(items: Vec<(MaterialClass, T)>) -> Vec<(MaterialClass, T)> {
    let mut opaque = Vec::with_capacity(items.len());
    let mut glass = Vec::new();
    for item in items {
        if item.0.layer() == Layer::Opaque {
            opaque.push(item);
        } else {
            glass.push(item);
        }
    }
    opaque.extend(glass);
    opaque
}

/// Clips a triangle to `floor <= y <= ceiling`. New vertices are appended to
/// `vertices`; the returned polygon keeps the triangle's winding.
fn clip_slab(vertices: &mut Vec<Vertex>, tri: [u32; 3], world_y: &impl Fn(&Vertex) -> f32, floor: f32, ceiling: f32) -> Vec<u32> {
    let mut polygon: Vec<u32> = tri.to_vec();
    for (plane, keep_above) in [(floor, true), (ceiling, false)] {
        if !plane.is_finite() || polygon.is_empty() {
            continue;
        }
        let inside = |y: f32| if keep_above { y >= plane - 1e-4 } else { y <= plane + 1e-4 };
        let mut next = Vec::with_capacity(polygon.len() + 2);
        for k in 0..polygon.len() {
            let (ia, ib) = (polygon[k], polygon[(k + 1) % polygon.len()]);
            let (ya, yb) = (world_y(&vertices[ia as usize]), world_y(&vertices[ib as usize]));
            if inside(ya) {
                next.push(ia);
            }
            if inside(ya) != inside(yb) {
                let t = ((plane - ya) / (yb - ya)).clamp(0.0, 1.0);
                let (a, b) = (vertices[ia as usize], vertices[ib as usize]);
                let lerp16 = |x: i16, y: i16| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as i16;
                let lerp8 = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
                vertices.push(Vertex {
                    position: [lerp16(a.position[0], b.position[0]), lerp16(a.position[1], b.position[1]), lerp16(a.position[2], b.position[2]), 0],
                    normal: a.normal,
                    color: [lerp8(a.color[0], b.color[0]), lerp8(a.color[1], b.color[1]), lerp8(a.color[2], b.color[2]), lerp8(a.color[3], b.color[3])],
                    feature: a.feature,
                });
                next.push((vertices.len() - 1) as u32);
            }
        }
        polygon = next;
    }
    polygon
}

/// Andrew's monotone chain; returns indices into `points`, counter-clockwise.
fn convex_hull(points: &[[f32; 2]]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..points.len()).collect();
    knz_core::sort::shell_sort_by(&mut order, |&a, &b| points[a][0].total_cmp(&points[b][0]).then(points[a][1].total_cmp(&points[b][1])).then(a.cmp(&b)));
    order.dedup_by(|a, b| (points[*a][0] - points[*b][0]).abs() < 1e-3 && (points[*a][1] - points[*b][1]).abs() < 1e-3);
    if order.len() < 3 {
        return order;
    }
    let cross = |o: usize, a: usize, b: usize| {
        (points[a][0] - points[o][0]) * (points[b][1] - points[o][1]) - (points[a][1] - points[o][1]) * (points[b][0] - points[o][0])
    };
    let mut hull: Vec<usize> = Vec::with_capacity(order.len() * 2);
    for pass in 0..2 {
        let start = hull.len();
        let iter: Box<dyn Iterator<Item = &usize>> = if pass == 0 { Box::new(order.iter()) } else { Box::new(order.iter().rev()) };
        for &i in iter {
            while hull.len() >= start + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], i) <= 1e-6 {
                hull.pop();
            }
            hull.push(i);
        }
        hull.pop();
    }
    hull
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_truncated_and_foreign_containers() {
        let opts = DecodeOptions::default();
        assert!(matches!(decode_glb("x.glb", b"", &opts), Err(SceneError::Glb { .. })));
        assert!(matches!(decode_glb("x.glb", b"glTF\x02\0\0\0\x14\0\0\0\xff\xff\xff\x7fJSON", &opts), Err(SceneError::Glb { .. })));
        assert!(matches!(decode_glb("x.glb", &[0u8; 64], &opts), Err(SceneError::Glb { .. })));
    }

    #[test]
    fn compressed_views_share_one_inflation_budget() {
        // Three views of 40 zero bytes each, every one a valid 57-byte stream.
        let stream = meshopt::encode::attributes(&[0u8; 40], 20);
        let bin: Vec<u8> = stream.iter().copied().cycle().take(stream.len() * 3).collect();
        let views: Vec<BufferView> = (0..3)
            .map(|i| {
                let packed = serde_json::json!({ "buffer": 0, "byteOffset": i * stream.len(), "byteLength": stream.len(), "byteStride": 20, "count": 2, "mode": "ATTRIBUTES" });
                let raw = serde_json::to_vec(&serde_json::json!({ "buffer": 1, "byteLength": 40, "extensions": { "EXT_meshopt_compression": packed } })).unwrap();
                parse_buffer_view(&mut jv::JsonSlice::new(&raw)).unwrap()
            })
            .collect();
        let inflated = inflate_views("x.glb", &views, &bin, 120).unwrap();
        assert!(inflated.iter().all(|v| v.as_deref() == Some(&[0u8; 40][..])));
        match inflate_views("x.glb", &views, &bin, 119) {
            Err(SceneError::Glb { reason, .. }) => assert!(reason.starts_with("bufferView 2:") && reason.contains("exceeds"), "{reason}"),
            other => panic!("expected the third view to exhaust the budget, got {other:?}"),
        }
    }

    #[test]
    fn hull_of_a_square_with_interior_points() {
        let pts = [[0.0, 0.0], [1.0, 0.0], [0.5, 0.5], [1.0, 1.0], [0.0, 1.0], [0.2, 0.7]];
        let hull = convex_hull(&pts);
        assert_eq!(hull.len(), 4);
        assert!(!hull.contains(&2) && !hull.contains(&5));
    }

    #[test]
    fn intern_preserving_prefix_maps_missing_and_overflow_pick_features_to_no_feature() {
        // Prefix fills MAX_FEATURES - 1 slots so only one new incoming id fits; the second overflows to NO_FEATURE.
        let prefix_ids: Vec<Box<str>> = (0..MAX_FEATURES - 1).map(|i| format!("p{i}").into_boxed_str()).collect();
        let prefix = FeatureTable { ids: prefix_ids, kinds: vec![FeatureKind::Unit; MAX_FEATURES - 1] };
        let incoming = FeatureTable { ids: vec!["p0".into(), "new-fits".into(), "new-overflow".into()], kinds: vec![FeatureKind::Unit; 3] };
        let mut chunks = Vec::new();
        let mut soups = vec![PickSoup {
            model: Mat4::IDENTITY,
            triangles: vec![[[0; 3]; 3]; 4],
            // 0 -> p0 (0), 1 -> new-fits (MAX_FEATURES - 1), 2 -> overflow (NO_FEATURE), 99 -> missing (NO_FEATURE)
            features: vec![0, 1, 2, 99],
        }];
        let merged = FeatureTable::intern_preserving_prefix(&prefix, incoming, &mut chunks, &mut soups);
        assert_eq!(merged.len(), MAX_FEATURES);
        assert_eq!(soups[0].features, vec![0, (MAX_FEATURES - 1) as u32, u32::from(NO_FEATURE), u32::from(NO_FEATURE)]);
    }
}
