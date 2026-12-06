//! GLB decoder against synthetic meshes in every supported layout.

use knz_scene::glb::{decode_glb, Banding, DecodeOptions, FeatureKind, FloorRef};
use knz_scene::math::{vec3, Vec3};
use knz_scene::mesh::{snorm_position, Layer, MaterialClass, MeshChunk, TriSoup, MAX_CHUNK_VERTICES, NO_FEATURE};
use knz_scene::palette::Palette;
use knz_scene::testkit::{glb_container, GlbAuthor, GlbEncoding};
use knz_scene::SceneError;
use serde_json::{json, Value};

const TILE: [u8; 4] = [200, 40, 30, 255];
const WALL: [u8; 4] = [246, 237, 220, 255];
const PANE: [u8; 4] = [120, 180, 200, 110];

/// A floor tile (a pickable unit), a wall on it and a glass pane.
fn sample(encoding: GlbEncoding) -> GlbAuthor {
    let mut author = GlbAuthor::new(encoding);
    let mut soup = TriSoup::new();
    soup.feature = author.feature("unit-tile", "unit");
    soup.quad(vec3(-8.0, 3.0, 6.0), vec3(8.0, 3.0, 6.0), vec3(8.0, 3.0, -6.0), vec3(-8.0, 3.0, -6.0), TILE, MaterialClass::Matte);
    soup.feature = author.feature("wall-1", "wall");
    soup.aabb(vec3(-8.0, 3.0, -6.0), vec3(8.0, 6.0, -5.7), WALL, WALL, MaterialClass::Paper);
    soup.feature = author.feature("guard-1", "guard");
    soup.quad_two_sided(vec3(-8.0, 3.0, 6.0), vec3(8.0, 3.0, 6.0), vec3(8.0, 4.1, 6.0), vec3(-8.0, 4.1, 6.0), PANE, MaterialClass::Glass);
    author.node(json!({ "kanizu": { "ordinal": 1, "tpM": 3.0 } }), soup);
    author
}

fn world_vertices(chunk: &MeshChunk) -> impl Iterator<Item = (Vec3, Vec3, [u8; 4], [u16; 2])> + '_ {
    chunk.vertices.iter().map(|v| {
        let n = vec3(f32::from(v.normal[0]), f32::from(v.normal[1]), f32::from(v.normal[2]));
        (chunk.model.transform_point(snorm_position(v.position)), chunk.model.normal_matrix().transform_vector(n).normalize_or(Vec3::ZERO), v.color, v.feature)
    })
}

fn json_chunk(glb: &[u8]) -> Value {
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    serde_json::from_slice(&glb[20..20 + len]).unwrap()
}

#[test]
fn every_layout_decodes_to_the_same_normalised_mesh() {
    for encoding in [GlbEncoding::Quantized, GlbEncoding::Interleaved, GlbEncoding::Float] {
        let glb = sample(encoding).build();
        let decoded = decode_glb("3d/floors/sample.glb", &glb, &DecodeOptions::default()).unwrap();
        assert_eq!(decoded.skipped_primitives, 0);
        assert_eq!(decoded.parts.len(), 1, "{encoding:?}");
        assert_eq!(decoded.parts[0].tag.floor_ordinal, Some(1));
        assert_eq!(decoded.features.ids.iter().map(|s| &**s).collect::<Vec<_>>(), ["unit-tile", "wall-1", "guard-1"]);
        assert_eq!(decoded.features.kinds, [FeatureKind::Unit, FeatureKind::Wall, FeatureKind::Guard]);

        let chunks = &decoded.parts[0].chunks;
        assert_eq!(chunks.len(), 1);
        let chunk = &chunks[0];
        // 2 tile + 12 wall + 4 glass triangles; opaque first, glass last.
        assert_eq!(chunk.triangle_count(), 18, "{encoding:?}");
        assert_eq!(chunk.groups.iter().map(|g| (g.layer, g.count)).collect::<Vec<_>>(), [(Layer::Opaque, 42), (Layer::Glass, 12)]);
        // Z-up → Y-up and dequantisation land the mesh where it was authored, to the centimetre.
        let (lo, hi) = (chunk.bounds.min, chunk.bounds.max);
        for (got, want) in [(lo.x, -8.0), (lo.y, 3.0), (lo.z, -6.0), (hi.x, 8.0), (hi.y, 6.0), (hi.z, 6.0)] {
            assert!((got - want).abs() < 0.01, "{encoding:?}: bounds {lo:?} .. {hi:?}");
        }
        for (position, normal, color, feature) in world_vertices(chunk) {
            match feature[0] {
                0 => {
                    assert!((position.y - 3.0).abs() < 0.01 && normal.y > 0.99, "{encoding:?}: tile {position:?} {normal:?}");
                    assert_eq!((color, feature[1]), (TILE, MaterialClass::Matte as u16));
                }
                1 => {
                    assert!(position.z < -5.69 && position.y > 2.99, "{encoding:?}: wall {position:?}");
                    assert_eq!((color, feature[1]), (WALL, MaterialClass::Paper as u16));
                }
                2 => {
                    assert!((position.z - 6.0).abs() < 0.01 && normal.z.abs() > 0.99, "{encoding:?}: pane {position:?} {normal:?}");
                    // Float colours carry no alpha: opaque is assumed.
                    let alpha = if encoding == GlbEncoding::Float { 255 } else { PANE[3] };
                    assert_eq!((color, feature[1]), ([PANE[0], PANE[1], PANE[2], alpha], MaterialClass::Glass as u16));
                }
                other => panic!("unexpected feature {other}"),
            }
        }
    }
}

