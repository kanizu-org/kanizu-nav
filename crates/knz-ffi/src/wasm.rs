//! wasm-bindgen surface for the web client.
//!
//! ```text
//! wasm-pack build crates/knz-ffi --target web -- --no-default-features --features wasm
//! ```
//!
//! ```js
//! const archive = await response.arrayBuffer();
//! const pkg = new KnzPackage(new Uint8Array(archive), "full");
//! const session = new KnzSession(pkg);
//! const result = JSON.parse(session.call("route.plan", JSON.stringify(request)));
//!
//! // Zero-copy mesh view over the buffer the app fetched: no mesh bytes
//! // cross the WASM boundary, and the view never detaches.
//! const [byteOffset, byteLen, aligned64] = pkg.floorGlbRange(levelId);
//! const glb = new Uint8Array(archive, byteOffset, byteLen);
//!
//! // Or, having dropped `archive`, a view into the core's own copy;
//! // re-create it if the WASM memory has grown since. It is invalid after
//! // `pkg.free()`: the memory behind it is reused.
//! const mesh = new Uint8Array(wasm.memory.buffer, pkg.glbPtr(path), pkg.glbLen(path));
//! ```

use wasm_bindgen::prelude::*;

use knz_core::package::GlbSlice;

use crate::api::{parse_verify, ApiError, Package, Session};

/// `KnzMap` and `KnzPackageBuilder`: the map on a canvas.
#[cfg(feature = "wasm-map")]
pub mod map;

/// `[byteOffset, byteLen, aligned64]` of a mesh within the `.knznav`
/// archive, as a `Float64Array`. `aligned64` is 1 when `byteOffset` is a
/// multiple of 64, which typed-array views of any element size need.
fn range(glb: GlbSlice<'_>) -> Vec<f64> {
    vec![glb.file_offset as f64, glb.bytes.len() as f64, f64::from(u8::from(glb.aligned))]
}

fn js_error(error: ApiError) -> JsError {
    // `code: message`; the code is the stable part.
    JsError::new(&error.to_string())
}

#[wasm_bindgen]
pub struct KnzPackage {
    inner: Package,
}

#[wasm_bindgen]
impl KnzPackage {
    /// Adopts `bytes` (copied once out of the JS heap by the binding layer).
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: Vec<u8>, verify: &str) -> Result<KnzPackage, JsError> {
        let verify = parse_verify(verify).map_err(js_error)?;
        Ok(Self { inner: Package::from_vec(bytes, verify).map_err(js_error)? })
    }

    pub fn generation(&self) -> f64 {
        self.inner.generation() as f64
    }

    #[wasm_bindgen(js_name = infoJson)]
    pub fn info_json(&self) -> String {
        self.inner.info().to_string()
    }

    #[wasm_bindgen(js_name = poisJson)]
    pub fn pois_json(&self) -> String {
        self.inner.pois().to_string()
    }

    #[wasm_bindgen(js_name = summaryJson)]
    pub fn summary_json(&self) -> String {
        serde_json::to_string(&self.inner.summary()).unwrap_or_default()
    }

    /// Where the GLB at `path` sits in the archive: `[byteOffset, byteLen, aligned64]`.
    #[wasm_bindgen(js_name = glbRange)]
    pub fn glb_range(&self, path: &str) -> Result<Vec<f64>, JsError> {
        Ok(range(self.inner.glb(path).map_err(js_error)?))
    }

    /// As `glbRange`, for the floor mesh of `level_id`. Levels sharing a
    /// storey return the same range.
    #[wasm_bindgen(js_name = floorGlbRange)]
    pub fn floor_glb_range(&self, level_id: &str) -> Result<Vec<f64>, JsError> {
        Ok(range(self.inner.floor_glb(level_id).map_err(js_error)?))
    }

    /// Address of the GLB in WASM linear memory.
    #[wasm_bindgen(js_name = glbPtr)]
    pub fn glb_ptr(&self, path: &str) -> Result<usize, JsError> {
        Ok(self.inner.glb(path).map_err(js_error)?.bytes.as_ptr() as usize)
    }

    #[wasm_bindgen(js_name = glbLen)]
    pub fn glb_len(&self, path: &str) -> Result<usize, JsError> {
        Ok(self.inner.glb(path).map_err(js_error)?.bytes.len())
    }

    /// A copy of the GLB as a fresh `Uint8Array`.
    #[wasm_bindgen(js_name = glbCopy)]
    pub fn glb_copy(&self, path: &str) -> Result<Vec<u8>, JsError> {
        Ok(self.inner.glb(path).map_err(js_error)?.bytes.to_vec())
    }
}

#[wasm_bindgen]
pub struct KnzSession {
    inner: Session,
}

#[wasm_bindgen]
impl KnzSession {
    #[wasm_bindgen(constructor)]
    pub fn new(package: &KnzPackage) -> KnzSession {
        Self { inner: Session::new(&package.inner) }
    }

    /// See `Session::call` for methods and payloads. Returns JSON text.
    pub fn call(&mut self, method: &str, payload_json: &str) -> Result<String, JsError> {
        self.inner.call(method, payload_json.as_bytes()).map_err(js_error)
    }

    /// Parks a downloaded update beside the trip in progress. False when
    /// `package` is not a newer load than the session already has. Swap it
    /// in between trips with `call("package.commit_staged", "")`.
    #[wasm_bindgen(js_name = stagePackage)]
    pub fn stage_package(&mut self, package: &KnzPackage) -> bool {
        self.inner.stage_package(&package.inner)
    }
}

#[wasm_bindgen(js_name = knzAbiVersion)]
pub fn knz_abi_version() -> u32 {
    crate::ABI_VERSION
}
