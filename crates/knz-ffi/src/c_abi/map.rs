//! `knz_map_*`: the map view in the C ABI (feature `render`).
//!
//! On top of the conventions of [`super`]:
//!
//! * Every struct starts with `struct_size`. The caller sets it to the size
//!   it compiled against; the library reads and writes no further than the
//!   smaller of that and its own. A struct too small to hold the fields of
//!   ABI 2 is refused. [`KnzLabelAnchor`] is written by the library only,
//!   which stamps each record with its size.
//! * Positions and lengths are logical points; only [`KnzViewport`] carries
//!   physical pixels.
//! * A map handle has its own lock and never takes the session's: a route
//!   being planned cannot hold up a frame.
//! * The frame loop — [`knz_map_gesture`], [`knz_map_render_frame`] —
//!   exchanges no JSON and allocates nothing in steady state.
//!
//! The one `unsafe` step of drawing to a native surface, turning the host's
//! `CAMetalLayer*` or `ANativeWindow*` into a [`wgpu::Surface`], is here and
//! nowhere else; `knz-render` forbids `unsafe` and only ever sees the result.

use std::ffi::{c_char, c_void};
use std::mem::size_of;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Mutex, MutexGuard};

use knz_position::Tier;
use knz_render::FrameStatus;
use knz_scene::{ViewMode, Viewport};

use super::{bytes_arg, clear, guard, guard_quiet, null_argument, str_arg, KnzBuffer, KnzPackage, KnzSession, KnzStatus, KNZ_MAX_CALL_BYTES};
use crate::api::ApiError;
use crate::map::{Frame, Map};

/// Most records a label buffer may have room for: [`KNZ_MAX_CALL_BYTES`] of them.
pub const KNZ_MAX_LABELS: usize = KNZ_MAX_CALL_BYTES / size_of::<KnzLabelAnchor>();

/// [`KnzFrameOut::pacing`]: nothing moves; pause the display link.
pub const KNZ_PACING_IDLE: u8 = 0;
/// Only route chevrons flow, or a frame is still owed: 30 fps.
pub const KNZ_PACING_SLOW: u8 = 1;
/// The camera or a storey is animating: every refresh.
pub const KNZ_PACING_FULL: u8 = 2;

/// [`KnzFrameOut::surface_status`]: drawn and handed to the compositor.
pub const KNZ_SURFACE_PRESENTED: u8 = 0;
/// Not drawn: no surface, a zero-sized one, suspended or occluded.
pub const KNZ_SURFACE_SKIPPED: u8 = 1;
/// The surface is gone: detach it and attach a new one.
pub const KNZ_SURFACE_LOST: u8 = 2;

pub const KNZ_VIEW_PLAN_2D: u8 = 0;
pub const KNZ_VIEW_OBLIQUE_3D: u8 = 1;

/// [`KnzLabelAnchor::flags`]: the POI last selected by `map.pick` or `map.focus_poi`.
pub const KNZ_LABEL_SELECTED: u8 = 1 << 0;
/// A storey's name tag rather than a POI.
pub const KNZ_LABEL_FLOOR_TAG: u8 = 1 << 1;

/// [`KnzPositionAnchor::flags`]: the session has a position estimate; the other fields are meaningful.
pub const KNZ_POSITION_PRESENT: u8 = 1 << 0;
/// Its storey is on show (not cut away or ghosted): draw the dot solid.
pub const KNZ_POSITION_FLOOR_SHOWN: u8 = 1 << 1;
/// `heading_screen_rad` is meaningful.
pub const KNZ_POSITION_HAS_HEADING: u8 = 1 << 2;
/// The engine is committed to the storey.
pub const KNZ_POSITION_FLOOR_LOCKED: u8 = 1 << 3;
/// The anchor is inside the viewport.
pub const KNZ_POSITION_ON_SCREEN: u8 = 1 << 4;
/// [`KnzPositionAnchor::floor`] when the position's storey has no mesh.
pub const KNZ_FLOOR_NONE: u8 = 0xff;

