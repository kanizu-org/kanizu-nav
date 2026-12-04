//! wasm-bindgen surface for the web client.
//!
//! ```text
//! wasm-pack build crates/knz-ffi --target web -- --no-default-features --features wasm
//! ```
//!
//! ```js
//! const pkg = new KnzPackage(new Uint8Array(await response.arrayBuffer()), "full");
//! const session = new KnzSession(pkg);
//! const result = JSON.parse(session.call("route.plan", JSON.stringify(request)));
//! // Zero-copy mesh view; re-create it if the WASM memory has grown since.
//! const glb = new Uint8Array(wasm.memory.buffer, pkg.glbPtr(path), pkg.glbLen(path));
//! ```

use wasm_bindgen::prelude::*;

use crate::api::{parse_verify, ApiError, Package, Session};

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
}

#[wasm_bindgen(js_name = knzAbiVersion)]
pub fn knz_abi_version() -> u32 {
    crate::ABI_VERSION
}
