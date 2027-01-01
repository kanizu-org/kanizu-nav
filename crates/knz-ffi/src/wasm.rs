//! wasm-bindgen surface for the web client.
//!
//! ```text
//! wasm-pack build crates/knz-ffi --target web -- --no-default-features --features wasm
//! ```
//!
//! ```js
//! const archive = new Uint8Array(await response.arrayBuffer());
//! const pkg = new KnzPackage(archive, "full");
//! const session = new KnzSession(pkg);
//! const result = JSON.parse(session.call("route.plan", JSON.stringify(request)));
//!
//! // Zero-copy mesh view over the buffer the app fetched: no mesh bytes
//! // cross the WASM boundary, and the view never detaches.
//! const [byteOffset, byteLen, aligned64] = pkg.floorGlbRange(levelId);
//! const glb = archive.subarray(byteOffset, byteOffset + byteLen);
//! ```
//!
//! The archive stays in the `Uint8Array` the page hands over; the package
//! keeps a reference to it, not a copy. Opening copies the index and the
//! entries the loader parses into wasm memory one at a time (and, with
//! `"full"`, every other entry to hash it), and drops each when done. A map
//! copies each mesh in again while it decodes it. Do not write to the array
//! while the package is open, as a native package's file must not change.

use wasm_bindgen::prelude::*;

use knz_core::package::{ArchiveSource, GlbRange};

use crate::api::{parse_verify, ApiError, Package, Session};

/// `KnzMap` and `KnzPackageBuilder`: the map on a canvas.
#[cfg(feature = "wasm-map")]
pub mod map;

/// `KnzTransit`: trains, car choice and a two-station journey.
#[cfg(feature = "transit")]
pub mod transit;

/// `[byteOffset, byteLen, aligned64]` of a mesh within the `.knznav`
/// archive, as a `Float64Array`. `aligned64` is 1 when `byteOffset` is a
/// multiple of 64, which typed-array views of any element size need.
fn range(glb: GlbRange) -> Vec<f64> {
    vec![glb.file_offset as f64, glb.len as f64, f64::from(u8::from(glb.aligned))]
}

#[wasm_bindgen]
extern "C" {
    /// A JavaScript `Uint8Array`. Declared here rather than taken from
    /// `js-sys`: these four calls are all the bindings need.
    #[wasm_bindgen(js_name = Uint8Array)]
    pub type JsBytes;

    /// `new Uint8Array(len)`: zeroed, or a `RangeError` when the engine cannot allocate it.
    #[wasm_bindgen(catch, constructor, js_class = "Uint8Array")]
    fn zeroed(len: u32) -> Result<JsBytes, JsValue>;

    /// A JavaScript number: as a `u32` an array past 4 GiB would wrap. See [`checked_len`].
    #[wasm_bindgen(method, getter)]
    fn length(this: &JsBytes) -> f64;

    /// The bytes from `begin` to `end`, copied into wasm memory by the glue
    /// (from a view: nothing is copied on the JavaScript side).
    #[wasm_bindgen(method, js_name = subarray)]
    fn copy_range(this: &JsBytes, begin: u32, end: u32) -> Vec<u8>;

    /// Copies `source` in at `offset`.
    #[wasm_bindgen(method)]
    fn set(this: &JsBytes, source: &JsBytes, offset: u32);
}

/// The largest package the bindings take, as `KNZ_MAX_PACKAGE_BYTES` in the C ABI.
pub(crate) const MAX_PACKAGE_BYTES: usize = 512 << 20;

/// The length of `bytes`, refused with `invalid_argument` past `max`
/// before anything of it is read.
pub(crate) fn checked_len(bytes: &JsBytes, what: &str, max: usize) -> Result<usize, ApiError> {
    let len = bytes.length();
    if !(len >= 0.0 && len <= max as f64) {
        return Err(ApiError::new("invalid_argument", format!("{what} is {len} bytes long; the limit is {max}")));
    }
    // Exact: a whole number no larger than 2^29.
    Ok(len as usize)
}