/// The view's size, density and the logical padding other UI covers.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct KnzViewport {
    /// `sizeof(KnzViewport)` as the caller compiled it.
    pub struct_size: u32,
    /// Drawable size in physical pixels.
    pub width_px: u32,
    pub height_px: u32,
    /// Pixels per logical point (`UIScreen.scale`, `DisplayMetrics.density`).
    pub scale_factor: f32,
    /// Logical points covered at each edge: status bar, bottom sheet, rails.
    pub pad_top_pt: f32,
    pub pad_right_pt: f32,
    pub pad_bottom_pt: f32,
    pub pad_left_pt: f32,
}

/// One label to draw this frame. Exactly 20 bytes.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KnzLabelAnchor {
    /// 20, written by the library.
    pub struct_size: u16,
    /// `0` landmark, `1` facility, `2` tenant.
    pub tier: u8,
    /// `KNZ_LABEL_*` bits.
    pub flags: u8,
    /// Index into the `map.labels_catalog` array.
    pub label_id: u32,
    /// Logical points from the left and top edges of the view.
    pub x_pt: f32,
    pub y_pt: f32,
    /// Normalised depth, for ordering against the position dot.
    pub depth: f32,
}

/// The traveller's position projected for this frame.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KnzPositionAnchor {
    pub struct_size: u32,
    /// `KNZ_POSITION_*` bits; zero when the session has no estimate.
    pub flags: u8,
    /// `0` manual, `1` anchor, `2` sensor, `3` radio.
    pub tier: u8,
    /// Index of the position's storey, or [`KNZ_FLOOR_NONE`].
    pub floor: u8,
    pub reserved: u8,
    pub x_pt: f32,
    pub y_pt: f32,
    /// Radius of the accuracy disc on screen.
    pub accuracy_radius_pt: f32,
    /// Heading on screen, radians clockwise from straight up.
    pub heading_screen_rad: f32,
    /// 1-sigma horizontal uncertainty in metres.
    pub accuracy_m: f32,
    pub reserved2: u32,
    /// Sequence number of the estimate: unchanged means only the camera moved.
    pub seq: u64,
}

/// What [`knz_map_render_frame`] did and found.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KnzFrameOut {
    /// In: `sizeof(KnzFrameOut)` as the caller compiled it. Out: the bytes written.
    pub struct_size: u32,
    /// `KNZ_PACING_*`: how soon to call again.
    pub pacing: u8,
    pub active_floor: u8,
    /// `KNZ_VIEW_*`.
    pub view_mode: u8,
    /// `KNZ_SURFACE_*`.
    pub surface_status: u8,
    /// Records written to the caller's label buffer.
    pub visible_labels: u32,
    /// Labels on show before the buffer's capacity cut them off.
    pub labels_total: u32,
    /// The session's fence. A generation other than the map's package means
    /// the session committed an update: build a new map from the new package.
    pub package_generation: u64,
    pub overlay_revision: u64,
    pub position: KnzPositionAnchor,
}

const _: () = {
    assert!(size_of::<KnzViewport>() == 32);
    assert!(size_of::<KnzLabelAnchor>() == 20);
    assert!(size_of::<KnzPositionAnchor>() == 40);
    assert!(size_of::<KnzFrameOut>() == 72);
};

impl KnzFrameOut {
    const ZERO: Self = Self {
        struct_size: 0,
        pacing: 0,
        active_floor: 0,
        view_mode: 0,
        surface_status: 0,
        visible_labels: 0,
        labels_total: 0,
        package_generation: 0,
        overlay_revision: 0,
        position: KnzPositionAnchor {
            struct_size: 0,
            flags: 0,
            tier: 0,
            floor: 0,
            reserved: 0,
            x_pt: 0.0,
            y_pt: 0.0,
            accuracy_radius_pt: 0.0,
            heading_screen_rad: 0.0,
            accuracy_m: 0.0,
            reserved2: 0,
            seq: 0,
        },
    };

