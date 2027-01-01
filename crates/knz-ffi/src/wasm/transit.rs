//! Trains in the browser (feature `transit`).
//!
//! ```js
//! const transit = new KnzTransit();
//! transit.openPackage(pkg, sha256Hex); // as the signed catalog gives it
//! transit.call("transit.load", calibrationText);
//! transit.call("transit.load", networkText);
//! transit.call("transit.push_live", liveText);
//! const frame = JSON.parse(transit.call("transit.frame", JSON.stringify({ now_unix_ms, clock_offset_ms, station_id })));
//! ```

use wasm_bindgen::prelude::*;

use super::{js_error, KnzPackage};
use crate::transit::TransitSession;

/// The transit documents and at most one journey.
///
/// It never calls a `KnzSession`. Run the commands a `journey.*` call
/// returns on the session, map or screen each one names, and give every
/// reply back with `journey.reply`.
#[wasm_bindgen]
pub struct KnzTransit {
    inner: TransitSession,
}

#[wasm_bindgen]
impl KnzTransit {
    /// Refuses synthetic documents and the demo.
    #[wasm_bindgen(constructor)]
    #[allow(clippy::new_without_default)] // JavaScript has no `Default`.
    pub fn new() -> KnzTransit {
        Self { inner: TransitSession::new() }
    }

    /// Takes synthetic documents, and plays the demo after
    /// `call("transit.load", '{"demo":true}')`. Only in builds with the
    /// feature `demo-transit`: a released module has no such function.
    #[cfg(feature = "demo-transit")]
    #[wasm_bindgen(js_name = newDemo)]
    pub fn new_demo() -> KnzTransit {
        Self { inner: TransitSession::new_demo() }
    }

    /// Names an open package, so that its calibration can be checked against
    /// it. `sha256` is the lower-case hex hash the catalog gives for the
    /// archive. The module hashes the archive itself and throws
    /// `package_hash_mismatch` when they differ, or `package_in_use` when a
    /// journey under way uses another export of the station.
    /// The package may be freed afterwards, once its calibration is loaded.
    #[wasm_bindgen(js_name = openPackage)]
    pub fn open_package(&mut self, package: &KnzPackage, sha256: &str) -> Result<(), JsError> {
        self.inner.open_package(&package.inner, sha256).map_err(js_error)
    }

    /// See `TransitSession::call` for methods and payloads. Returns JSON
    /// text. Throws `code: message`, as `KnzSession.call` does.
    pub fn call(&mut self, method: &str, payload: &str) -> Result<String, JsError> {
        self.inner.call(method, payload.as_bytes()).map_err(js_error)
    }
}
