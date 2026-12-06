//! A compressed view that claims more elements than its stream could
//! describe is refused before its output is allocated: on wasm, memory
//! grown for it is never given back. Its own test binary, for the
//! allocator that watches the largest single request.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use knz_scene::glb::{decode_glb, DecodeOptions};
use knz_scene::math::vec3;
use knz_scene::mesh::{MaterialClass, TriSoup};
use knz_scene::testkit::{glb_container, GlbAuthor, GlbEncoding};
use knz_scene::SceneError;
use serde_json::{json, Value};

thread_local! {
    /// Largest allocation this thread asked for since the last reset.
    static LARGEST: Cell<usize> = const { Cell::new(0) };
}

struct Watching;

fn note(size: usize) {
    let _ = LARGEST.try_with(|largest| largest.set(largest.get().max(size)));
}

unsafe impl GlobalAlloc for Watching {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note(new_size);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Watching = Watching;

/// One tile, compressed, in the exporter's interleaved layout.
fn packed_tile() -> (Value, Vec<u8>) {
    let mut author = GlbAuthor::new(GlbEncoding::Interleaved);
    author.meshopt = true;
    let mut soup = TriSoup::new();
    soup.feature = author.feature("unit-tile", "unit");
    soup.quad(vec3(-8.0, 0.0, 6.0), vec3(8.0, 0.0, 6.0), vec3(8.0, 0.0, -6.0), vec3(-8.0, 0.0, -6.0), [200, 40, 30, 255], MaterialClass::Matte);
    author.node(Value::Null, soup);
    let glb = author.build();
    let json_len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let gltf: Value = serde_json::from_slice(&glb[20..20 + json_len]).unwrap();
    (gltf, glb[20 + json_len + 8..].to_vec())
}

/// Decodes `gltf` and returns its error and the largest single allocation made meanwhile.
fn refused(gltf: &Value, bin: &[u8]) -> (String, usize) {
    let glb = glb_container(gltf, bin);
    LARGEST.with(|largest| largest.set(0));
    let result = decode_glb("3d/floors/hostile.glb", &glb, &DecodeOptions { collect_pick: true, ..DecodeOptions::default() });
    let largest = LARGEST.with(Cell::get);
    match result {
        Err(SceneError::Glb { reason, .. }) => (reason, largest),
        Err(other) => panic!("expected a GLB error, got {other}"),
        Ok(_) => panic!("a stream of a few bytes decoded to {largest} bytes"),
    }
}

/// Makes the compressed view `view` claim `count` elements, and with
/// `accessor` its accessor too.
fn claim(gltf: &Value, view: usize, accessor: Option<usize>, count: usize) -> Value {
    let mut hostile = gltf.clone();
    let packed = &mut hostile["bufferViews"][view]["extensions"]["EXT_meshopt_compression"];
    let stride = packed["byteStride"].as_u64().unwrap() as usize;
    packed["count"] = json!(count);
    hostile["bufferViews"][view]["byteLength"] = json!(count * stride);
    if let Some(accessor) = accessor {
        hostile["accessors"][accessor]["count"] = json!(count);
    }
    hostile
}

const LIMIT: usize = 4 << 20;

#[test]
fn a_view_its_stream_cannot_describe_is_refused_before_its_output_is_allocated() {
    let (gltf, bin) = packed_tile();
    assert!(decode_glb("3d/floors/tile.glb", &glb_container(&gltf, &bin), &DecodeOptions::default()).is_ok());
    let primitive = &gltf["meshes"][0]["primitives"][0];
    let position = primitive["attributes"]["POSITION"].as_u64().unwrap() as usize;
    let indices = primitive["indices"].as_u64().unwrap() as usize;
    let vertex_view = gltf["accessors"][position]["bufferView"].as_u64().unwrap() as usize;
    let index_view = gltf["accessors"][indices]["bufferView"].as_u64().unwrap() as usize;

    // 60 M indices (120 MB, under the 128 MiB cap) from a stream of a few bytes.
    let huge = 60_000_000;
    let cases = [
        // The accessor agrees: the exporter's layout, decoded straight into a chunk.
        ("indices, direct", claim(&gltf, index_view, Some(indices), huge)),
        // The accessor disagrees: the general path inflates the view.
        ("indices, inflated", claim(&gltf, index_view, None, huge)),
        // 6 M vertices of 20 bytes: past a chunk, so always inflated.
        ("vertices, inflated", claim(&gltf, vertex_view, None, 6_000_000)),
    ];
    for (case, hostile) in &cases {
        let (reason, largest) = refused(hostile, &bin);
        assert!(reason.contains("meshopt"), "{case}: {reason}");
        assert!(largest < LIMIT, "{case}: allocated {largest} bytes before refusing ({reason})");
    }

    // The same holds for an `INDICES` stream.
    let mut sequence = claim(&gltf, index_view, Some(indices), huge);
    sequence["bufferViews"][index_view]["extensions"]["EXT_meshopt_compression"]["mode"] = json!("INDICES");
    let (reason, largest) = refused(&sequence, &bin);
    assert!(reason.contains("meshopt"), "{reason}");
    assert!(largest < LIMIT, "INDICES: allocated {largest} bytes before refusing ({reason})");
}