    fn new(frame: &Frame, visible_labels: u32, labels_total: u32) -> Self {
        let narrow = |v: usize| u8::try_from(v).unwrap_or(u8::MAX);
        let mut out = Self {
            struct_size: size_of::<Self>() as u32,
            pacing: frame.pacing as u8,
            active_floor: narrow(frame.active_floor),
            view_mode: match frame.view_mode {
                ViewMode::Plan2d => KNZ_VIEW_PLAN_2D,
                ViewMode::Oblique3d => KNZ_VIEW_OBLIQUE_3D,
            },
            surface_status: match frame.status {
                FrameStatus::Presented => KNZ_SURFACE_PRESENTED,
                FrameStatus::Skipped => KNZ_SURFACE_SKIPPED,
                FrameStatus::SurfaceLost => KNZ_SURFACE_LOST,
            },
            visible_labels,
            labels_total,
            package_generation: frame.fence.package_generation,
            overlay_revision: frame.fence.overlay_revision,
            ..Self::ZERO
        };
        out.position.struct_size = size_of::<KnzPositionAnchor>() as u32;
        if let Some(p) = &frame.position {
            let a = &p.anchor;
            let bit = |on: bool, flag: u8| if on { flag } else { 0 };
            out.position = KnzPositionAnchor {
                flags: KNZ_POSITION_PRESENT
                    | bit(a.floor_shown, KNZ_POSITION_FLOOR_SHOWN)
                    | bit(a.heading_screen_rad.is_some(), KNZ_POSITION_HAS_HEADING)
                    | bit(p.floor_locked, KNZ_POSITION_FLOOR_LOCKED)
                    | bit(a.on_screen, KNZ_POSITION_ON_SCREEN),
                tier: match p.tier {
                    Tier::Manual => 0,
                    Tier::Anchor => 1,
                    Tier::Sensor => 2,
                    Tier::Radio => 3,
                },
                floor: a.floor.map_or(KNZ_FLOOR_NONE, |f| narrow(f).min(KNZ_FLOOR_NONE - 1)),
                x_pt: a.x,
                y_pt: a.y,
                accuracy_radius_pt: a.accuracy_radius_pt,
                heading_screen_rad: a.heading_screen_rad.unwrap_or(0.0),
                accuracy_m: p.accuracy_m,
                seq: p.seq,
                ..out.position
            };
        }
        out
    }
}

/// Opaque map handle.
pub struct KnzMap(Mutex<Map>);

// A host calls a map from its UI thread and its render thread alike.
const _: fn() = || {
    fn shared_across_threads<T: Send + Sync>() {}
    shared_across_threads::<KnzMap>();
};