/// `KHR_mesh_quantization` exporters put a different scale on every axis of
/// the dequantisation node; normals have to go through its inverse-transpose.
#[test]
fn normals_cross_a_per_axis_dequantisation_scale_through_the_inverse_transpose() {
    // A quad on the plane `y = z` of the quantised cube, 8-byte position and 4-byte normal strides.
    let corners: [[i16; 3]; 4] = [[-32767, -32767, -32767], [32767, -32767, -32767], [32767, 32767, 32767], [-32767, 32767, 32767]];
    let mut bin = Vec::new();
    for c in corners {
        bin.extend(c.iter().flat_map(|v| v.to_le_bytes()));
        bin.extend([0, 0]);
    }
    // Perpendicular to that plane in mesh-local space: (0, 1, -1) / √2.
    for _ in corners {
        bin.extend([0i8, 90, -90, 0].map(|v| v as u8));
    }
    bin.extend([0u16, 2, 1, 0, 3, 2].iter().flat_map(|v| v.to_le_bytes()));
    let turn = std::f32::consts::FRAC_1_SQRT_2;
    let gltf = json!({
        "asset": { "version": "2.0" },
        "extensionsUsed": ["KHR_mesh_quantization"],
        "extensionsRequired": ["KHR_mesh_quantization"],
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        // A quarter turn about +Y after a 50 × 2 × 10 m dequantisation scale.
        "nodes": [{ "mesh": 0, "translation": [10.0, 3.0, -4.0], "rotation": [0.0, turn, 0.0, turn], "scale": [50.0, 2.0, 10.0] }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0, "NORMAL": 1 }, "indices": 2 }] }],
        "buffers": [{ "byteLength": bin.len() }],
        "bufferViews": [
            { "buffer": 0, "byteOffset": 0, "byteLength": 32, "byteStride": 8 },
            { "buffer": 0, "byteOffset": 32, "byteLength": 16, "byteStride": 4 },
            { "buffer": 0, "byteOffset": 48, "byteLength": 12 }
        ],
        "accessors": [
            { "bufferView": 0, "componentType": 5122, "normalized": true, "count": 4, "type": "VEC3" },
            { "bufferView": 1, "componentType": 5120, "normalized": true, "count": 4, "type": "VEC3" },
            { "bufferView": 2, "componentType": 5123, "count": 6, "type": "SCALAR" }
        ]
    });
    let decoded = decode_glb("3d/floors/ramp.glb", &glb_container(&gltf, &bin), &DecodeOptions::default()).unwrap();
    let chunk = &decoded.parts[0].chunks[0];
    let world: Vec<(Vec3, Vec3)> = world_vertices(chunk).map(|(position, normal, ..)| (position, normal)).collect();
    assert_eq!(world.len(), 4);
    // The corner at (+1, +1, +1) lands at T + R · (50, 2, 10).
    assert!(world.iter().any(|(p, _)| (*p - vec3(20.0, 5.0, -54.0)).length() < 0.01), "{world:?}");
    // The world-space ramp runs 100 m × (4 m up over 20 m): its normal is (-1, 5, 0) / √26.
    let want = vec3(-1.0, 5.0, 0.0) * (1.0 / 26.0f32.sqrt());
    let p = |i: u16| world[usize::from(i)].0;
    for tri in chunk.indices.chunks_exact(3) {
        let face = (p(tri[1]) - p(tri[0])).cross(p(tri[2]) - p(tri[0])).normalize_or(Vec3::ZERO);
        assert!((face - want).length() < 1e-3, "the winding survives the transform: {face:?}");
    }
    for (_, normal) in &world {
        assert!((*normal - want).length() < 1e-4, "{normal:?}");
    }
    // The model matrix alone would have leaned the normal along the long axis instead.
    let naive = chunk.model.transform_vector(vec3(0.0, 1.0, -1.0)).normalize_or(Vec3::ZERO);
    assert!((naive - vec3(-5.0, 1.0, 0.0) * (1.0 / 26.0f32.sqrt())).length() < 1e-4 && naive.dot(want) < 0.4, "{naive:?}");
}

