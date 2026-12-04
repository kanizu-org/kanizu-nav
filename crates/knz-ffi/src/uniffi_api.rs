//! UniFFI surface for Swift and Kotlin (ADR-01).
//!
//! Generate bindings from the built library, for example:
//!
//! ```text
//! cargo build -p knz-ffi --release --features uniffi
//! uniffi-bindgen generate --library target/release/libknz_ffi.a --language swift --out-dir bindings/
//! ```
//!
//! Objects are `Send + Sync`: a package is immutable, and a session
//! serialises its own calls, so either may be touched from any dispatcher
//! or actor. Mesh bytes are not copied through the FFI: [`KnzPackage::glb_location`]
//! tells the host where the GLB sits in the `.knznav` file so it can map
//! that range itself and hand it to its renderer.

use std::sync::{Arc, Mutex};

use crate::api::{parse_verify, ApiError, Package, Session};

#[derive(Debug, uniffi::Error)]
pub enum KnzError {
    /// `code` is stable and machine-readable; `message` is for logs.
    Failed { code: String, message: String },
}

impl std::fmt::Display for KnzError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self::Failed { code, message } = self;
        write!(f, "{code}: {message}")
    }
}

impl std::error::Error for KnzError {}

impl From<ApiError> for KnzError {
    fn from(error: ApiError) -> Self {
        Self::Failed { code: error.code, message: error.message }
    }
}

/// Where a GLB sits inside the `.knznav` file.
#[derive(Debug, Clone, uniffi::Record)]
pub struct GlbLocation {
    pub file_offset: u64,
    pub len: u64,
    /// `file_offset` is a multiple of 64 (guaranteed from schema 1.1).
    pub aligned: bool,
}

#[derive(uniffi::Object)]
pub struct KnzPackage {
    inner: Package,
}

#[uniffi::export]
impl KnzPackage {
    /// Memory-maps the package at `path`. `verify` is `"full"`, `"index"` or `"none"`.
    #[uniffi::constructor]
    pub fn open(path: String, verify: String) -> Result<Arc<Self>, KnzError> {
        Ok(Arc::new(Self { inner: Package::open_path(&path, parse_verify(&verify)?)? }))
    }

    #[uniffi::constructor]
    pub fn from_bytes(bytes: Vec<u8>, verify: String) -> Result<Arc<Self>, KnzError> {
        Ok(Arc::new(Self { inner: Package::from_vec(bytes, parse_verify(&verify)?)? }))
    }

    pub fn generation(&self) -> u64 {
        self.inner.generation()
    }

    pub fn info_json(&self) -> String {
        self.inner.info().to_string()
    }

    pub fn pois_json(&self) -> String {
        self.inner.pois().to_string()
    }

    pub fn glb_location(&self, path: String) -> Result<GlbLocation, KnzError> {
        let glb = self.inner.glb(&path)?;
        Ok(GlbLocation { file_offset: glb.file_offset, len: glb.bytes.len() as u64, aligned: glb.aligned })
    }

    /// A copy of the GLB, for hosts that cannot map the file themselves.
    pub fn glb_copy(&self, path: String) -> Result<Vec<u8>, KnzError> {
        Ok(self.inner.glb(&path)?.bytes.to_vec())
    }
}

#[derive(uniffi::Object)]
pub struct KnzSession {
    inner: Mutex<Session>,
}

#[uniffi::export]
impl KnzSession {
    #[uniffi::constructor]
    pub fn new(package: Arc<KnzPackage>) -> Arc<Self> {
        Arc::new(Self { inner: Mutex::new(Session::new(&package.inner)) })
    }

    /// See [`Session::call`](crate::api::Session::call) for methods and payloads.
    pub fn call(&self, method: String, payload_json: String) -> Result<String, KnzError> {
        let mut session = self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        Ok(session.call(&method, payload_json.as_bytes())?)
    }
}

#[uniffi::export]
pub fn knz_abi_version() -> u32 {
    crate::ABI_VERSION
}