impl KnzMap {
    fn lock(&self) -> MutexGuard<'_, Map> {
        // A panic mid-call leaves the scene's plain values intact: the next frame redraws from them.
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The caller's viewport, whatever size of struct it compiled against.
///
/// # Safety
/// `viewport` is null or points to a struct that starts with a `u32
/// struct_size` and is readable for that many bytes.
unsafe fn viewport_arg(viewport: *const KnzViewport) -> Result<Viewport, ApiError> {
    if viewport.is_null() {
        return Err(null_argument("viewport"));
    }
    // SAFETY: non-null; `struct_size` is the first field of every version of the struct.
    let given = unsafe { viewport.cast::<u32>().read_unaligned() } as usize;
    if given < size_of::<KnzViewport>() {
        return Err(ApiError::new("invalid_argument", format!("viewport.struct_size is {given}; ABI 2 needs {}", size_of::<KnzViewport>())));
    }
    // SAFETY: readable for `given >= size_of::<KnzViewport>()` bytes per this function's contract.
    let v = unsafe { viewport.read_unaligned() };
    Ok(Viewport::new(v.width_px, v.height_px).with_scale_factor(v.scale_factor).with_padding_pt(v.pad_top_pt, v.pad_right_pt, v.pad_bottom_pt, v.pad_left_pt))
}

/// Creates a map of `package`. With a `session` (may be null) the map draws
/// that session's route and position, and reports its fence, without ever
/// taking the session's lock. The package's scene is decoded here unless an
/// earlier map of the same package already did; nothing is uploaded to a GPU
/// until a surface is attached. On `KNZ_OK`, `*out_map` receives the handle
/// and `out` `{"package_generation", "label_count", "view"}`.
///
/// The map keeps the package alive; both handles passed in may be freed
/// independently of it.
///
/// # Safety
/// `package` must be a live handle, `session` null or a live handle,
/// `out_map` writable storage for one pointer, `out` null or writable
/// storage for one `KnzBuffer`.
#[no_mangle]
pub unsafe extern "C" fn knz_map_new(package: *const KnzPackage, session: *const KnzSession, out_map: *mut *mut KnzMap, out: *mut KnzBuffer) -> KnzStatus {
    clear(out_map, std::ptr::null_mut());
    guard(out, || {
        // SAFETY: forwarded from this function's contract.
        let package = unsafe { package.as_ref() }.ok_or_else(|| null_argument("package"))?;
        if out_map.is_null() {
            return Err(null_argument("out_map"));
        }
        // SAFETY: null or live per this function's contract. Only the bridge is read: the session's lock is not taken.
        let bridge = unsafe { session.as_ref() }.map(|session| session.bridge.clone());
        let map = Map::new(&package.0, bridge)?;
        let described = map.describe().to_string();
        // SAFETY: non-null, and writable per this function's contract.
        unsafe { out_map.write(Box::into_raw(Box::new(KnzMap(Mutex::new(map))))) };
        Ok(described)
    })
}

/// Destroys a map. A surface still attached is detached first, with the same
/// guarantee as [`knz_map_detach_surface`].
///
/// # Safety
/// `map` must be null or a live handle, and must not be used afterwards.
#[no_mangle]
pub unsafe extern "C" fn knz_map_free(map: *mut KnzMap) {
    if !map.is_null() {
        // SAFETY: a live handle created by `Box::into_raw` in `knz_map_new`.
        let map = unsafe { Box::from_raw(map) };
        let _ = catch_unwind(AssertUnwindSafe(move || drop(map)));
    }
}

/// # Safety
/// `layer` is a valid `CAMetalLayer*` that stays alive until the surface is detached.
#[cfg(target_vendor = "apple")]
unsafe fn metal_surface(instance: &wgpu::Instance, layer: *mut c_void) -> Result<wgpu::Surface<'static>, ApiError> {
    // SAFETY: a valid layer per this function's contract.
    unsafe { instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(layer)) }
        .map_err(|e| ApiError::new("surface_unusable", e.to_string()))
}

/// # Safety
/// `window` is a valid `ANativeWindow*` that stays alive until the surface is detached.
#[cfg(target_os = "android")]
unsafe fn android_surface(instance: &wgpu::Instance, window: std::ptr::NonNull<c_void>) -> Result<wgpu::Surface<'static>, ApiError> {
    use wgpu::rwh::{AndroidDisplayHandle, AndroidNdkWindowHandle, RawDisplayHandle, RawWindowHandle};
    let target = wgpu::SurfaceTargetUnsafe::RawHandle {
        raw_display_handle: Some(RawDisplayHandle::Android(AndroidDisplayHandle::new())),
        raw_window_handle: RawWindowHandle::AndroidNdk(AndroidNdkWindowHandle::new(window)),
    };
    // SAFETY: a valid window per this function's contract.
    unsafe { instance.create_surface_unsafe(target) }.map_err(|e| ApiError::new("surface_unusable", e.to_string()))
}

fn unsupported(what: &str, platform: &str) -> ApiError {
    ApiError::new("unsupported_platform", format!("{what} can only be attached on {platform}"))
}

