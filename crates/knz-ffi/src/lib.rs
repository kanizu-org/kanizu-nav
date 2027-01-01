//! `knz-ffi` — the one native library every Sta.Navi client links (ADR-01).
//!
//! | Surface | Feature | Consumer |
//! |---|---|---|
//! | [`c_abi`] | `c-abi` (default) | anything with a C FFI; header in `include/knz_ffi.h` |
//! | [`uniffi_api`] | `uniffi` | Swift (staticlib in an XCFramework) and Kotlin (cdylib) |
//! | [`wasm`] | `wasm` | the web client, via `wasm-pack` |
//! | `c_abi::map` | `render` | the native map view: `knz_map_*` over a `CAMetalLayer` or an `ANativeWindow` |
//! | [`transit`] | `transit` | trains, in Rust; `KnzTransit` in the browser. No C ABI or UniFFI surface yet |
//! | `wasm::map` | `wasm-map` (+ `web-gpu` / `web-gl`) | the map on a canvas: `KnzMap`, `KnzPackageBuilder` |
//!
//! The first three are thin shells over [`api`], which speaks JSON for
//! requests and results and hands out mesh bytes as zero-copy slices.
//! Nothing in them starts a thread, opens a socket or reads a clock:
//! downloads, timers and text rendering stay on the platform side of the
//! boundary (ADR-02).
//!
//! `map` (which `render` and `wasm-map` both turn on) links `knz-scene` and
//! `knz-render` into the same library, so a map shares the package memory
//! and the session state of the code above rather than a second copy of
//! either. It is the one part that does use threads: decoding a package's
//! meshes fans out over a few scoped workers that are joined before the
//! call returns (one thread on wasm32), and the GPU driver keeps its own. A session reaches its maps through [`bridge`], never the reverse.

#![deny(unsafe_op_in_unsafe_fn)]

// Share allocation, insertion and error handling across the many fields of
// map/session replies. Expanding serde_json's object builder at every field
// costs both browser modules and the linked native renderer.
#[inline(never)]
fn member(map: &mut serde_json::Map<String, serde_json::Value>, key: &str, value: serde_json::Value) {
    map.insert(key.to_owned(), value);
}
macro_rules! reply_json {
    ({$($key:literal : $value:expr),+ $(,)?}) => {{
        let mut map = serde_json::Map::new();
        $($crate::member(&mut map, $key, $crate::api::to_value(&$value));)+
        serde_json::Value::Object(map)
    }};
    ({}) => { serde_json::Value::Object(serde_json::Map::new()) };
    ($value:expr) => { $crate::api::to_value(&$value) };
}
use reply_json;

pub mod api;
pub mod bridge;
mod json_parse;
#[cfg(feature = "map")]
pub mod map;
mod position;
#[cfg(feature = "transit")]
pub mod transit;

/// Keeps [`transit`] linked while `size-gate.sh` weighs the native library.
/// No C ABI or UniFFI function reaches it yet, so the linker would drop it
/// as dead code, and the gate would pass by weighing a library without it.
/// Remove this with the first native binding. Never built otherwise.
#[cfg(all(feature = "transit", knz_size_gate))]
mod transit_probe {
    use std::hint::black_box;

    #[no_mangle]
    pub extern "C" fn knz_size_gate_transit() -> usize {
        let mut session = crate::transit::TransitSession::new();
        if let Ok(package) = crate::api::Package::from_vec(black_box(Vec::new()), knz_core::package::Verify::Full) {
            let _ = session.open_package(&package, black_box(""));
        }
        session.call(black_box(""), black_box(b"")).map_or(0, |out| out.len())
    }
}

#[cfg(feature = "c-abi")]
pub mod c_abi;

#[cfg(feature = "uniffi")]
pub mod uniffi_api;

#[cfg(feature = "uniffi")]
uniffi::setup_scaffolding!();

#[cfg(all(feature = "wasm", target_arch = "wasm32"))]
pub mod wasm;

/// Bumped on any incompatible change to a binding surface or to the JSON it carries.
///
/// * 2 — every C struct that may grow leads with `struct_size`; out-parameters
///   are zeroed on entry; a null payload with a non-zero length is an error;
///   `knz_map_*` (feature `render`).
/// * 3 — a frame's `KnzLabelAnchor` records may be host markers
///   (`KNZ_LABEL_MARKER`, set with `map.set_markers`): they lead the buffer,
///   `label_id` is the marker's id and `tier` its class (`KNZ_MARKER_*`). A
///   host built for 2 would read them as catalog labels.
/// * 4 — 2D-first progressive open: `KnzFrameOut` grows from 72 to 88 bytes
///   with progressive load state (`load_stage`, `active_floor_3d`,
///   `ready_floors_count`, `total_floors_count`, `floors_3d_mask`,
///   `floors_plan_mask`, `load_i`). `KnzLabelAnchor` stays 20 bytes.
/// * 5 — live 3D cutaway PiP: `KnzFrameOut` grows from 88 to 96 bytes with
///   PiP status (`pip_flags`, `pip_transition_index`) and `map.set_pip`.
///   `KnzLabelAnchor` stays 20 bytes.
pub const ABI_VERSION: u32 = 5;