/// A `.knznav` archive in a JavaScript `Uint8Array`, outside the wasm memory,
/// of at most [`MAX_PACKAGE_BYTES`].
struct JsArchive(JsBytes);

// SAFETY: wasm32 without the `atomics` target feature runs on one thread,
// so the handle is never used from two. A build with atomics drops these
// impls and `from_source` no longer compiles, rather than sharing a handle.
#[cfg(not(target_feature = "atomics"))]
unsafe impl Send for JsArchive {}
#[cfg(not(target_feature = "atomics"))]
unsafe impl Sync for JsArchive {}

impl ArchiveSource for JsArchive {
    fn size(&self) -> u64 {
        // Checked against the limit when the archive was adopted.
        self.0.length() as u64
    }

    fn read(&self, offset: u64, len: usize) -> std::io::Result<Vec<u8>> {
        let range = u32::try_from(offset).ok().and_then(|begin| Some((begin, begin.checked_add(u32::try_from(len).ok()?)?)));
        let (begin, end) = range.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "range past 4 GiB"))?;
        Ok(self.0.copy_range(begin, end))
    }
}

/// Opens the archive in `bytes`, keeping it there.
fn open_js(bytes: JsBytes, verify: &str) -> Result<KnzPackage, JsError> {
    let verify = parse_verify(verify).map_err(js_error)?;
    checked_len(&bytes, "the package", MAX_PACKAGE_BYTES).map_err(js_error)?;
    Ok(KnzPackage { inner: Package::from_source(JsArchive(bytes), verify).map_err(js_error)? })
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
    /// Opens the archive in `bytes` and keeps a reference to it: nothing
    /// is copied up front (see the module documentation).
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: JsBytes, verify: &str) -> Result<KnzPackage, JsError> {
        open_js(bytes, verify)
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
        Ok(range(self.inner.glb_range(path).map_err(js_error)?))
    }

    /// As `glbRange`, for the floor mesh of `level_id`. Levels sharing a
    /// storey return the same range.
    #[wasm_bindgen(js_name = floorGlbRange)]
    pub fn floor_glb_range(&self, level_id: &str) -> Result<Vec<f64>, JsError> {
        Ok(range(self.inner.floor_glb_range(level_id).map_err(js_error)?))
    }

    /// A copy of the GLB as a fresh `Uint8Array`, read back through the core.
    #[wasm_bindgen(js_name = glbCopy)]
    pub fn glb_copy(&self, path: &str) -> Result<Vec<u8>, JsError> {
        Ok(self.inner.glb(path).map_err(js_error)?.bytes.into_owned())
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

    /// Replaces the session's rich-content sidecar with the archive in
    /// `bytes`, kept where it is like a package (`content.*` calls read it).
    /// On failure the previous sidecar stays; `call("content.summary", …)` reports what loaded.
    #[wasm_bindgen(js_name = loadSidecar)]
    pub fn load_sidecar(&mut self, bytes: JsBytes) -> Result<(), JsError> {
        checked_len(&bytes, "the sidecar", knz_core::content::MAX_SIDECAR_BYTES as usize).map_err(js_error)?;
        self.inner.load_sidecar(knz_core::content::SidecarArchive::Source(Box::new(JsArchive(bytes)))).map_err(js_error)
    }

    /// The hero photo of `poi_id` from the sidecar, empty when it has none.
    #[wasm_bindgen(js_name = contentImage)]
    pub fn content_image(&self, poi_id: &str) -> Result<Vec<u8>, JsError> {
        Ok(self.inner.content_image(poi_id).map_err(js_error)?.unwrap_or_default())
    }
}

#[wasm_bindgen(js_name = knzAbiVersion)]
pub fn knz_abi_version() -> u32 {
    crate::ABI_VERSION
}