/// What attaching a surface is on every platform. In this order:
///
/// 1. Whatever is wrong with the rest of the call, a surface attached before
///    is detached. The host is replacing it and may release its window as
///    soon as the call returns, successful or not: nothing may be left
///    pointing at it.
/// 2. The new handle and the viewport are checked. Nothing of the map has
///    changed yet, and a refused call changes nothing but step 1.
/// 3. `attach` makes the surface and hands it to the map with the viewport.
///
/// # Safety
/// `map` is null or a live handle. `viewport` is as for [`viewport_arg`].
/// `out` is null or writable storage for one `KnzBuffer`.
unsafe fn attach_surface(
    map: *const KnzMap,
    native: *mut c_void,
    native_name: &str,
    viewport: *const KnzViewport,
    out: *mut KnzBuffer,
    attach: impl FnOnce(&mut Map, std::ptr::NonNull<c_void>, Viewport) -> Result<(), ApiError>,
) -> KnzStatus {
    guard(out, || {
        // SAFETY: null or live per this function's contract.
        let map = unsafe { map.as_ref() }.ok_or_else(|| null_argument("map"))?;
        let mut map = map.lock();
        map.detach_surface();
        let native = std::ptr::NonNull::new(native).ok_or_else(|| null_argument(native_name))?;
        // SAFETY: forwarded from this function's contract.
        let viewport = unsafe { viewport_arg(viewport) }?;
        Map::check_viewport(&viewport)?;
        attach(&mut map, native, viewport)?;
        Ok(map.describe().to_string())
    })
}

/// Attaches a `CAMetalLayer` (iOS, macOS) and adopts `viewport`. The device,
/// pipelines and meshes are created on the first attach of a map and kept
/// across detaches. A surface attached before is detached first, with the
/// same guarantee as [`knz_map_detach_surface`].
///
/// Fails with `invalid_argument` for a null layer or a viewport
/// [`knz_map_set_viewport`] would refuse, and `unsupported_platform` off
/// Apple platforms. On any failure the map has no surface — the one attached
/// before is gone too — and keeps the viewport it had.
///
/// # Safety
/// `map` must be a live handle. `ca_metal_layer` must be null or a valid
/// `CAMetalLayer*` that stays alive until [`knz_map_detach_surface`] or
/// [`knz_map_free`] returns. `viewport` must be null or point to a
/// `KnzViewport` whose `struct_size` is set. `out` must be null or writable
/// storage for one `KnzBuffer`.
#[no_mangle]
pub unsafe extern "C" fn knz_map_attach_metal_layer(
    map: *const KnzMap,
    ca_metal_layer: *mut c_void,
    viewport: *const KnzViewport,
    out: *mut KnzBuffer,
) -> KnzStatus {
    let attach = |map: &mut Map, layer: std::ptr::NonNull<c_void>, viewport: Viewport| {
        #[cfg(target_vendor = "apple")]
        {
            // SAFETY: a valid layer, alive until detach, per this function's contract.
            map.attach_surface(viewport, |instance| unsafe { metal_surface(instance, layer.as_ptr()) })
        }
        #[cfg(not(target_vendor = "apple"))]
        {
            let _ = (map, layer, viewport);
            Err(unsupported("a CAMetalLayer", "iOS and macOS"))
        }
    };
    // SAFETY: forwarded from this function's contract.
    unsafe { attach_surface(map, ca_metal_layer, "ca_metal_layer", viewport, out, attach) }
}

