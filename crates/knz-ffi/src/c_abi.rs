//! Hand-written C ABI. Declared in `include/knz_ffi.h`.
//!
//! Conventions:
//!
//! * Every fallible function returns a [`KnzStatus`] and writes UTF-8 JSON
//!   into `out`: the result on `KNZ_OK`, `{"code", "message"}` otherwise.
//!   The caller releases it with [`knz_buffer_free`].
//! * Handles are opaque. A package handle is reference-counted and safe to
//!   use from any thread; a session handle serialises its own calls, and so
//!   does a map handle, on a lock of its own.
//! * Every out-parameter is zeroed before anything else happens, so on any
//!   failure the caller holds nulls and zeroes, never stale or uninitialised
//!   memory: freeing or ignoring them is always safe.
//! * Sizes are checked before a byte is read: a payload above
//!   [`KNZ_MAX_CALL_BYTES`] or an archive above [`KNZ_MAX_PACKAGE_BYTES`] is
//!   refused, as is a null pointer with a non-zero length.
//! * Panics never cross the boundary: they are caught and reported as
//!   `KNZ_PANIC`.

use std::ffi::{c_char, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;

use crate::api::{parse_verify, ApiError, Package, Session};
use knz_core::package::Verify;

pub type KnzStatus = i32;
pub const KNZ_OK: KnzStatus = 0;
/// The call failed; `out` holds `{"code", "message"}`.
pub const KNZ_ERROR: KnzStatus = 1;
/// An internal invariant broke. The handle remains valid.
pub const KNZ_PANIC: KnzStatus = 2;

pub const KNZ_VERIFY_FULL: u32 = 0;
pub const KNZ_VERIFY_INDEX: u32 = 1;
pub const KNZ_VERIFY_NONE: u32 = 2;

/// Largest archive [`knz_package_open_bytes`] copies. Larger packages are
/// opened from disk with [`knz_package_open`], which maps them.
pub const KNZ_MAX_PACKAGE_BYTES: usize = 512 << 20;
/// Largest JSON payload a `*_call` function reads.
pub const KNZ_MAX_CALL_BYTES: usize = 16 << 20;

/// An owned byte buffer allocated by this library.
#[repr(C)]
pub struct KnzBuffer {
    pub ptr: *mut u8,
    pub len: usize,
    pub cap: usize,
}

impl KnzBuffer {
    const EMPTY: Self = Self { ptr: std::ptr::null_mut(), len: 0, cap: 0 };

    fn from_string(text: String) -> Self {
        let mut bytes = std::mem::ManuallyDrop::new(text.into_bytes());
        Self { ptr: bytes.as_mut_ptr(), len: bytes.len(), cap: bytes.capacity() }
    }
}

/// A borrowed view into a package's archive memory.
#[repr(C)]
pub struct KnzSlice {
    pub ptr: *const u8,
    pub len: usize,
    /// Offset of the bytes in the `.knznav` file, for hosts that map the file themselves.
    pub file_offset: u64,
    /// Non-zero when `file_offset` is a multiple of 64.
    pub aligned: u8,
}

/// Opaque package handle.
pub struct KnzPackage(Package);

/// Opaque session handle.
pub struct KnzSession {
    session: Mutex<Session>,
    /// What the session publishes for maps, reachable without `session`'s lock.
    #[cfg(feature = "render")]
    bridge: crate::bridge::MapBridge,
}

impl KnzSession {
    fn lock(&self) -> std::sync::MutexGuard<'_, Session> {
        // A panic in an earlier call poisons the lock but not the data model:
        // every mutation is applied before results are built.
        self.session.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Zeroes an out-parameter the caller handed in, if it handed one in.
fn clear<T>(out: *mut T, zero: T) {
    if !out.is_null() {
        // SAFETY: non-null, and writable storage for one `T` per each function's contract.
        // `write` does not read or drop what was there, which may be uninitialised.
        unsafe { out.write(zero) };
    }
}

fn write(out: *mut KnzBuffer, text: String) {
    clear(out, KnzBuffer::from_string(text));
}

fn panicked() -> ApiError {
    ApiError::new("panic", "internal error in knz-ffi")
}

/// Runs `body`, converting its result — or a panic — into a status and JSON.
fn guard(out: *mut KnzBuffer, body: impl FnOnce() -> Result<String, ApiError>) -> KnzStatus {
    clear(out, KnzBuffer::EMPTY);
    let (status, text) = match catch_unwind(AssertUnwindSafe(body)) {
        Ok(Ok(json)) => (KNZ_OK, json),
        Ok(Err(error)) => (KNZ_ERROR, error.to_json()),
        Err(_) => (KNZ_PANIC, panicked().to_json()),
    };
    write(out, text);
    status
}

/// Like [`guard`] for a call whose result is not JSON: `out` is written only on failure.
fn guard_quiet(out: *mut KnzBuffer, body: impl FnOnce() -> Result<(), ApiError>) -> KnzStatus {
    clear(out, KnzBuffer::EMPTY);
    let (status, error) = match catch_unwind(AssertUnwindSafe(body)) {
        Ok(Ok(())) => return KNZ_OK,
        Ok(Err(error)) => (KNZ_ERROR, error),
        Err(_) => (KNZ_PANIC, panicked()),
    };
    write(out, error.to_json());
    status
}

/// A caller's `(pointer, length)` as a slice: empty for a zero length, an
/// error for a null pointer with a non-zero length or a length above `max`.
///
/// # Safety
/// A non-null `data` is valid for reads of `len` bytes for `'a`.
unsafe fn bytes_arg<'a>(data: *const u8, len: usize, max: usize, name: &str) -> Result<&'a [u8], ApiError> {
    if len > max {
        return Err(ApiError::new("payload_too_large", format!("{name} is {len} bytes; the limit is {max}")));
    }
    if len == 0 {
        return Ok(&[]);
    }
    if data.is_null() {
        return Err(ApiError::new("invalid_argument", format!("{name} is null but its length is {len}")));
    }
    // SAFETY: non-null and valid for `len` bytes per this function's contract.
    Ok(unsafe { std::slice::from_raw_parts(data, len) })
}

fn null_argument(name: &str) -> ApiError {
    ApiError::new("invalid_argument", format!("{name} must not be null"))
}

/// # Safety
/// `text` is null or a NUL-terminated string valid for the duration of the call.
unsafe fn str_arg<'a>(text: *const c_char, name: &str) -> Result<&'a str, ApiError> {
    if text.is_null() {
        return Err(null_argument(name));
    }
    // SAFETY: non-null and NUL-terminated per this function's contract.
    unsafe { CStr::from_ptr(text) }.to_str().map_err(|_| ApiError::new("invalid_argument", format!("{name} is not valid UTF-8")))
}

fn verify_arg(mode: u32) -> Result<Verify, ApiError> {
    match mode {
        KNZ_VERIFY_FULL => parse_verify("full"),
        KNZ_VERIFY_INDEX => parse_verify("index"),
        KNZ_VERIFY_NONE => parse_verify("none"),
        other => Err(ApiError::new("invalid_argument", format!("unknown verify mode {other}"))),
    }
}

fn hand_out(package: Package, out_package: *mut *mut KnzPackage) -> Result<String, ApiError> {
    if out_package.is_null() {
        return Err(null_argument("out_package"));
    }
    let info = package.info().to_string();
    // SAFETY: non-null, and writable per the caller's contract.
    unsafe { out_package.write(Box::into_raw(Box::new(KnzPackage(package)))) };
    Ok(info)
}

/// The ABI version this library implements; compare with `KNZ_ABI_VERSION`.
#[no_mangle]
pub extern "C" fn knz_abi_version() -> u32 {
    crate::ABI_VERSION
}

/// Memory-maps and opens the package at `path`. On `KNZ_OK`, `*out_package`
/// receives a handle and `out` the package info JSON.
///
/// # Safety
/// `path` must be a NUL-terminated UTF-8 string. `out_package` must point to
/// writable storage for one pointer. `out` must be null or point to writable
/// storage for one `KnzBuffer`. The file must not be truncated or rewritten
/// while any handle to the package is alive.
#[cfg(not(target_arch = "wasm32"))]
#[no_mangle]
pub unsafe extern "C" fn knz_package_open(path: *const c_char, verify: u32, out_package: *mut *mut KnzPackage, out: *mut KnzBuffer) -> KnzStatus {
    clear(out_package, std::ptr::null_mut());
    guard(out, || {
        // SAFETY: forwarded from this function's contract.
        let path = unsafe { str_arg(path, "path") }?;
        hand_out(Package::open_path(path, verify_arg(verify)?)?, out_package)
    })
}

/// Opens a package from memory. The bytes are copied once; the caller keeps
/// ownership of `data`. Prefer [`knz_package_open`] for files on disk. An
/// archive above [`KNZ_MAX_PACKAGE_BYTES`] is refused before it is copied.
///
/// # Safety
/// `data` must be valid for reads of `len` bytes. `out_package` and `out`
/// as for [`knz_package_open`].
#[no_mangle]
pub unsafe extern "C" fn knz_package_open_bytes(data: *const u8, len: usize, verify: u32, out_package: *mut *mut KnzPackage, out: *mut KnzBuffer) -> KnzStatus {
    clear(out_package, std::ptr::null_mut());
    guard(out, || {
        if data.is_null() {
            return Err(null_argument("data"));
        }
        if out_package.is_null() {
            return Err(null_argument("out_package"));
        }
        let verify = verify_arg(verify)?;
        // SAFETY: `data` is valid for `len` bytes per this function's contract.
        let bytes = unsafe { bytes_arg(data, len, KNZ_MAX_PACKAGE_BYTES, "data") }?.to_vec();
        hand_out(Package::from_vec(bytes, verify)?, out_package)
    })
}

/// A second handle to the same package (shares the archive memory).
///
/// # Safety
/// `package` must be null or a live handle from this library.
#[no_mangle]
pub unsafe extern "C" fn knz_package_clone(package: *const KnzPackage) -> *mut KnzPackage {
    // SAFETY: null or live per this function's contract.
    match unsafe { package.as_ref() } {
        Some(package) => Box::into_raw(Box::new(KnzPackage(package.0.clone()))),
        None => std::ptr::null_mut(),
    }
}

/// Releases one handle. The archive is unmapped when the last handle and the
/// last session using the package are gone.
///
/// # Safety
/// `package` must be null or a live handle, and must not be used afterwards.
#[no_mangle]
pub unsafe extern "C" fn knz_package_free(package: *mut KnzPackage) {
    if !package.is_null() {
        // SAFETY: a live handle created by `Box::into_raw` in this module.
        drop(unsafe { Box::from_raw(package) });
    }
}

/// The package's load generation: the first half of every result fence. Zero for a null handle.
///
/// # Safety
/// `package` must be null or a live handle.
#[no_mangle]
pub unsafe extern "C" fn knz_package_generation(package: *const KnzPackage) -> u64 {
    // SAFETY: null or live per this function's contract.
    unsafe { package.as_ref() }.map_or(0, |package| package.0.generation())
}

/// Writes JSON describing the package: `what` is `"info"` or `"pois"`.
///
/// # Safety
/// `package` must be a live handle, `what` a NUL-terminated string, `out`
/// null or writable storage for one `KnzBuffer`.
#[no_mangle]
pub unsafe extern "C" fn knz_package_describe(package: *const KnzPackage, what: *const c_char, out: *mut KnzBuffer) -> KnzStatus {
    guard(out, || {
        // SAFETY: forwarded from this function's contract.
        let package = unsafe { package.as_ref() }.ok_or_else(|| null_argument("package"))?;
        // SAFETY: forwarded from this function's contract.
        match unsafe { str_arg(what, "what") }? {
            "info" => Ok(package.0.info().to_string()),
            "pois" => Ok(package.0.pois().to_string()),
            other => Err(ApiError::new("invalid_argument", format!("unknown description {other:?}"))),
        }
    })
}

/// Zero-copy access to a STORE-compressed GLB. On `KNZ_OK`, `*out_slice`
/// points into the package's archive memory and stays valid until the last
/// handle to the package is freed. `out` is written only on failure.
///
/// # Safety
/// `package` must be a live handle, `path` a NUL-terminated string,
/// `out_slice` writable storage for one `KnzSlice`, `out` null or writable
/// storage for one `KnzBuffer`.
#[no_mangle]
pub unsafe extern "C" fn knz_package_glb(package: *const KnzPackage, path: *const c_char, out_slice: *mut KnzSlice, out: *mut KnzBuffer) -> KnzStatus {
    clear(out_slice, KnzSlice { ptr: std::ptr::null(), len: 0, file_offset: 0, aligned: 0 });
    guard_quiet(out, || {
        // SAFETY: forwarded from this function's contract.
        let package = unsafe { package.as_ref() }.ok_or_else(|| null_argument("package"))?;
        if out_slice.is_null() {
            return Err(null_argument("out_slice"));
        }
        // SAFETY: forwarded from this function's contract.
        let glb = package.0.glb(unsafe { str_arg(path, "path") }?)?;
        // A package opened here is mapped or owned, never read through a source: its GLBs are views that live as long as it.
        let std::borrow::Cow::Borrowed(bytes) = glb.bytes else {
            return Err(ApiError::new("internal", "the GLB is a copy, not a view of the archive"));
        };
        let slice = KnzSlice { ptr: bytes.as_ptr(), len: bytes.len(), file_offset: glb.file_offset, aligned: u8::from(glb.aligned) };
        // SAFETY: non-null, and writable per this function's contract.
        unsafe { out_slice.write(slice) };
        Ok(())
    })
}

/// Starts a navigation session pinned to `package`. The session keeps the
/// package alive on its own; the handle may be freed independently. Null
/// when `package` is null.
///
/// # Safety
/// `package` must be null or a live handle.
#[no_mangle]
pub unsafe extern "C" fn knz_session_new(package: *const KnzPackage) -> *mut KnzSession {
    // SAFETY: null or live per this function's contract.
    match unsafe { package.as_ref() } {
        Some(package) => {
            let session = Session::new(&package.0);
            Box::into_raw(Box::new(KnzSession {
                #[cfg(feature = "render")]
                bridge: session.bridge(),
                session: Mutex::new(session),
            }))
        }
        None => std::ptr::null_mut(),
    }
}

/// Stages `package` as an update for `session` without disturbing the trip
/// in progress. `out` receives `{"staged", "fence"}`; `staged` is false when
/// `package` is not a newer load than the session already has. Commit it
/// between trips with the `"package.commit_staged"` method.
///
/// # Safety
/// `session` and `package` must be live handles, `out` null or writable
/// storage for one `KnzBuffer`.
#[no_mangle]
pub unsafe extern "C" fn knz_session_stage_package(session: *const KnzSession, package: *const KnzPackage, out: *mut KnzBuffer) -> KnzStatus {
    guard(out, || {
        // SAFETY: forwarded from this function's contract.
        let session = unsafe { session.as_ref() }.ok_or_else(|| null_argument("session"))?;
        // SAFETY: forwarded from this function's contract.
        let package = unsafe { package.as_ref() }.ok_or_else(|| null_argument("package"))?;
        let mut session = session.lock();
        let staged = session.stage_package(&package.0);
        Ok(serde_json::json!({ "staged": staged, "fence": session.fence() }).to_string())
    })
}

/// # Safety
/// `session` must be null or a live handle, and must not be used afterwards.
#[no_mangle]
pub unsafe extern "C" fn knz_session_free(session: *mut KnzSession) {
    if !session.is_null() {
        // SAFETY: a live handle created by `Box::into_raw` in this module.
        drop(unsafe { Box::from_raw(session) });
    }
}

/// Invokes `method` with a JSON `payload` (may be null when `payload_len` is
/// zero). Methods and their payloads are listed on
/// [`Session::call`](crate::api::Session::call) and in the header. A null
/// `payload` with a non-zero length, or a payload above
/// [`KNZ_MAX_CALL_BYTES`], is refused without being read.
///
/// # Safety
/// `session` must be a live handle, `method` a NUL-terminated string,
/// `payload` valid for reads of `payload_len` bytes, `out` null or writable
/// storage for one `KnzBuffer`.
#[no_mangle]
pub unsafe extern "C" fn knz_session_call(
    session: *const KnzSession,
    method: *const c_char,
    payload: *const u8,
    payload_len: usize,
    out: *mut KnzBuffer,
) -> KnzStatus {
    guard(out, || {
        // SAFETY: forwarded from this function's contract.
        let session = unsafe { session.as_ref() }.ok_or_else(|| null_argument("session"))?;
        // SAFETY: forwarded from this function's contract.
        let method = unsafe { str_arg(method, "method") }?;
        // SAFETY: valid for `payload_len` bytes per this function's contract.
        let payload = unsafe { bytes_arg(payload, payload_len, KNZ_MAX_CALL_BYTES, "payload") }?;
        session.lock().call(method, payload)
    })
}

/// Releases a buffer this library wrote. A zeroed buffer is ignored.
///
/// # Safety
/// `buffer` must be zeroed or exactly as written by this library, and must
/// not be freed twice.
#[no_mangle]
pub unsafe extern "C" fn knz_buffer_free(buffer: KnzBuffer) {
    if !buffer.ptr.is_null() {
        // SAFETY: `ptr`/`len`/`cap` came from a `Vec<u8>` leaked in `KnzBuffer::from_string`.
        drop(unsafe { Vec::from_raw_parts(buffer.ptr, buffer.len, buffer.cap) });
    }
}

#[cfg(feature = "render")]
pub mod map;

#[cfg(test)]
mod tests;