#[test]
fn interleaved_layout_is_one_twenty_byte_view() {
    let gltf = json_chunk(&sample(GlbEncoding::Interleaved).build());
    let prim = &gltf["meshes"][0]["primitives"][0];
    let accessor = |name: &str| &gltf["accessors"][prim["attributes"][name].as_u64().unwrap() as usize];
    let view = accessor("POSITION")["bufferView"].as_u64().unwrap();
    assert_eq!(gltf["bufferViews"][view as usize]["byteStride"], 20);
    for (name, offset, component) in [("POSITION", 0, 5122), ("NORMAL", 8, 5120), ("COLOR_0", 12, 5121), ("_FEATURE_ID_0", 16, 5123)] {
        assert_eq!(accessor(name)["bufferView"], view);
        assert_eq!(accessor(name)["byteOffset"], offset);
        assert_eq!(accessor(name)["componentType"], component);
    }
    assert_eq!(knz_scene::mesh::VERTEX_OFFSETS, [0, 8, 12, 16]);
    assert_eq!(std::mem::size_of::<knz_scene::mesh::Vertex>(), 20);
}

#[test]
fn idx32_primitives_are_rechunked_to_idx16() {
    let mut author = GlbAuthor::new(GlbEncoding::Quantized);
    let mut soup = TriSoup::new();
    soup.feature = author.feature("unit-big", "unit");
    // 150 × 150 quads: 90,000 vertices, 45,000 triangles in one primitive.
    for i in 0..150 {
        for j in 0..150 {
            let (x, z) = (i as f32, j as f32);
            soup.quad(vec3(x, 0.0, z + 0.9), vec3(x + 0.9, 0.0, z + 0.9), vec3(x + 0.9, 0.0, z), vec3(x, 0.0, z), TILE, MaterialClass::Matte);
        }
    }
    author.node(Value::Null, soup);
    let glb = author.build();
    let gltf = json_chunk(&glb);
    let indices = gltf["meshes"][0]["primitives"][0]["indices"].as_u64().unwrap() as usize;
    assert_eq!(gltf["accessors"][indices]["componentType"], 5125, "the fixture must exercise IDX32");

    let decoded = decode_glb("big.glb", &glb, &DecodeOptions { collect_pick: true, ..DecodeOptions::default() }).unwrap();
    let chunks = &decoded.parts[0].chunks;
    assert!(chunks.len() >= 2, "90k vertices cannot fit one IDX16 chunk");
    assert_eq!(chunks.iter().map(MeshChunk::triangle_count).sum::<usize>(), 45_000);
    for chunk in chunks {
        assert!(chunk.vertices.len() <= MAX_CHUNK_VERTICES);
        assert!(chunk.indices.iter().all(|&i| usize::from(i) < chunk.vertices.len()));
        assert_eq!(chunk.groups.iter().map(|g| g.count as usize).sum::<usize>(), chunk.indices.len());
        // Every chunk shares the node's model matrix, so they tile without seams.
        assert_eq!(chunk.model, chunks[0].model);
    }
    assert_eq!(decoded.pick.iter().map(|p| p.triangles.len()).sum::<usize>(), 45_000);
}

#[test]
fn sixteen_bit_and_wide_indices_agree() {
    let narrow = decode_glb("a.glb", &sample(GlbEncoding::Quantized).build(), &DecodeOptions::default()).unwrap();
    let mut author = sample(GlbEncoding::Quantized);
    author.wide_indices = true;
    let wide = decode_glb("b.glb", &author.build(), &DecodeOptions::default()).unwrap();
    assert_eq!(narrow.parts[0].chunks[0].indices, wide.parts[0].chunks[0].indices);
    assert_eq!(narrow.parts[0].chunks[0].vertices, wide.parts[0].chunks[0].vertices);
}

#[test]
fn only_units_enter_the_pick_soup() {
    let glb = sample(GlbEncoding::Interleaved).build();
    let decoded = decode_glb("s.glb", &glb, &DecodeOptions { collect_pick: true, ..DecodeOptions::default() }).unwrap();
    assert_eq!(decoded.pick.len(), 1);
    assert_eq!(decoded.pick[0].triangles.len(), 2, "walls and guards are not pickable");
    assert!(decoded.pick[0].features.iter().all(|&f| f == 0));
    let without = decode_glb("s.glb", &glb, &DecodeOptions::default()).unwrap();
    assert!(without.pick.is_empty());
}

fn bin_chunk(glb: &[u8]) -> &[u8] {
    let json_len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    &glb[20 + json_len + 8..]
}

fn packed(encoding: GlbEncoding) -> Vec<u8> {
    let mut author = sample(encoding);
    author.meshopt = true;
    author.build()
}