/// Attaches an `ANativeWindow` (Android) and adopts `viewport`. As
/// [`knz_map_attach_metal_layer`]: `invalid_argument` for a null window or a
/// refused viewport, `unsupported_platform` off Android, and no surface —
/// old or new — on any failure.
///
/// The library does not acquire the window: the caller's reference (from
/// `ANativeWindow_fromSurface`) must be held until the surface is detached,
/// and released after.
///
/// # Safety
/// `map` must be a live handle. `a_native_window` must be null or a valid
/// `ANativeWindow*` that stays alive until [`knz_map_detach_surface`] or
/// [`knz_map_free`] returns. `viewport` and `out` as for
/// [`knz_map_attach_metal_layer`].
#[no_mangle]
pub unsafe extern "C" fn knz_map_attach_android_window(
    map: *const KnzMap,
    a_native_window: *mut c_void,
    viewport: *const KnzViewport,
    out: *mut KnzBuffer,
) -> KnzStatus {
    let attach = |map: &mut Map, window: std::ptr::NonNull<c_void>, viewport: Viewport| {
        #[cfg(target_os = "android")]
        {
            // SAFETY: a valid window, alive until detach, per this function's contract.
            map.attach_surface(viewport, |instance| unsafe { android_surface(instance, window) })
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = window;
            // On a development host this function refuses before it reaches
            // the renderer, and the linker would drop the renderer as dead
            // code: `size-gate.sh` would then pass by weighing a library with
            // no renderer in it. Its builds keep the attach path reachable
            // behind an outcome the optimiser cannot see through, so the host
            // number holds what a phone build holds. Never set otherwise.
            #[cfg(knz_size_gate)]
            map.attach_surface(viewport, |_| std::hint::black_box(Err(unsupported("an ANativeWindow", "Android"))))?;
            let _ = (map, viewport);
            Err(unsupported("an ANativeWindow", "Android"))
        }
    };
    // SAFETY: forwarded from this function's contract.
    unsafe { attach_surface(map, a_native_window, "a_native_window", viewport, out, attach) }
}

/// Adopts a new size, density or padding: call it from layout and
/// `surfaceChanged`, and whenever a sheet or bar changes what it covers. The
/// swapchain is resized; the view stays where it is (`map.frame_route` or
/// `map.frame_station` re-fit it). A viewport with a zero width or height
/// parks the surface until one with an area arrives.
///
/// Refused with `invalid_argument`, changing nothing: a `scale_factor`
/// outside 0.05 to 64 (a NaN included), a width or height above 65536
/// logical points (`width_px / scale_factor`), and a padding that is not
/// from 0 to 65536 points.
///
/// # Safety
/// `map` must be a live handle, `viewport` null or a `KnzViewport` whose
/// `struct_size` is set, `out` null or writable storage for one `KnzBuffer`.
#[no_mangle]
pub unsafe extern "C" fn knz_map_set_viewport(map: *const KnzMap, viewport: *const KnzViewport, out: *mut KnzBuffer) -> KnzStatus {
    guard_quiet(out, || {
        // SAFETY: forwarded from this function's contract.
        let map = unsafe { map.as_ref() }.ok_or_else(|| null_argument("map"))?;
        // SAFETY: forwarded from this function's contract.
        let viewport = unsafe { viewport_arg(viewport) }?;
        map.lock().set_viewport(viewport)
    })
}

/// Stops (non-zero) or resumes (zero) drawing. Suspending returns only once
/// the GPU has finished everything submitted: call it from
/// `applicationWillResignActive` / `onPause` and return from the handler
/// after it has. While suspended, [`knz_map_render_frame`] skips. A null
/// `map` is ignored.
///
/// # Safety
/// `map` must be null or a live handle.
#[no_mangle]
pub unsafe extern "C" fn knz_map_set_suspended(map: *const KnzMap, suspended: u8) {
    // SAFETY: null or live per this function's contract.
    if let Some(map) = unsafe { map.as_ref() } {
        let _ = catch_unwind(AssertUnwindSafe(|| map.lock().set_suspended(suspended != 0)));
    }
}

