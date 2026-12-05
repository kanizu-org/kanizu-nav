//! `knz-ffi` — the one native library every Sta.Navi client links (ADR-01).
//!
//! | Surface | Feature | Consumer |
//! |---|---|---|
//! | [`c_abi`] | `c-abi` (default) | anything with a C FFI; header in `include/knz_ffi.h` |
//! | [`uniffi_api`] | `uniffi` | Swift (staticlib in an XCFramework) and Kotlin (cdylib) |
//! | [`wasm`] | `wasm` | the web client, via `wasm-pack` |
//!
//! All three are thin shells over [`api`], which speaks JSON for requests
//! and results and hands out mesh bytes as zero-copy slices. Nothing here
//! starts a thread, opens a socket or reads a clock: downloads, timers and
//! text rendering stay on the platform side of the boundary (ADR-02).

#![deny(unsafe_op_in_unsafe_fn)]

pub mod api;
mod position;

#[cfg(feature = "c-abi")]
pub mod c_abi;

#[cfg(feature = "uniffi")]
pub mod uniffi_api;

#[cfg(feature = "uniffi")]
uniffi::setup_scaffolding!();

#[cfg(all(feature = "wasm", target_arch = "wasm32"))]
pub mod wasm;

/// Bumped on any incompatible change to a binding surface or to the JSON it carries.
pub const ABI_VERSION: u32 = 1;