#[test]
fn meshopt_compressed_layouts_decode_to_the_same_mesh_as_plain_ones() {
    for encoding in [GlbEncoding::Quantized, GlbEncoding::Interleaved, GlbEncoding::Float] {
        let glb = packed(encoding);
        let gltf = json_chunk(&glb);
        assert!(gltf["extensionsRequired"].as_array().unwrap().contains(&json!("EXT_meshopt_compression")));
        // Vertex and index views are compressed; the feature-table strings stay plain.
        let views = gltf["bufferViews"].as_array().unwrap();
        let modes: Vec<&str> = views.iter().filter_map(|v| v["extensions"]["EXT_meshopt_compression"]["mode"].as_str()).collect();
        assert!(modes.contains(&"ATTRIBUTES") && modes.contains(&"TRIANGLES"), "{encoding:?}: {modes:?}");
        assert!(modes.len() < views.len(), "{encoding:?}");
        assert_eq!(gltf["buffers"][1]["extensions"]["EXT_meshopt_compression"]["fallback"], true);

        let options = DecodeOptions { collect_pick: true, ..DecodeOptions::default() };
        let inflated = decode_glb("3d/floors/packed.glb", &glb, &options).unwrap();
        let plain = decode_glb("3d/floors/plain.glb", &sample(encoding).build(), &options).unwrap();
        assert_eq!(inflated.features.ids, plain.features.ids);
        assert_eq!(inflated.parts.len(), plain.parts.len());
        for (a, b) in inflated.parts.iter().zip(&plain.parts) {
            assert_eq!(a.tag, b.tag);
            assert_eq!(a.chunks.len(), b.chunks.len());
            for (a, b) in a.chunks.iter().zip(&b.chunks) {
                assert_eq!((&a.vertices, &a.indices, &a.groups, a.model), (&b.vertices, &b.indices, &b.groups, b.model), "{encoding:?}");
            }
        }
        assert_eq!(inflated.pick[0].triangles, plain.pick[0].triangles);
    }
}

#[test]
fn malformed_meshopt_views_are_errors_not_panics() {
    let glb = packed(GlbEncoding::Interleaved);
    let gltf = json_chunk(&glb);
    let bin = bin_chunk(&glb);
    let first = gltf["bufferViews"].as_array().unwrap().iter().position(|v| !v["extensions"].is_null()).unwrap();
    let stream = &gltf["bufferViews"][first]["extensions"]["EXT_meshopt_compression"];
    let (offset, length) = (stream["byteOffset"].as_u64().unwrap() as usize, stream["byteLength"].as_u64().unwrap() as usize);
    let decode = |gltf: &Value, bin: &[u8]| decode_glb("3d/floors/packed.glb", &glb_container(gltf, bin), &DecodeOptions::default());
    let reason = |result: Result<_, SceneError>| match result {
        Err(SceneError::Glb { entry, reason }) => {
            assert_eq!(entry, "3d/floors/packed.glb");
            reason
        }
        Err(other) => panic!("expected a GLB error, got {other}"),
        Ok(_) => panic!("a malformed view decoded"),
    };
    assert!(decode(&gltf, bin).is_ok());

    let edit = |key: &str, value: Value| {
        let mut bad = gltf.clone();
        bad["bufferViews"][first]["extensions"]["EXT_meshopt_compression"][key] = value;
        bad
    };
    // The declared layout has to describe the view it inflates to.
    assert!(reason(decode(&edit("count", json!(7)), bin)).contains("count × byteStride"));
    assert!(reason(decode(&edit("byteStride", json!(16)), bin)).contains("count × byteStride"));
    assert!(reason(decode(&edit("mode", json!("POINTS")), bin)).contains("unknown mode"));
    assert!(reason(decode(&edit("filter", json!("COLOR")), bin)).contains("unknown filter"));
    assert!(reason(decode(&edit("mode", json!("TRIANGLES")), bin)).contains("byteStride must be 2 or 4"));
    assert!(reason(decode(&edit("filter", json!("QUATERNION")), bin)).contains("QUATERNION"));
    // The stream has to be inside the embedded buffer, and whole.
    assert!(reason(decode(&edit("buffer", json!(1)), bin)).contains("GLB-embedded buffer"));
    assert!(reason(decode(&edit("byteOffset", json!(bin.len())), bin)).contains("exceeds the BIN chunk"));
    assert!(reason(decode(&edit("byteLength", json!(usize::MAX)), bin)).contains("exceeds the BIN chunk"));
    assert!(reason(decode(&edit("byteLength", json!(length - 9)), bin)).contains("meshopt: stream is"));
    // A missing field is a JSON error, not a default.
    let mut partial = gltf.clone();
    partial["bufferViews"][first]["extensions"]["EXT_meshopt_compression"].as_object_mut().unwrap().remove("count");
    assert!(reason(decode(&partial, bin)).contains("glTF JSON"));

    // A view that claims to inflate past the budget is refused before any work.
    let mut huge = gltf.clone();
    huge["bufferViews"][first]["byteLength"] = json!(20u64 << 40);
    huge["bufferViews"][first]["extensions"]["EXT_meshopt_compression"]["count"] = json!(1u64 << 40);
    assert!(reason(decode(&huge, bin)).contains("exceeds"));

    // Damage anywhere in the stream: an error or a mesh, never a panic.
    let mut state = 0x9e37_79b9u32;
    for _ in 0..2_000 {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let mut damaged = bin.to_vec();
        damaged[offset + state as usize % length] ^= 1 << (state >> 29);
        let _ = decode(&gltf, &damaged);
    }
    for cut in [0, 1, offset, offset + length / 2, offset + length - 1] {
        assert!(decode(&gltf, &bin[..cut]).is_err(), "BIN cut to {cut} bytes");
    }
}