/// Lets go of the surface, synchronously: when this returns the GPU is idle
/// and the swapchain destroyed, and the host may release its window. Call it
/// from `surfaceDestroyed` / `willMove(toWindow: nil)` before returning.
/// Safe to call with nothing attached, any number of times. A null `map` is ignored.
///
/// # Safety
/// `map` must be null or a live handle.
#[no_mangle]
pub unsafe extern "C" fn knz_map_detach_surface(map: *const KnzMap) {
    // SAFETY: null or live per this function's contract.
    if let Some(map) = unsafe { map.as_ref() } {
        let _ = catch_unwind(AssertUnwindSafe(|| map.lock().detach_surface()));
    }
}

/// One step of a touch gesture, in logical points and radians: drag by
/// `(pan_dx_pt, pan_dy_pt)`, pinch by `zoom_factor` about the centroid
/// `(cx_pt, cy_pt)` (`> 1` zooms in, `1` leaves the zoom alone), twist by
/// `d_azimuth_rad`, tilt by `d_tilt_rad`. A step is ignored whole when any
/// value is not finite, when `zoom_factor` is outside 1e-4 to 1e4, or when
/// it would move the view to a position that is not finite (a drag of 3e38
/// points). A null `map` is ignored.
///
/// # Safety
/// `map` must be null or a live handle.
#[no_mangle]
pub unsafe extern "C" fn knz_map_gesture(
    map: *const KnzMap,
    cx_pt: f32,
    cy_pt: f32,
    pan_dx_pt: f32,
    pan_dy_pt: f32,
    zoom_factor: f32,
    d_azimuth_rad: f32,
    d_tilt_rad: f32,
) {
    // SAFETY: null or live per this function's contract.
    if let Some(map) = unsafe { map.as_ref() } {
        let _ = catch_unwind(AssertUnwindSafe(|| map.lock().gesture(cx_pt, cy_pt, pan_dx_pt, pan_dy_pt, zoom_factor, d_azimuth_rad, d_tilt_rad)));
    }
}

