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

#[test]
fn meshopt_compression_is_refused_with_a_typed_error() {
    let required = glb_container(&json!({ "asset": { "version": "2.0" }, "extensionsRequired": ["EXT_meshopt_compression"] }), &[]);
    let on_view = glb_container(
        &json!({ "asset": { "version": "2.0" }, "bufferViews": [{ "buffer": 1, "byteLength": 8, "extensions": { "EXT_meshopt_compression": { "buffer": 0, "byteLength": 4, "count": 2, "byteStride": 4, "mode": "ATTRIBUTES" } } }] }),
        &[0; 4],
    );
    for glb in [required, on_view] {
        match decode_glb("3d/floors/packed.glb", &glb, &DecodeOptions::default()) {
            Err(SceneError::UnsupportedExtension { entry, extension }) => {
                assert_eq!((entry.as_str(), extension.as_str()), ("3d/floors/packed.glb", "EXT_meshopt_compression"))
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