#[test]
fn compression_this_decoder_lacks_is_refused_with_a_typed_error() {
    for extension in ["KHR_draco_mesh_compression", "KHR_meshopt_compression"] {
        let glb = glb_container(&json!({ "asset": { "version": "2.0" }, "extensionsRequired": ["KHR_mesh_quantization", extension] }), &[]);
        match decode_glb("3d/floors/packed.glb", &glb, &DecodeOptions::default()) {
            Err(SceneError::UnsupportedExtension { entry, extension: refused }) => {
                assert_eq!((entry.as_str(), refused.as_str()), ("3d/floors/packed.glb", extension))
            }
            other => panic!("expected a typed refusal, got {other:?}"),
        }
    }
}

#[test]
fn malformed_accessors_are_errors_not_panics() {
    let glb = sample(GlbEncoding::Quantized).build();
    let gltf = json_chunk(&glb);
    let bin_start = 20 + u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize + 8;
    let bin = &glb[bin_start..];
    // An accessor that claims more elements than its view holds.
    let mut lying = gltf.clone();
    lying["accessors"][0]["count"] = json!(1_000_000);
    assert!(matches!(decode_glb("x.glb", &glb_container(&lying, bin), &DecodeOptions::default()), Err(SceneError::Glb { .. })));
    // A buffer view past the end of the binary chunk.
    let mut overrun = gltf.clone();
    overrun["bufferViews"][0]["byteLength"] = json!(bin.len() + 64);
    assert!(matches!(decode_glb("x.glb", &glb_container(&overrun, bin), &DecodeOptions::default()), Err(SceneError::Glb { .. })));
    // An index that points past the vertex array is dropped with its triangle.
    let mut truncated = gltf;
    truncated["meshes"][0]["primitives"][0]["attributes"]["POSITION"] = json!(9_999);
    assert!(decode_glb("x.glb", &glb_container(&truncated, bin), &DecodeOptions::default()).is_err());
}

#[test]
fn legacy_circulation_is_banded_and_shafts_are_sliced_per_storey() {
    let floors = [FloorRef { ordinal: -1, y: -6.0 }, FloorRef { ordinal: 0, y: 0.0 }, FloorRef { ordinal: 1, y: 6.0 }, FloorRef { ordinal: 2, y: 11.0 }];
    let mut author = GlbAuthor::new(GlbEncoding::Quantized);
    let mut soup = TriSoup::new();
    soup.feature = author.feature("stairs-x", "flight");
    soup.boxed(vec3(0.0, -0.3, 0.0), vec3(10.0, 6.0, 0.0), vec3(0.0, 0.0, -2.0), vec3(0.0, 0.3, 0.0), WALL, WALL, MaterialClass::Matte);
    soup.feature = author.feature("ev-x", "shaft");
    soup.prism(&[[20.0, 0.0], [24.0, 0.0], [24.0, -4.0], [20.0, -4.0]], -6.0, 13.7, WALL, WALL, MaterialClass::Paper);
    author.node(Value::Null, soup).child_extras = vec![
        json!({ "kanizu": { "kind": "stairs", "fromOrdinal": 0, "toOrdinal": 1 } }),
        json!({ "kanizu": { "kind": "elevator", "servedOrdinals": [-1, 0, 1, 2] } }),
    ];

    let palette = Palette::STA_NAVI;
    let options = DecodeOptions { banding: Banding::Circulation { floors: &floors }, collect_pick: false, palette: &palette };
    let decoded = decode_glb("3d/circulation.glb", &author.build(), &options).unwrap();
    let chunk = &decoded.parts[0].chunks[0];
    let bands: Vec<(f32, f32)> = chunk.groups.iter().map(|g| g.band.map(|b| (b.lo_y, b.hi_y)).unwrap()).collect();
    // Sorted by the storey they rise to, so a cutaway keeps a prefix of the index buffer.
    assert_eq!(bands, [(-6.0, -6.0), (0.0, 0.0), (0.0, 6.0), (6.0, 6.0), (11.0, 11.0)]);

    for group in &chunk.groups {
        let band = group.band.unwrap();
        let ys: Vec<f32> =
            chunk.indices[group.start as usize..(group.start + group.count) as usize].iter().map(|&i| chunk.world_position(usize::from(i)).y).collect();
        let (lo, hi) = ys.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &y| (lo.min(y), hi.max(y)));
        if band.lo_y == band.hi_y {
            // One storey of the shaft: from its floor to the next one up (or the roof).
            let ceiling = floors.iter().map(|f| f.y).find(|&y| y > band.lo_y + 0.1).unwrap_or(13.7);
            assert!((lo - band.lo_y).abs() < 0.02 && (hi - ceiling).abs() < 0.02, "storey {band:?} spans {lo} .. {hi}");
        } else {
            assert!(lo > -0.4 && hi < 6.1, "the flight spans {lo} .. {hi}");
        }
    }
    // Every cut is capped: the 1F slice has up-facing triangles on its ceiling plane.
    let slice = chunk.groups.iter().find(|g| g.band.unwrap().lo_y == 0.0 && g.band.unwrap().hi_y == 0.0).unwrap();
    let lid = chunk.indices[slice.start as usize..(slice.start + slice.count) as usize]
        .chunks_exact(3)
        .filter(|t| t.iter().all(|&i| (chunk.world_position(usize::from(i)).y - 6.0).abs() < 0.02))
        .count();
    assert!(lid >= 2, "a sliced shaft must not be hollow");
    assert!(chunk.vertices.iter().all(|v| v.feature[0] != NO_FEATURE));
}