/// Advances the map by `dt_s` seconds (non-finite counts as zero), applies
/// what the session published since the last frame, and draws to the
/// attached surface.
///
/// `labels` receives up to `labels_max` records, most important first: a
/// buffer smaller than the set on show keeps the landmarks and the highest
/// priorities. The whole buffer is zeroed first; it need not be aligned. A
/// `labels_max` above [`KNZ_MAX_LABELS`] is refused with `invalid_argument`
/// and nothing is written to `labels`. `*out_frame` reports what happened;
/// its `struct_size` must be set before the call.
///
/// Without a surface, with a zero-sized one, or while suspended, the frame
/// is `KNZ_SURFACE_SKIPPED` and everything else is still reported: labels
/// and position stay current for a host that draws them over a placeholder.
/// `out_err` is written only on failure.
///
/// # Safety
/// `map` must be a live handle. `labels` must be valid for writes of
/// `labels_max` records (null only when `labels_max` is zero). `out_frame`
/// must point to a `KnzFrameOut` whose `struct_size` is set. `out_err` must
/// be null or writable storage for one `KnzBuffer`.
#[no_mangle]
pub unsafe extern "C" fn knz_map_render_frame(
    map: *const KnzMap,
    dt_s: f32,
    labels: *mut KnzLabelAnchor,
    labels_max: usize,
    out_frame: *mut KnzFrameOut,
    out_err: *mut KnzBuffer,
) -> KnzStatus {
    // The caller's `struct_size` bounds every write to `*out_frame`, including the zeroing.
    let frame_size = if out_frame.is_null() {
        0
    } else {
        // SAFETY: non-null; `struct_size` is the first field of every version of the struct.
        (unsafe { out_frame.cast::<u32>().read_unaligned() } as usize).min(size_of::<KnzFrameOut>())
    };
    let write_frame = |frame: KnzFrameOut| {
        if frame_size >= size_of::<u32>() {
            let frame = KnzFrameOut { struct_size: frame_size as u32, ..frame };
            // SAFETY: `out_frame` is writable for `frame_size` bytes, which is at most the size of `frame`.
            unsafe { std::ptr::copy_nonoverlapping((&raw const frame).cast::<u8>(), out_frame.cast::<u8>(), frame_size) };
        }
    };
    write_frame(KnzFrameOut::ZERO);
    guard_quiet(out_err, || {
        // The label buffer first, so that it is zeroed whatever else is wrong with the call.
        let label_bytes = labels_max
            .checked_mul(size_of::<KnzLabelAnchor>())
            .filter(|bytes| *bytes <= KNZ_MAX_CALL_BYTES)
            .ok_or_else(|| ApiError::new("invalid_argument", format!("labels_max is {labels_max}; the limit is {KNZ_MAX_LABELS} records")))?;
        if labels.is_null() && labels_max > 0 {
            return Err(ApiError::new("invalid_argument", format!("labels is null but labels_max is {labels_max}")));
        }
        if label_bytes > 0 {
            // SAFETY: valid for writes of `labels_max` records, which is `label_bytes` bytes, per this
            // function's contract. Zeroed as bytes: like the records below, the buffer need not be aligned.
            unsafe { std::ptr::write_bytes(labels.cast::<u8>(), 0, label_bytes) };
        }
        // SAFETY: forwarded from this function's contract.
        let map = unsafe { map.as_ref() }.ok_or_else(|| null_argument("map"))?;
        if out_frame.is_null() {
            return Err(null_argument("out_frame"));
        }
        if frame_size < size_of::<KnzFrameOut>() {
            return Err(ApiError::new("invalid_argument", format!("out_frame.struct_size is too small; ABI 2 needs {}", size_of::<KnzFrameOut>())));
        }
        let mut map = map.lock();
        let frame = map.render_frame(dt_s);
        let shown = map.frame_labels();
        let total = shown.len();
        let mut written = 0;
        for (slot, label) in shown.take(labels_max).enumerate() {
            let bit = |on: bool, flag: u8| if on { flag } else { 0 };
            let record = KnzLabelAnchor {
                struct_size: size_of::<KnzLabelAnchor>() as u16,
                tier: label.tier,
                flags: bit(label.selected, KNZ_LABEL_SELECTED) | bit(label.floor_tag, KNZ_LABEL_FLOOR_TAG),
                label_id: label.label_id,
                x_pt: label.x_pt,
                y_pt: label.y_pt,
                depth: label.depth,
            };
            // SAFETY: `slot < labels_max`, inside the buffer the caller vouched for.
            unsafe { labels.add(slot).write_unaligned(record) };
            written = slot + 1;
        }
        write_frame(KnzFrameOut::new(&frame, written as u32, u32::try_from(total).unwrap_or(u32::MAX)));
        Ok(())
    })
}

/// Invokes a low-frequency `method` with a JSON `payload` (may be null when
/// `payload_len` is zero). Methods are listed on
/// [`Map::call`](crate::map::Map::call) and in the header. Size and null
/// checks as for [`knz_session_call`](super::knz_session_call).
///
/// # Safety
/// `map` must be a live handle, `method` a NUL-terminated string, `payload`
/// valid for reads of `payload_len` bytes, `out` null or writable storage
/// for one `KnzBuffer`.
#[no_mangle]
pub unsafe extern "C" fn knz_map_call(map: *const KnzMap, method: *const c_char, payload: *const u8, payload_len: usize, out: *mut KnzBuffer) -> KnzStatus {
    guard(out, || {
        // SAFETY: forwarded from this function's contract.
        let map = unsafe { map.as_ref() }.ok_or_else(|| null_argument("map"))?;
        // SAFETY: forwarded from this function's contract.
        let method = unsafe { str_arg(method, "method") }?;
        // SAFETY: valid for `payload_len` bytes per this function's contract.
        let payload = unsafe { bytes_arg(payload, payload_len, KNZ_MAX_CALL_BYTES, "payload") }?;
        map.lock().call(method, payload)
    })
}

#[cfg(test)]
mod tests;