/// The triangles of every chunk, as the features of their three corners.
fn triangle_features(chunks: &[MeshChunk]) -> Vec<[u16; 3]> {
    chunks.iter().flat_map(|c| c.indices.chunks_exact(3).map(|t| [0, 1, 2].map(|k| c.vertices[usize::from(t[k])].feature[0]))).collect()
}

#[test]
fn hostile_indices_never_cross_merged_circulation_primitives() {
    // Two opaque materials on one node: two primitives that banding folds into one.
    let mut author = GlbAuthor::new(GlbEncoding::Quantized);
    author.wide_indices = true;
    let mut soup = TriSoup::new();
    soup.feature = author.feature("stairs-matte", "flight");
    soup.aabb(vec3(0.0, 0.0, -2.0), vec3(6.0, 3.0, 0.0), WALL, WALL, MaterialClass::Matte);
    soup.feature = author.feature("stairs-paper", "flight");
    soup.aabb(vec3(10.0, 0.0, -2.0), vec3(16.0, 3.0, 0.0), TILE, TILE, MaterialClass::Paper);
    author.node(Value::Null, soup);
    let glb = author.build();
    let gltf = json_chunk(&glb);
    let floors = [FloorRef { ordinal: 0, y: 0.0 }, FloorRef { ordinal: 1, y: 6.0 }];
    let palette = Palette::STA_NAVI;
    let options = DecodeOptions { banding: Banding::Circulation { floors: &floors }, collect_pick: false, palette: &palette };

    let clean = decode_glb("3d/circulation.glb", &glb, &options).unwrap();
    let clean_triangles = triangle_features(&clean.parts[0].chunks);
    assert_eq!(clean_triangles.len(), 24);
    assert!(clean_triangles.iter().all(|t| t[0] == t[1] && t[1] == t[2]));

    let primitives = gltf["meshes"][0]["primitives"].as_array().unwrap();
    assert_eq!(primitives.len(), 2);
    let index_offset = |primitive: usize| {
        let accessor = &gltf["accessors"][primitives[primitive]["indices"].as_u64().unwrap() as usize];
        assert_eq!(accessor["componentType"], json!(5125));
        gltf["bufferViews"][accessor["bufferView"].as_u64().unwrap() as usize]["byteOffset"].as_u64().unwrap() as usize
    };
    let first_count = gltf["accessors"][primitives[0]["attributes"]["POSITION"].as_u64().unwrap() as usize]["count"].as_u64().unwrap() as u32;
    let mut bin = bin_chunk(&glb).to_vec();
    let mut poke = |primitive: usize, index: usize, value: u32| {
        let at = index_offset(primitive) + index * 4;
        bin[at..at + 4].copy_from_slice(&value.to_le_bytes());
    };
    // Out of range for the first primitive, but a valid vertex of the second once the two are merged.
    poke(0, 1, first_count + 3);
    // Would wrap (or overflow) when offset by the first primitive's vertex count.
    poke(1, 4, u32::MAX);
    poke(1, 8, u32::MAX - first_count + 1);

    let hostile = decode_glb("3d/circulation.glb", &glb_container(&gltf, &bin), &options).expect("hostile indices drop their triangles, nothing else");
    let triangles = triangle_features(&hostile.parts[0].chunks);
    assert_eq!(triangles.len(), clean_triangles.len() - 3, "exactly the three poisoned triangles are dropped");
    assert!(triangles.iter().all(|t| t[0] == t[1] && t[1] == t[2]), "a triangle was fabricated across primitives");
}

#[test]
fn oversized_property_tables_are_refused_before_anything_is_allocated() {
    let glb = sample(GlbEncoding::Quantized).build();
    let gltf = json_chunk(&glb);
    let bin = bin_chunk(&glb);
    let table = |gltf: &mut Value| gltf["extensions"]["EXT_structural_metadata"]["propertyTables"][0].take();
    let refused = |count: u64, strip_properties: bool| {
        let mut hostile = gltf.clone();
        let mut t = table(&mut hostile);
        t["count"] = json!(count);
        if strip_properties {
            t.as_object_mut().unwrap().remove("properties");
        }
        hostile["extensions"]["EXT_structural_metadata"]["propertyTables"][0] = t;
        match decode_glb("3d/floors/1f.glb", &glb_container(&hostile, bin), &DecodeOptions::default()) {
            Err(SceneError::Glb { entry, reason }) => {
                assert_eq!(entry, "3d/floors/1f.glb");
                assert!(reason.contains("property table"), "{reason}");
            }
            other => panic!("count {count} (properties stripped: {strip_properties}) must be refused, got {:?}", other.map(|d| d.features.len())),
        }
    };
    for strip_properties in [false, true] {
        // `(count + 1) * width` overflows; with no strings the decoder would invent `count` ids.
        refused(u64::MAX, strip_properties);
        refused(500_000_000, strip_properties);
        // One past what a `u16` feature id can address (`0xffff` is "no feature").
        refused(65_536, strip_properties);
    }
    // The largest table a vertex can address is still read (and found truncated, not oversized).
    let mut largest = gltf.clone();
    largest["extensions"]["EXT_structural_metadata"]["propertyTables"][0]["count"] = json!(65_535);
    match decode_glb("x.glb", &glb_container(&largest, bin), &DecodeOptions::default()) {
        Err(SceneError::Glb { reason, .. }) => assert!(reason.contains("truncated"), "{reason}"),
        other => panic!("expected truncated offsets, got {:?}", other.map(|d| d.features.len())),
    }
    let mut unnamed = largest;
    unnamed["extensions"]["EXT_structural_metadata"]["propertyTables"][0].as_object_mut().unwrap().remove("properties");
    assert_eq!(decode_glb("x.glb", &glb_container(&unnamed, bin), &DecodeOptions::default()).unwrap().features.len(), 65_535);
}

#[test]
fn units_named_by_node_extras_are_interned_once_each() {
    // No property table: each node's `unit_id` becomes a feature, and a second node
    // naming the same unit shares the first one's feature.
    let mut author = GlbAuthor::new(GlbEncoding::Quantized);
    for (i, unit) in ["unit-a", "unit-b", "unit-a", "unit-c", "unit-b"].iter().enumerate() {
        let mut soup = TriSoup::new();
        let x = i as f32 * 10.0;
        soup.quad(vec3(x, 0.0, 4.0), vec3(x + 8.0, 0.0, 4.0), vec3(x + 8.0, 0.0, -4.0), vec3(x, 0.0, -4.0), TILE, MaterialClass::Matte);
        author.node(json!({ "unit_id": unit }), soup);
    }
    // Feature ids from the node alone: no `_FEATURE_ID_0` attribute.
    let glb = author.build();
    let mut gltf = json_chunk(&glb);
    for mesh in gltf["meshes"].as_array_mut().unwrap() {
        for primitive in mesh["primitives"].as_array_mut().unwrap() {
            primitive["attributes"].as_object_mut().unwrap().remove("_FEATURE_ID_0");
        }
    }
    let decoded = decode_glb("u.glb", &glb_container(&gltf, bin_chunk(&glb)), &DecodeOptions::default()).unwrap();
    let ids: Vec<&str> = decoded.features.ids.iter().map(|id| &**id).collect();
    assert_eq!(ids, ["unit-a", "unit-b", "unit-c"]);
    assert!(decoded.features.kinds.iter().all(|&k| k == FeatureKind::Unit));
    let per_node: Vec<u16> = decoded.parts.iter().map(|p| p.chunks[0].vertices[0].feature[0]).collect();
    assert_eq!(per_node, [0, 1, 0, 2, 1]);
}

// ---------------------------------------------------------------------------
// The direct path (the exporter's interleaved layout, decoded straight into
// chunks) against the general path (the same bytes in separate views).
// ---------------------------------------------------------------------------

/// Decodes the same mesh written interleaved (direct) and in separate views
/// (general) and asserts the two are byte for byte the same: chunks, pick
/// triangles and features. Returns the direct decode.
fn direct_matches_general(direct: &[u8], general: &[u8]) -> knz_scene::glb::DecodedGlb {
    let options = DecodeOptions { collect_pick: true, ..DecodeOptions::default() };
    let a = decode_glb("3d/floors/direct.glb", direct, &options).unwrap();
    let b = decode_glb("3d/floors/general.glb", general, &options).unwrap();
    assert_eq!(a.features.ids, b.features.ids);
    assert_eq!(a.parts.len(), b.parts.len());
    for (a, b) in a.parts.iter().zip(&b.parts) {
        assert_eq!(a.tag, b.tag);
        assert_eq!(a.chunks.len(), b.chunks.len());
        for (k, (a, b)) in a.chunks.iter().zip(&b.chunks).enumerate() {
            assert_eq!((&a.vertices, &a.indices, &a.groups), (&b.vertices, &b.indices, &b.groups), "chunk {k}");
            assert_eq!((a.model, a.bounds), (b.model, b.bounds), "chunk {k}");
        }
    }
    assert_eq!(a.pick.len(), b.pick.len());
    for (a, b) in a.pick.iter().zip(&b.pick) {
        assert_eq!((a.model, &a.triangles, &a.features), (b.model, &b.triangles, &b.features));
    }
    a
}

/// `author` written interleaved and in separate views, compressed or not.
fn both_layouts(author: &GlbAuthor, meshopt: bool) -> (Vec<u8>, Vec<u8>) {
    let mut author = author.clone();
    author.meshopt = meshopt;
    author.encoding = GlbEncoding::Interleaved;
    let direct = author.build();
    author.encoding = GlbEncoding::Quantized;
    (direct, author.build())
}

/// Rewrites a GLB's JSON (and its BIN chunk with `bin`).
fn edit_glb(glb: &[u8], edit: impl FnOnce(&mut Value, &mut Vec<u8>)) -> Vec<u8> {
    let mut gltf = json_chunk(glb);
    let mut bin = bin_chunk(glb).to_vec();
    edit(&mut gltf, &mut bin);
    glb_container(&gltf, &bin)
}

#[test]
fn the_direct_path_decodes_the_sample_as_the_general_path_does() {
    for meshopt in [false, true] {
        let (direct, general) = both_layouts(&sample(GlbEncoding::Interleaved), meshopt);
        let decoded = direct_matches_general(&direct, &general);
        assert_eq!(decoded.parts[0].chunks.len(), 1);
    }
}

#[test]
fn direct_primitives_past_one_chunk_split_where_the_general_path_does() {
    // Two materials of 40,000 vertices each: each fits a chunk, together they do not.
    let mut author = GlbAuthor::new(GlbEncoding::Interleaved);
    let mut soup = TriSoup::new();
    soup.feature = author.feature("unit-big", "unit");
    for (class, color, y) in [(MaterialClass::Matte, TILE, 0.0), (MaterialClass::Paper, WALL, 0.5)] {
        for q in 0..10_000 {
            let (x, z) = ((q % 100) as f32, (q / 100) as f32);
            soup.quad(vec3(x, y, z + 0.8), vec3(x + 0.8, y, z + 0.8), vec3(x + 0.8, y, z), vec3(x, y, z), color, class);
        }
    }
    author.node(Value::Null, soup);
    for meshopt in [false, true] {
        let (direct, general) = both_layouts(&author, meshopt);
        let decoded = direct_matches_general(&direct, &general);
        let chunks = &decoded.parts[0].chunks;
        assert_eq!(chunks.iter().map(|c| c.vertices.len()).collect::<Vec<_>>(), [40_000, 40_000], "meshopt: {meshopt}");
        assert!(chunks.iter().all(|c| c.indices.iter().all(|&i| usize::from(i) < c.vertices.len())));
    }
}

#[test]
fn hostile_indices_take_the_same_clamp_on_the_direct_path() {
    let (direct, general) = both_layouts(&sample(GlbEncoding::Interleaved), false);
    // In the tile's first triangle, index 0 names the first vertex past the
    // primitive and index 2 the last a u16 can: both out of range.
    let poison = |glb: &[u8]| {
        edit_glb(glb, |gltf, bin| {
            let accessor = &gltf["accessors"][gltf["meshes"][0]["primitives"][0]["indices"].as_u64().unwrap() as usize];
            let view = &gltf["bufferViews"][accessor["bufferView"].as_u64().unwrap() as usize];
            let at = view["byteOffset"].as_u64().unwrap() as usize;
            let position = gltf["meshes"][0]["primitives"][0]["attributes"]["POSITION"].as_u64().unwrap() as usize;
            let count = gltf["accessors"][position]["count"].as_u64().unwrap() as u16;
            bin[at..at + 2].copy_from_slice(&count.to_le_bytes());
            bin[at + 4..at + 6].copy_from_slice(&u16::MAX.to_le_bytes());
        })
    };
    let clean = decode_glb("3d/floors/clean.glb", &direct, &DecodeOptions { collect_pick: true, ..DecodeOptions::default() }).unwrap();
    let decoded = direct_matches_general(&poison(&direct), &poison(&general));
    // The poisoned triangle leaves the pick soup; the chunk keeps it, clamped.
    assert_eq!((clean.pick[0].triangles.len(), decoded.pick[0].triangles.len()), (2, 1));
    assert_eq!(decoded.parts[0].chunks[0].indices.len(), clean.parts[0].chunks[0].indices.len());
}

#[test]
fn non_normalised_short_positions_keep_their_integer_frame_on_the_direct_path() {
    for meshopt in [false, true] {
        let (direct, general) = both_layouts(&sample(GlbEncoding::Interleaved), meshopt);
        let integer = |glb: &[u8]| {
            edit_glb(glb, |gltf, _| {
                for mesh in gltf["meshes"].clone().as_array().unwrap() {
                    for primitive in mesh["primitives"].as_array().unwrap() {
                        let position = primitive["attributes"]["POSITION"].as_u64().unwrap() as usize;
                        gltf["accessors"][position].as_object_mut().unwrap().remove("normalized");
                    }
                }
            })
        };
        let normalised = decode_glb("3d/floors/n.glb", &direct, &DecodeOptions::default()).unwrap();
        let decoded = direct_matches_general(&integer(&direct), &integer(&general));
        // Integer units: the mesh is 32,767 times the normalised one.
        let (a, b) = (decoded.parts[0].chunks[0].bounds, normalised.parts[0].chunks[0].bounds);
        assert!((a.extent().x / b.extent().x - 32_767.0).abs() < 1.0, "meshopt: {meshopt}");
    }
}
