//! Drives `knz_map_*` as a host would — raw pointers, caller-owned buffers —
//! on a synthetic station and without a GPU: a map with no surface does
//! everything but draw.

use std::collections::HashMap;
use std::ffi::CString;
use std::mem::{offset_of, size_of};
use std::ptr;
use std::sync::mpsc;
use std::time::Duration;

use knz_scene::testkit::{nodes, synthetic_station, StationOptions, UNIT_TICKET_OFFICE};
use serde_json::{json, Value};

use super::super::tests::{empty, take};
use super::super::{
    knz_package_describe, knz_package_free, knz_package_generation, knz_package_open_bytes, knz_session_call, knz_session_free, knz_session_new,
    knz_session_stage_package, KNZ_ERROR, KNZ_OK, KNZ_VERIFY_FULL,
};
use super::*;

const LABEL_ROOM: usize = 96;
const NOW_MS: i64 = 1_800_000_000_000;

fn viewport(width_px: u32, height_px: u32, scale_factor: f32) -> KnzViewport {
    KnzViewport {
        struct_size: size_of::<KnzViewport>() as u32,
        width_px,
        height_px,
        scale_factor,
        pad_top_pt: 0.0,
        pad_right_pt: 0.0,
        pad_bottom_pt: 0.0,
        pad_left_pt: 0.0,
    }
}

fn blank_frame() -> KnzFrameOut {
    KnzFrameOut { struct_size: size_of::<KnzFrameOut>() as u32, ..KnzFrameOut::ZERO }
}

fn blank_label() -> KnzLabelAnchor {
    KnzLabelAnchor { struct_size: 0, tier: 0, flags: 0, label_id: 0, x_pt: 0.0, y_pt: 0.0, depth: 0.0 }
}

fn open_package() -> *mut KnzPackage {
    let bytes = synthetic_station(&StationOptions::v1_2()).build();
    let (mut package, mut out) = (ptr::null_mut(), empty());
    assert_eq!(unsafe { knz_package_open_bytes(bytes.as_ptr(), bytes.len(), KNZ_VERIFY_FULL, &mut package, &mut out) }, KNZ_OK);
    take(out);
    package
}

/// A package, a session and a map of it, as an app holds them.
struct Host {
    package: *mut KnzPackage,
    session: *mut KnzSession,
    map: *mut KnzMap,
}

/// A map handle to hand to another thread, as a render thread holds one.
struct Shared(*mut KnzMap);
// SAFETY: a map handle serialises its own calls.
unsafe impl Send for Shared {}

impl Shared {
    fn map(&self) -> *mut KnzMap {
        self.0
    }
}

fn render(map: *const KnzMap, dt_s: f32, labels: &mut [KnzLabelAnchor]) -> KnzFrameOut {
    let (mut frame, mut error) = (blank_frame(), empty());
    let status = unsafe { knz_map_render_frame(map, dt_s, labels.as_mut_ptr(), labels.len(), &mut frame, &mut error) };
    assert_eq!(status, KNZ_OK);
    assert!(error.ptr.is_null(), "a frame that succeeds allocates no error");
    assert_eq!(frame.struct_size as usize, size_of::<KnzFrameOut>());
    frame
}

impl Host {
    /// A phone in portrait at one pixel per point.
    fn open() -> Self {
        let host = Self::open_without_viewport();
        host.set_viewport(&viewport(390, 844, 1.0));
        host
    }

    fn open_without_viewport() -> Self {
        let package = open_package();
        let session = unsafe { knz_session_new(package) };
        let (mut map, mut out) = (ptr::null_mut(), empty());
        assert_eq!(unsafe { knz_map_new(package, session, &mut map, &mut out) }, KNZ_OK);
        let described = take(out);
        assert_eq!(described["package_generation"].as_u64(), Some(unsafe { knz_package_generation(package) }));
        assert!(described["label_count"].as_u64().unwrap() > 20);
        assert_eq!(described["view"]["mode"], "plan_2d");
        Self { package, session, map }
    }

    fn set_viewport(&self, viewport: &KnzViewport) {
        let mut out = empty();
        assert_eq!(unsafe { knz_map_set_viewport(self.map, viewport, &mut out) }, KNZ_OK);
        assert!(out.ptr.is_null());
    }

    /// One frame with room for every label.
    fn frame(&self, dt_s: f32) -> (KnzFrameOut, Vec<KnzLabelAnchor>) {
        let mut labels = vec![blank_label(); LABEL_ROOM];
        let frame = render(self.map, dt_s, &mut labels);
        assert_eq!(frame.visible_labels, frame.labels_total, "{LABEL_ROOM} records hold every label of the fixture");
        labels.truncate(frame.visible_labels as usize);
        assert!(labels.iter().all(|l| l.struct_size == 20));
        (frame, labels)
    }

    /// Frames until the animations have run out.
    fn settle(&self) -> (KnzFrameOut, Vec<KnzLabelAnchor>) {
        for _ in 0..400 {
            let (frame, labels) = self.frame(0.1);
            if frame.pacing != KNZ_PACING_FULL {
                return (frame, labels);
            }
        }
        panic!("the map never came to rest");
    }

    fn call(&self, method: &str, payload: Value) -> (KnzStatus, Value) {
        let method = CString::new(method).unwrap();
        let payload = if payload.is_null() { Vec::new() } else { serde_json::to_vec(&payload).unwrap() };
        let mut out = empty();
        let status = unsafe { knz_map_call(self.map, method.as_ptr(), payload.as_ptr(), payload.len(), &mut out) };
        (status, take(out))
    }

    fn ok(&self, method: &str, payload: Value) -> Value {
        let (status, value) = self.call(method, payload);
        assert_eq!(status, KNZ_OK, "{method}: {value}");
        value
    }

    fn err(&self, method: &str, payload: Value) -> String {
        let (status, value) = self.call(method, payload);
        assert_eq!(status, KNZ_ERROR, "{method}: {value}");
        value["code"].as_str().expect("error code").to_owned()
    }

    fn session(&self, method: &str, payload: Value) -> Value {
        let method_c = CString::new(method).unwrap();
        let payload = serde_json::to_vec(&payload).unwrap();
        let mut out = empty();
        let status = unsafe { knz_session_call(self.session, method_c.as_ptr(), payload.as_ptr(), payload.len(), &mut out) };
        let value = take(out);
        assert_eq!(status, KNZ_OK, "{method}: {value}");
        value
    }

    fn catalog(&self) -> Vec<Value> {
        self.ok("map.labels_catalog", Value::Null)["labels"].as_array().unwrap().clone()
    }

    fn label_id(&self, poi_id: &str) -> u32 {
        let catalog = self.catalog();
        let entry = catalog.iter().find(|l| l["poi_id"] == poi_id).unwrap_or_else(|| panic!("{poi_id} has a label"));
        entry["label_id"].as_u64().unwrap() as u32
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        unsafe {
            knz_map_free(self.map);
            knz_session_free(self.session);
            knz_package_free(self.package);
        }
    }
}

fn by_id(labels: &[KnzLabelAnchor]) -> HashMap<u32, (f32, f32)> {
    labels.iter().map(|l| (l.label_id, (l.x_pt, l.y_pt))).collect()
}

/// Locker bays reach hosts through the POI JSON, under the unchanged ABI.
#[test]
fn describe_pois_carries_locker_bays_by_size() {
    let package = open_package();
    let (what, mut out) = (CString::new("pois").unwrap(), empty());
    assert_eq!(unsafe { knz_package_describe(package, what.as_ptr(), &mut out) }, KNZ_OK);
    let pois = take(out);
    let pois = pois.as_array().unwrap();
    let lockers = pois.iter().find(|p| p["poi_id"] == "poi-lockers").expect("locker POI");
    assert_eq!(lockers["locker_bays"], json!({ "small": 1, "medium": 1, "large": 1 }));
    assert!(pois.iter().filter(|p| p["poi_id"] != "poi-lockers").all(|p| p["locker_bays"].is_null()));
    unsafe { knz_package_free(package) };
}

#[test]
fn struct_layouts_are_the_ones_the_header_declares() {
    assert_eq!(size_of::<KnzViewport>(), 32);
    assert_eq!((offset_of!(KnzViewport, struct_size), offset_of!(KnzViewport, width_px), offset_of!(KnzViewport, scale_factor)), (0, 4, 12));
    assert_eq!(offset_of!(KnzViewport, pad_left_pt), 28);

    assert_eq!(size_of::<KnzLabelAnchor>(), 20);
    assert_eq!(std::mem::align_of::<KnzLabelAnchor>(), 4);
    assert_eq!((offset_of!(KnzLabelAnchor, struct_size), offset_of!(KnzLabelAnchor, tier), offset_of!(KnzLabelAnchor, flags)), (0, 2, 3));
    assert_eq!((offset_of!(KnzLabelAnchor, label_id), offset_of!(KnzLabelAnchor, x_pt), offset_of!(KnzLabelAnchor, depth)), (4, 8, 16));

    assert_eq!(size_of::<KnzPositionAnchor>(), 40);
    assert_eq!((offset_of!(KnzPositionAnchor, flags), offset_of!(KnzPositionAnchor, x_pt), offset_of!(KnzPositionAnchor, seq)), (4, 8, 32));

    assert_eq!(size_of::<KnzFrameOut>(), 96);
    assert_eq!((offset_of!(KnzFrameOut, pacing), offset_of!(KnzFrameOut, surface_status), offset_of!(KnzFrameOut, visible_labels)), (4, 7, 8));
    assert_eq!((offset_of!(KnzFrameOut, labels_total), offset_of!(KnzFrameOut, package_generation), offset_of!(KnzFrameOut, position)), (12, 16, 32));
    assert_eq!(
        (
            offset_of!(KnzFrameOut, load_stage),
            offset_of!(KnzFrameOut, active_floor_3d),
            offset_of!(KnzFrameOut, ready_floors_count),
            offset_of!(KnzFrameOut, total_floors_count),
            offset_of!(KnzFrameOut, floors_3d_mask),
            offset_of!(KnzFrameOut, floors_plan_mask),
            offset_of!(KnzFrameOut, load_i),
            offset_of!(KnzFrameOut, pip_flags),
            offset_of!(KnzFrameOut, pip_transition_index),
        ),
        (72, 73, 74, 75, 76, 80, 84, 88, 92)
    );
    // Every struct leads with its size.
    assert_eq!((offset_of!(KnzFrameOut, struct_size), offset_of!(KnzPositionAnchor, struct_size)), (0, 0));
}

#[test]
fn attaching_fails_cleanly_for_a_null_surface_a_bad_viewport_or_the_wrong_platform() {
    let host = Host::open();
    let good = viewport(1170, 2532, 3.0);
    let code = |status: KnzStatus, out: KnzBuffer| {
        assert_eq!(status, KNZ_ERROR);
        take(out)["code"].as_str().unwrap().to_owned()
    };
    type Attach = unsafe extern "C" fn(*const KnzMap, *mut c_void, *const KnzViewport, *mut KnzBuffer) -> KnzStatus;
    // Never dereferenced: both checks below fail before the pointer is used.
    let surface = ptr::NonNull::<c_void>::dangling().as_ptr();
    for attach in [knz_map_attach_metal_layer as Attach, knz_map_attach_android_window as Attach] {
        let mut out = empty();
        assert_eq!(code(unsafe { attach(host.map, ptr::null_mut(), &good, &mut out) }, out), "invalid_argument");
        let mut out = empty();
        assert_eq!(code(unsafe { attach(ptr::null(), surface, &good, &mut out) }, out), "invalid_argument");
        let mut out = empty();
        assert_eq!(code(unsafe { attach(host.map, surface, ptr::null(), &mut out) }, out), "invalid_argument");
        // A caller built against a struct too small to carry the padding.
        let truncated = KnzViewport { struct_size: 16, ..good };
        let mut out = empty();
        assert_eq!(code(unsafe { attach(host.map, surface, &truncated, &mut out) }, out), "invalid_argument");
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        let mut out = empty();
        assert_eq!(code(unsafe { knz_map_attach_metal_layer(host.map, surface, &good, &mut out) }, out), "unsupported_platform");
    }
    #[cfg(not(target_os = "android"))]
    {
        let mut out = empty();
        assert_eq!(code(unsafe { knz_map_attach_android_window(host.map, surface, &good, &mut out) }, out), "unsupported_platform");
    }

    // None of it attached anything or took the refused viewport: the map carries on as it was.
    let (frame, labels) = host.settle();
    assert_eq!(frame.surface_status, KNZ_SURFACE_SKIPPED);
    assert!(!labels.is_empty() && labels.iter().all(|l| l.x_pt <= 390.0 && l.y_pt <= 844.0));
}

#[test]
fn without_a_surface_frames_are_skipped_and_detach_is_idempotent() {
    let host = Host::open();
    let generation = unsafe { knz_package_generation(host.package) };
    for _ in 0..3 {
        unsafe { knz_map_detach_surface(host.map) };
        let (frame, labels) = host.frame(1.0 / 60.0);
        assert_eq!(frame.surface_status, KNZ_SURFACE_SKIPPED);
        // Nothing moves and nothing can be drawn: the display link may stop.
        assert_eq!(frame.pacing, KNZ_PACING_IDLE);
        assert_eq!(frame.view_mode, KNZ_VIEW_PLAN_2D);
        assert_eq!((frame.package_generation, frame.overlay_revision), (generation, 0));
        assert_eq!(frame.position.flags, 0, "no position has been fixed");
        // The host still gets its labels, to draw over a placeholder. No padding hides any: the whole
        // station's framing fills the width less a 23 pt margin either side (6% of a phone's width), close
        // enough that four labels and more stand clear of each other.
        assert!(labels.len() > 3, "{} labels", labels.len());
        assert!(labels.iter().all(|l| l.x_pt.is_finite() && l.y_pt.is_finite() && (0.0..=390.0).contains(&l.x_pt) && (0.0..=844.0).contains(&l.y_pt)));
    }
    // Null handles are ignored by the calls that cannot report an error.
    unsafe {
        knz_map_detach_surface(ptr::null());
        knz_map_set_suspended(ptr::null(), 1);
        knz_map_gesture(ptr::null(), 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0);
        knz_map_free(ptr::null_mut());
    }
}

#[test]
fn a_suspended_map_skips_frames_and_asks_for_none() {
    let host = Host::open();
    host.session(
        "route.plan",
        json!({ "from": { "node_id": nodes::ENTRANCE }, "to": { "node_id": nodes::PLATFORM_3F }, "profile": "shortest", "now_unix_ms": NOW_MS }),
    );
    let (frame, _) = host.settle();
    assert_eq!(frame.pacing, KNZ_PACING_SLOW, "chevrons flow along the route");

    unsafe { knz_map_set_suspended(host.map, 1) };
    unsafe { knz_map_set_suspended(host.map, 1) };
    for _ in 0..3 {
        let (frame, labels) = host.frame(1.0 / 60.0);
        assert_eq!(frame.surface_status, KNZ_SURFACE_SKIPPED);
        assert_eq!(frame.pacing, KNZ_PACING_IDLE, "nothing may be drawn in the background, chevrons included");
        assert!(!labels.is_empty());
    }
    // Detaching while suspended, as a view torn down in the background does, is as safe as ever.
    unsafe { knz_map_detach_surface(host.map) };

    unsafe { knz_map_set_suspended(host.map, 0) };
    let (frame, _) = host.frame(1.0 / 60.0);
    assert_eq!((frame.surface_status, frame.pacing), (KNZ_SURFACE_SKIPPED, KNZ_PACING_SLOW));
}

#[test]
fn a_label_buffer_smaller_than_the_visible_set_keeps_the_most_important() {
    // A tablet in landscape: room for facilities and shops beside the landmarks.
    let host = Host::open_without_viewport();
    host.set_viewport(&viewport(1024, 768, 1.0));
    let (full, all) = host.settle();
    let total = full.labels_total as usize;
    assert!(total > 6, "{total} labels on show");
    assert!(all[0].tier == 0 && all[total - 1].tier > 0, "landmarks and more");
    // Landmarks first; the buffer's order is the order of importance.
    assert!(all.windows(2).all(|pair| pair[0].tier <= pair[1].tier));

    let sentinel = KnzLabelAnchor { struct_size: 0xbeef, tier: 0xaa, flags: 0xaa, label_id: 0xdead_beef, x_pt: -1.0, y_pt: -1.0, depth: -1.0 };
    let mut small = [sentinel; 6];
    let (room, beyond) = small.split_at_mut(3);
    let frame = render(host.map, 0.0, room);
    assert_eq!((frame.visible_labels, frame.labels_total as usize), (3, total));
    assert_eq!(room, &all[..3], "truncation drops the tail, never reorders");
    assert!(beyond.iter().all(|l| *l == sentinel), "nothing is written past labels_max");

    // No room at all is a valid way to ask how many there are.
    let (mut frame, mut error) = (blank_frame(), empty());
    assert_eq!(unsafe { knz_map_render_frame(host.map, 0.0, ptr::null_mut(), 0, &mut frame, &mut error) }, KNZ_OK);
    assert_eq!((frame.visible_labels, frame.labels_total as usize), (0, total));

    // A buffer with room to spare is zeroed past what was written.
    let mut large = vec![sentinel; total + 5];
    let frame = render(host.map, 0.0, &mut large);
    assert_eq!(frame.visible_labels as usize, total);
    assert_eq!(&large[..total], &all[..]);
    assert!(large[total..].iter().all(|l| *l == blank_label()));
}

#[test]
fn out_parameters_are_zeroed_on_every_error() {
    let host = Host::open();

    let (mut map, mut out) = (ptr::NonNull::<KnzMap>::dangling().as_ptr(), empty());
    assert_eq!(unsafe { knz_map_new(ptr::null(), host.session, &mut map, &mut out) }, KNZ_ERROR);
    assert!(map.is_null());
    assert_eq!(take(out)["code"], "invalid_argument");
    let mut out = empty();
    assert_eq!(unsafe { knz_map_new(host.package, host.session, ptr::null_mut(), &mut out) }, KNZ_ERROR);
    assert_eq!(take(out)["code"], "invalid_argument");

    let stale_frame = || {
        let mut frame = blank_frame();
        frame.pacing = 2;
        frame.visible_labels = 77;
        frame.labels_total = 77;
        frame.package_generation = u64::MAX;
        frame.position.flags = 0xff;
        frame.position.seq = u64::MAX;
        frame
    };
    let stale_label = KnzLabelAnchor { struct_size: 20, tier: 9, flags: 9, label_id: 9, x_pt: 9.0, y_pt: 9.0, depth: 9.0 };

    // A null map: nothing to render, and nothing left over from the caller's last frame.
    let (mut frame, mut labels, mut error) = (stale_frame(), [stale_label; 4], empty());
    assert_eq!(unsafe { knz_map_render_frame(ptr::null(), 0.016, labels.as_mut_ptr(), labels.len(), &mut frame, &mut error) }, KNZ_ERROR);
    assert_eq!(take(error)["code"], "invalid_argument");
    assert_eq!(frame, blank_frame());
    assert!(labels.iter().all(|l| *l == blank_label()));

    // A null label buffer that claims a capacity.
    let (mut frame, mut error) = (stale_frame(), empty());
    assert_eq!(unsafe { knz_map_render_frame(host.map, 0.016, ptr::null_mut(), 4, &mut frame, &mut error) }, KNZ_ERROR);
    assert_eq!(take(error)["code"], "invalid_argument");
    assert_eq!(frame, blank_frame());

    // A caller compiled against a smaller KnzFrameOut: refused, and not one byte past its struct is touched.
    let mut bytes = [0xaa_u8; size_of::<KnzFrameOut>()];
    bytes[..4].copy_from_slice(&16_u32.to_ne_bytes());
    let mut error = empty();
    let status = unsafe { knz_map_render_frame(host.map, 0.016, ptr::null_mut(), 0, bytes.as_mut_ptr().cast(), &mut error) };
    assert_eq!(status, KNZ_ERROR);
    assert_eq!(take(error)["code"], "invalid_argument");
    assert_eq!(bytes[..4], 16_u32.to_ne_bytes());
    assert!(bytes[4..16].iter().all(|b| *b == 0), "the part the caller owns is zeroed");
    assert!(bytes[16..].iter().all(|b| *b == 0xaa), "the rest is not ours to write");

    let mut error = empty();
    assert_eq!(unsafe { knz_map_render_frame(host.map, 0.016, ptr::null_mut(), 0, ptr::null_mut(), &mut error) }, KNZ_ERROR);
    assert_eq!(take(error)["code"], "invalid_argument");

    // A null payload with a length, as for the session.
    let method = CString::new("map.frame_station").unwrap();
    let mut out = empty();
    assert_eq!(unsafe { knz_map_call(host.map, method.as_ptr(), ptr::null(), 8, &mut out) }, KNZ_ERROR);
    assert_eq!(take(out)["code"], "invalid_argument");
    let mut out = empty();
    let nowhere = ptr::NonNull::<u8>::dangling().as_ptr();
    assert_eq!(unsafe { knz_map_call(host.map, method.as_ptr(), nowhere, KNZ_MAX_CALL_BYTES + 1, &mut out) }, KNZ_ERROR);
    assert_eq!(take(out)["code"], "payload_too_large");

    // The map is none the worse for any of it.
    assert_eq!(host.frame(0.0).0.surface_status, KNZ_SURFACE_SKIPPED);
}

#[test]
fn non_finite_gestures_viewports_and_time_steps_change_nothing() {
    let host = Host::open();
    let (_, before) = host.settle();
    let (nan, inf) = (f32::NAN, f32::INFINITY);
    let ignored: [[f32; 7]; 9] = [
        [nan, 0.0, 10.0, 10.0, 1.0, 0.0, 0.0],
        [0.0, inf, 10.0, 10.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, nan, 10.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 10.0, -inf, 1.0, 0.0, 0.0],
        [0.0, 0.0, 10.0, 10.0, nan, 0.0, 0.0],
        [0.0, 0.0, 10.0, 10.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 10.0, 10.0, -2.0, 0.0, 0.0],
        [0.0, 0.0, 10.0, 10.0, 1.0, nan, 0.0],
        [0.0, 0.0, 10.0, 10.0, 1.0, 0.0, inf],
    ];
    for [cx, cy, dx, dy, zoom, azimuth, tilt] in ignored {
        unsafe { knz_map_gesture(host.map, cx, cy, dx, dy, zoom, azimuth, tilt) };
    }
    for dt in [nan, inf, -inf, -1.0] {
        let (frame, labels) = host.frame(dt);
        assert_eq!(frame.pacing, KNZ_PACING_IDLE, "dt {dt}");
        assert_eq!(labels, before, "dt {dt}: the pan each of those steps carried was dropped with it");
    }

    for refused in [
        KnzViewport { scale_factor: nan, ..viewport(390, 844, 1.0) },
        KnzViewport { scale_factor: 0.0, ..viewport(390, 844, 1.0) },
        KnzViewport { scale_factor: inf, ..viewport(390, 844, 1.0) },
        KnzViewport { pad_bottom_pt: nan, ..viewport(390, 844, 1.0) },
        KnzViewport { pad_top_pt: -8.0, ..viewport(390, 844, 1.0) },
        KnzViewport { pad_left_pt: inf, ..viewport(390, 844, 1.0) },
    ] {
        let mut out = empty();
        assert_eq!(unsafe { knz_map_set_viewport(host.map, &refused, &mut out) }, KNZ_ERROR, "{refused:?}");
        assert_eq!(take(out)["code"], "invalid_argument");
    }
    assert_eq!(host.frame(0.0).1, before);
    assert_eq!(host.err("map.set_explode", json!({ "factor": 1e39 })), "invalid_request");
    assert_eq!(host.ok("map.pick", json!({ "x_pt": 1e39, "y_pt": 100.0 }))["hit"], Value::Null);

    // A real drag moves the labels with the finger, point for point.
    unsafe { knz_map_gesture(host.map, 195.0, 422.0, 24.0, -10.0, 1.0, 0.0, 0.0) };
    let (_, after) = host.frame(0.0);
    let (before, after) = (by_id(&before), by_id(&after));
    let moved: Vec<_> = before.iter().filter_map(|(id, was)| after.get(id).map(|now| (now.0 - was.0, now.1 - was.1))).collect();
    assert!(moved.len() > 2);
    assert!(moved.iter().all(|(dx, dy)| (dx - 24.0).abs() < 0.05 && (dy + 10.0).abs() < 0.05), "{moved:?}");
}

#[test]
fn only_a_new_size_resizes_the_swapchain() {
    // A sheet sends padding every frame it moves; a swapchain reconfigure per frame is a dropped frame.
    let host = Host::open_without_viewport();
    let map = || unsafe { &*host.map }.lock();
    host.set_viewport(&viewport(1170, 2532, 3.0));
    let resized = map().resize_calls;
    for pad_bottom_pt in [120.0, 120.002, 422.0, 0.0] {
        host.set_viewport(&KnzViewport { pad_bottom_pt, pad_top_pt: 47.0, ..viewport(1170, 2532, 3.0) });
        assert_eq!(map().scene().viewport().pad_bottom_pt, pad_bottom_pt, "the padding is adopted all the same");
    }
    assert_eq!(map().resize_calls, resized, "padding alone resizes nothing");
    host.set_viewport(&viewport(1170, 2400, 3.0));
    assert_eq!(map().resize_calls, resized + 1, "a new height does");
    host.set_viewport(&viewport(2532, 2400, 3.0));
    assert_eq!(map().resize_calls, resized + 2, "and a new width");
}

#[test]
fn labels_framing_and_taps_are_the_same_in_points_at_any_density() {
    let (one, three) = (Host::open(), Host::open_without_viewport());
    three.set_viewport(&viewport(1170, 2532, 3.0));
    let (_, at_1x) = one.settle();
    let (_, at_3x) = three.settle();
    assert_eq!(at_1x.len(), at_3x.len());
    for (a, b) in at_1x.iter().zip(&at_3x) {
        assert_eq!((a.label_id, a.tier), (b.label_id, b.tier));
        assert!((a.x_pt - b.x_pt).abs() < 0.01 && (a.y_pt - b.y_pt).abs() < 0.01, "{a:?} vs {b:?}");
    }
    let gate = at_1x.iter().find(|l| l.label_id == one.label_id("poi-gate")).expect("the gate is a landmark");
    let tap = json!({ "x_pt": gate.x_pt + 5.0, "y_pt": gate.y_pt - 4.0 });
    assert_eq!(one.ok("map.pick", tap.clone()), three.ok("map.pick", tap));

    // A half-height bottom sheet: the station is re-framed into the half that is left.
    assert!(at_1x.iter().any(|l| l.y_pt > 422.0));
    for host in [&one, &three] {
        let scale = if ptr::eq(host, &one) { 1.0 } else { 3.0 };
        host.set_viewport(&KnzViewport { pad_bottom_pt: 422.0, ..viewport((390.0 * scale) as u32, (844.0 * scale) as u32, scale) });
        host.ok("map.frame_station", Value::Null);
    }
    let (_, sheet_1x) = one.settle();
    let (_, sheet_3x) = three.settle();
    assert!(!sheet_1x.is_empty() && sheet_1x.iter().all(|l| l.y_pt <= 422.0), "every label clears the sheet");
    assert_eq!(by_id(&sheet_1x).len(), by_id(&sheet_3x).len());
    for (a, b) in sheet_1x.iter().zip(&sheet_3x) {
        assert!(a.label_id == b.label_id && (a.x_pt - b.x_pt).abs() < 0.01 && (a.y_pt - b.y_pt).abs() < 0.01, "{a:?} vs {b:?}");
    }
}

#[test]
fn a_tap_resolves_to_a_poi_id_and_can_select_it() {
    let host = Host::open();
    let (first, labels) = host.settle();
    let catalog = host.catalog();
    assert_eq!(catalog.len(), host.ok("map.labels_catalog", Value::Null)["labels"].as_array().unwrap().len());
    // The catalog is indexed by label_id and says what to draw for each.
    for (index, entry) in catalog.iter().enumerate() {
        assert_eq!(entry["label_id"], index);
        assert!(entry["kind"] == "poi" || entry["kind"] == "floor");
        assert!(entry["name"]["ja"].is_string() && entry["name"]["en"].is_string(), "{entry}");
    }
    let gate_id = host.label_id("poi-gate");
    assert_eq!(catalog[gate_id as usize]["name"]["en"], "Main Gate");
    assert_eq!(catalog[gate_id as usize]["level_id"], "level-1f");

    let gate = labels.iter().find(|l| l.label_id == gate_id).expect("the gate's label is on show");
    assert_eq!(gate.flags & 0x07, 0);
    let hit = host.ok("map.pick", json!({ "x_pt": gate.x_pt + 6.0, "y_pt": gate.y_pt + 6.0 }));
    assert_eq!(hit["hit"]["poi_id"], "poi-gate");
    assert_eq!(hit["hit"]["level_id"], "level-1f");
    // Looking is not selecting.
    assert!(host.frame(0.0).1.iter().all(|l| l.flags & KNZ_LABEL_SELECTED == 0));

    let hit = host.ok("map.pick", json!({ "x_pt": gate.x_pt, "y_pt": gate.y_pt, "select": true }));
    assert_eq!(hit["hit"]["poi_id"], "poi-gate");
    let selected: Vec<u32> = host.frame(0.0).1.iter().filter(|l| l.flags & KNZ_LABEL_SELECTED != 0).map(|l| l.label_id).collect();
    assert_eq!(selected, [gate_id]);

    // A tap on nothing clears the selection.
    let miss = host.ok("map.pick", json!({ "x_pt": -500.0, "y_pt": -500.0, "select": true }));
    assert_eq!(miss["hit"], Value::Null);
    assert!(host.frame(0.0).1.iter().all(|l| l.flags & KNZ_LABEL_SELECTED == 0));

    // Focusing a POI on another storey switches to it, selects it and brings its label on.
    assert_eq!(host.ok("map.focus_poi", json!({ "poi_id": "poi-platform-3", "select": true }))["focused"], true);
    let (frame, labels) = host.settle();
    let platform = host.label_id("poi-platform-3");
    assert!(frame.active_floor > first.active_floor, "the platform is upstairs");
    let shown = labels.iter().find(|l| l.label_id == platform).expect("the platform's label is on show");
    assert_eq!(shown.flags & KNZ_LABEL_SELECTED, KNZ_LABEL_SELECTED);
    assert!((shown.x_pt - 195.0).abs() < 2.0 && (shown.y_pt - 422.0).abs() < 2.0, "centred: {shown:?}");
    assert_eq!(host.err("map.focus_poi", json!({ "poi_id": "poi-nowhere" })), "unknown_poi");
}

#[test]
fn map_calls_drive_the_view_and_report_typed_errors() {
    let host = Host::open();
    let view = host.ok("map.set_floor", json!({ "level_id": "level-2f" }));
    assert_eq!(view["level_id"], "level-2f");
    let (frame, _) = host.settle();
    assert_eq!(u64::from(frame.active_floor), view["active_floor"].as_u64().unwrap());
    assert_eq!(host.ok("map.set_floor", json!({ "floor": 0 }))["active_floor"], 0);

    let view = host.ok("map.set_mode", json!({ "mode": "oblique_3d" }));
    assert_eq!(view["mode"], "oblique_3d");
    let (frame, labels) = host.frame(1.0 / 60.0);
    assert_eq!((frame.view_mode, frame.pacing), (KNZ_VIEW_OBLIQUE_3D, KNZ_PACING_FULL), "the camera swings round over several frames");
    assert_eq!(host.settle().0.pacing, KNZ_PACING_IDLE);
    // Storeys are stacked in 3D, so their name tags join the labels.
    assert!(labels.iter().chain(&host.frame(0.0).1).any(|l| l.flags & KNZ_LABEL_FLOOR_TAG != 0));

    // 3D opens on the active storey alone, its spread request kept for "All floors".
    assert_eq!(
        (view["cutaway_mode"].as_str(), view["cutaway"].as_str(), view["explode_max"].as_f64()),
        (Some("single_floor"), Some("single_floor"), Some(1.0))
    );
    assert!((view["explode_requested"].as_f64().unwrap() - 1.4).abs() < 1e-6, "{view}");
    let stack = host.ok("map.set_cutaway_mode", json!({ "mode": "stack" }));
    assert_eq!((stack["cutaway_mode"].as_str(), stack["cutaway"].as_str()), (Some("stack"), Some("cutaway")));
    assert!(stack["explode_max"].as_f64().unwrap() > 1.15 && stack["explode_max"].as_f64().unwrap() <= 2.2 + 1e-6, "{stack}");
    assert_eq!(host.ok("map.set_cutaway_mode", json!({ "mode": "single_floor" }))["cutaway_mode"], "single_floor");
    assert_eq!(host.ok("map.set_cutaway_mode", json!({ "mode": "cutaway" }))["cutaway_mode"], "stack", "\"cutaway\" is \"stack\"");
    assert_eq!(host.ok("map.set_cutaway_mode", json!({ "mode": "stack_ghost" }))["cutaway"], "ghost");
    assert_eq!(host.err("map.set_cutaway_mode", json!({ "mode": "exploded" })), "invalid_request");
    assert_eq!(host.ok("map.set_cutaway", json!({ "mode": "ghost" }))["cutaway"], "ghost");
    let spread = host.ok("map.set_explode", json!({ "factor": 3.5 }));
    assert_eq!(spread["explode_requested"].as_f64(), Some(3.5), "the request is kept as given: {spread}");
    assert!(spread["explode_max"].as_f64().unwrap() < 3.5, "and clamped by what the stack allows: {spread}");
    assert_eq!(host.ok("map.set_explode", json!({ "factor": 2.5 }))["explode"].as_f64().map(|v| v >= 1.0), Some(true));
    assert_eq!(host.ok("map.frame_route", Value::Null)["framed"], false, "there is no route to frame");

    // With reduced motion nothing eases: one frame and the map is at rest.
    assert_eq!(host.ok("map.set_reduced_motion", json!({ "reduced": true }))["reduced_motion"], true);
    assert_eq!(host.ok("map.set_theme", json!({ "scheme": "dark" }))["theme"], "dark");
    assert_eq!(host.ok("map.set_theme", json!({ "scheme": "light" }))["theme"], "light");
    assert_eq!(host.err("map.set_theme", json!({ "scheme": "sepia" })), "invalid_request");
    host.ok("map.set_mode", json!({ "mode": "plan_2d" }));
    let (frame, _) = host.frame(1.0 / 60.0);
    assert_eq!((frame.view_mode, frame.pacing), (KNZ_VIEW_PLAN_2D, KNZ_PACING_IDLE));

    assert_eq!(host.err("map.set_floor", json!({ "level_id": "level-9f" })), "unknown_level");
    assert_eq!(host.err("map.set_floor", json!({ "floor": 99 })), "unknown_level");
    assert_eq!(host.err("map.set_floor", json!({})), "invalid_request");
    assert_eq!(host.err("map.set_mode", json!({ "mode": "isometric" })), "invalid_request");
    assert_eq!(host.err("map.set_mode", json!({ "mode": "plan_2d", "extra": 1 })), "invalid_request");
    assert_eq!(host.err("map.fly_to", json!({ "span_m": 60.0, "extra": true })), "invalid_request");
    assert_eq!(host.err("map.set_obstacles", json!({ "rects": [{ "x": 0, "y": 0, "w": 10, "h": 10, "extra": 1 }] })), "invalid_request");
    assert_eq!(
        host.err("map.set_markers", json!({ "markers": [{ "id": 1, "class": "pin", "floor": 0, "east_m": 0, "north_m": 0, "extra": 1 }] })),
        "invalid_request"
    );
    assert_eq!(host.err("map.pick", json!({ "x_pt": "left" })), "invalid_request");
    assert_eq!(host.err("map.teleport", json!({})), "unknown_method");
    assert_eq!(host.err("route.plan", json!({})), "unknown_method", "session methods stay on the session");
}

#[test]
fn the_view_state_reports_where_the_camera_is_headed() {
    let host = Host::open();
    let close = |value: &Value, want: f64| (value.as_f64().unwrap() - want).abs() < 1e-4;
    host.ok("map.set_mode", json!({ "mode": "oblique_3d" }));
    let view = host.ok("map.fly_to", json!({ "azimuth_rad": 0.7, "span_m": 120.0 }));
    assert!(close(&view["azimuth_rad"], 0.7) && close(&view["span_m"], 120.0), "the goal, before any frame: {view}");
    assert!(view["tilt_rad"].as_f64().unwrap() > 0.0, "the oblique preset tilts: {view}");
    host.settle();
    // A twist turns the camera from where it is.
    unsafe { knz_map_gesture(host.map, 195.0, 422.0, 0.0, 0.0, 1.0, 0.25, 0.0) };
    assert!(close(&host.ok("map.set_explode", json!({ "factor": 1.0 }))["azimuth_rad"], 0.95));
    assert_eq!(host.ok("map.set_mode", json!({ "mode": "plan_2d" }))["tilt_rad"], 0.0);
}

#[test]
fn dropping_the_gpu_keeps_the_scene_and_the_view() {
    let host = Host::open();
    host.ok("map.set_mode", json!({ "mode": "oblique_3d" }));
    {
        // SAFETY: a live handle, used from this thread alone.
        let mut map = unsafe { &*host.map }.lock();
        assert!(!map.take_gpu_lost(), "no device, nothing lost");
        map.drop_gpu();
        assert!(!map.is_surface_attached());
        assert_eq!((map.take_gpu_error(), map.describe_gpu()), (None, None));
    }
    let (frame, labels) = host.settle();
    assert_eq!(frame.surface_status, KNZ_SURFACE_SKIPPED);
    assert!(!labels.is_empty(), "labels and the camera do not need a device");
    assert_eq!(frame.view_mode, KNZ_VIEW_OBLIQUE_3D);
}

#[test]
fn a_failed_mesh_build_fails_the_next_frame_once() {
    let host = Host::open();
    // As a mesh build on the library's thread reports a failure.
    unsafe { &*host.map }.lock().build_error = Some(ApiError::new("map_build_failed", "gpu_validation: out of memory"));
    let (mut frame, mut labels, mut error) = (blank_frame(), vec![blank_label(); LABEL_ROOM], empty());
    let status = unsafe { knz_map_render_frame(host.map, 0.0, labels.as_mut_ptr(), labels.len(), &mut frame, &mut error) };
    assert_eq!(status, KNZ_ERROR);
    assert_eq!(take(error)["code"], "map_build_failed");
    // Once: the frames after it run.
    host.frame(0.0);
}

#[test]
fn fly_to_puts_a_point_at_the_centre_and_a_heading_straight_up() {
    let host = Host::open();
    host.ok("map.set_reduced_motion", json!({ "reduced": true }));
    let pin = |poi: &str, timestamp_ms: u64| {
        let estimate = host.session("position.pin", json!({ "at": { "poi_id": poi }, "timestamp_ms": timestamp_ms }))["estimate"].clone();
        let xyz = estimate["xyz"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap() as f32).collect::<Vec<_>>();
        (xyz[0], xyz[1])
    };
    // Two places on 1F, the information desk north-west of the ticket office.
    let (from_e, from_n) = pin("poi-info", 1_000);
    let (to_e, to_n) = pin("poi-ticket-office", 2_000);
    let heading = (to_e - from_e).atan2(to_n - from_n);

    // Centre on the ticket office (the traveller's last fix) with the way from the desk pointing up.
    let view = host.ok("map.fly_to", json!({ "east": to_e, "north": to_n, "span_m": 60.0, "azimuth_rad": -heading }));
    assert_eq!(view["mode"], "plan_2d", "flying keeps the view mode");
    let (frame, _) = host.settle();
    let here = frame.position;
    assert!((here.x_pt - 195.0).abs() < 0.5 && (here.y_pt - 422.0).abs() < 0.5, "centred: ({}, {})", here.x_pt, here.y_pt);

    // The desk the traveller came from is now straight below the dot.
    pin("poi-info", 3_000);
    let (frame, _) = host.settle();
    let behind = frame.position;
    assert!((behind.x_pt - 195.0).abs() < 0.5, "straight below: x = {}", behind.x_pt);
    assert!(behind.y_pt > here.y_pt + 50.0, "below the centre: y = {}", behind.y_pt);

    assert_eq!(host.err("map.fly_to", json!({ "east": 1e39 })), "invalid_request");
    assert_eq!(host.err("map.fly_to", json!({ "bearing": 0.0 })), "invalid_request");
    host.ok("map.fly_to", json!({}));

    // Huge but finite coordinates stay inside the station instead of poisoning the camera.
    host.ok("map.fly_to", json!({ "east": 3e38, "north": -3e38, "span_m": 60.0 }));
    let (frame, _) = host.settle();
    let here = frame.position;
    assert!(here.x_pt.is_finite() && here.y_pt.is_finite(), "finite anchor: ({}, {})", here.x_pt, here.y_pt);
}

#[test]
fn the_map_follows_the_session_without_ever_taking_its_lock() {
    let host = Host::open();
    let generation = unsafe { knz_package_generation(host.package) };
    let pinned = host.session("position.pin", json!({ "at": { "node_id": nodes::ENTRANCE }, "timestamp_ms": 1_000 }));
    let planned = host.session(
        "route.plan",
        json!({ "from": { "node_id": nodes::ENTRANCE }, "to": { "node_id": nodes::PLATFORM_3F }, "profile": "shortest", "now_unix_ms": NOW_MS }),
    );
    assert_eq!(planned["outcome"], "route");

    // The session is busy — a long plan, a sensor batch — and stays busy while the map draws.
    let busy = unsafe { &*host.session }.session.lock().unwrap();
    let (sent, received) = mpsc::channel();
    let shared = Shared(host.map);
    let frames = std::thread::scope(|scope| {
        scope.spawn(move || {
            let mut labels = vec![blank_label(); LABEL_ROOM];
            let first = render(shared.map(), 1.0 / 60.0, &mut labels);
            unsafe { knz_map_gesture(shared.map(), 195.0, 422.0, 12.0, 0.0, 1.0, 0.0, 0.0) };
            let second = render(shared.map(), 1.0 / 60.0, &mut labels);
            let _ = sent.send((first, second));
        });
        let frames = received.recv_timeout(Duration::from_secs(30));
        // Released before the verdict, so a map that did wait for the session fails the test instead of hanging it.
        drop(busy);
        frames
    });
    let (first, second) = frames.expect("two frames rendered while the session's lock was held");

    let position = first.position;
    assert_eq!(position.struct_size as usize, size_of::<KnzPositionAnchor>());
    assert_eq!(position.flags & KNZ_POSITION_PRESENT, KNZ_POSITION_PRESENT);
    assert_eq!(position.flags & KNZ_POSITION_FLOOR_SHOWN, KNZ_POSITION_FLOOR_SHOWN, "the entrance is on the storey in view");
    assert_eq!(position.flags & KNZ_POSITION_ON_SCREEN, KNZ_POSITION_ON_SCREEN);
    assert_eq!(position.seq, pinned["estimate"]["seq"].as_u64().unwrap());
    assert_eq!(position.tier, 0, "a pin is a manual fix");
    assert_eq!(position.floor, first.active_floor);
    assert!((0.0..=390.0).contains(&position.x_pt) && (0.0..=844.0).contains(&position.y_pt));
    assert!(position.accuracy_m > 0.0 && position.accuracy_radius_pt == 0.0, "GPU draws the Explore halo, so screen radius is zeroed");
    // The dot is re-projected every frame: it moved with the drag though the estimate did not change.
    assert!((second.position.x_pt - position.x_pt - 12.0).abs() < 0.05, "{} → {}", position.x_pt, second.position.x_pt);
    assert_eq!(second.position.seq, position.seq);
    // The route is on the map: its chevrons want 30 fps, and there is something to frame.
    assert_eq!(first.pacing, KNZ_PACING_SLOW);
    assert_eq!(host.ok("map.frame_route", Value::Null)["framed"], true);
    assert_eq!((first.package_generation, first.overlay_revision), (generation, planned["fence"]["overlay_revision"].as_u64().unwrap()));

    // An outage moves the fence the frame reports.
    let blocked = host.session("asset.block", json!({ "asset_id": "ev-a" }));
    let (frame, _) = host.settle();
    assert_eq!(frame.overlay_revision, blocked["fence"]["overlay_revision"].as_u64().unwrap());
    assert!(frame.overlay_revision > first.overlay_revision);

    // The floor the traveller is not on: the dot is reported, marked as not on show.
    host.ok("map.set_floor", json!({ "level_id": "level-2f" }));
    let (frame, _) = host.settle();
    assert_eq!(frame.position.flags & (KNZ_POSITION_PRESENT | KNZ_POSITION_FLOOR_SHOWN), KNZ_POSITION_PRESENT);

    // The session moves to a new package: its route and position mean nothing on this map any more.
    let update = open_package();
    let mut out = empty();
    assert_eq!(unsafe { knz_session_stage_package(host.session, update, &mut out) }, KNZ_OK);
    assert_eq!(take(out)["staged"], true);
    assert_eq!(host.session("package.commit_staged", json!({}))["committed"], true);
    let (frame, _) = host.settle();
    assert_eq!(frame.package_generation, unsafe { knz_package_generation(update) });
    assert_ne!(frame.package_generation, generation, "the host sees it must build a map of the new package");
    assert_eq!(frame.position.flags, 0);
    assert_eq!(frame.pacing, KNZ_PACING_IDLE);
    assert_eq!(host.ok("map.frame_route", Value::Null)["framed"], false);
    unsafe { knz_package_free(update) };
}

#[test]
fn a_map_needs_no_session_and_maps_of_one_package_share_one_decode() {
    let package = open_package();
    let (mut first, mut second) = (ptr::null_mut(), ptr::null_mut());
    for map in [&mut first, &mut second] {
        let mut out = empty();
        assert_eq!(unsafe { knz_map_new(package, ptr::null(), map, &mut out) }, KNZ_OK);
        take(out);
    }
    let assets = |map: *mut KnzMap| unsafe { &*map }.lock().scene().assets().clone();
    assert!(assets(first).meshes.is_empty() && assets(second).meshes.is_empty(), "both maps open in Stage 0 with zero GLBs decoded");
    assert_eq!(assets(first).floors.len(), assets(second).floors.len());

    let mut out = empty();
    assert_eq!(unsafe { knz_map_set_viewport(first, &viewport(390, 844, 1.0), &mut out) }, KNZ_OK);
    let frame = render(first, 0.0, &mut []);
    assert_eq!((frame.package_generation, frame.overlay_revision), (unsafe { knz_package_generation(package) }, 0));
    assert!(frame.labels_total > 0 && frame.position.flags == 0);

    // The map keeps the package alive on its own.
    unsafe { knz_package_free(package) };
    assert!(render(first, 0.0, &mut []).labels_total > 0);
    unsafe {
        knz_map_free(first);
        knz_map_free(second);
    }
}

#[test]
fn a_failed_attach_lets_go_of_the_surface_attached_before_and_keeps_the_viewport() {
    // No GPU here, so no surface can be attached to be let go of: what is checked is that the detach
    // an attach owes is made, and made before the call is refused, on every way it can fail.
    let host = Host::open();
    let (_, before) = host.settle();
    let map = || unsafe { &*host.map }.lock();
    let was = map().scene().viewport();
    let good = viewport(1170, 2532, 3.0);
    // Never dereferenced: every call below fails before the pointer is used.
    let surface = ptr::NonNull::<c_void>::dangling().as_ptr();
    let refused: [(&str, *mut c_void, Option<KnzViewport>); 9] = [
        ("a null handle", ptr::null_mut(), Some(good)),
        ("a null viewport", surface, None),
        ("a viewport from a smaller struct", surface, Some(KnzViewport { struct_size: 16, ..good })),
        ("no density", surface, Some(KnzViewport { scale_factor: 0.0, ..good })),
        ("a NaN density", surface, Some(KnzViewport { scale_factor: f32::NAN, ..good })),
        ("a density of 1e-38", surface, Some(KnzViewport { scale_factor: 1e-38, ..good })),
        ("four thousand million pixels", surface, Some(KnzViewport { width_px: u32::MAX, ..good })),
        ("a negative padding", surface, Some(KnzViewport { pad_top_pt: -1.0, ..good })),
        ("a null handle and a bad viewport", ptr::null_mut(), Some(KnzViewport { scale_factor: f32::INFINITY, ..good })),
    ];
    type Attach = unsafe extern "C" fn(*const KnzMap, *mut c_void, *const KnzViewport, *mut KnzBuffer) -> KnzStatus;
    let attempt = |attach: Attach, what: &str, handle: *mut c_void, viewport: Option<&KnzViewport>, code: &str| {
        let detached = map().detach_calls;
        let mut out = empty();
        let status = unsafe { attach(host.map, handle, viewport.map_or(ptr::null(), ptr::from_ref), &mut out) };
        assert_eq!((status, take(out)["code"].as_str()), (KNZ_ERROR, Some(code)), "{what}");
        assert_eq!(map().detach_calls, detached + 1, "{what}: the surface attached before is let go of, and before anything is checked");
        assert!(!map().is_surface_attached(), "{what}");
        assert_eq!(map().scene().viewport(), was, "{what}: a refused attach adopts no viewport");
        assert_eq!(host.frame(0.0).0.surface_status, KNZ_SURFACE_SKIPPED, "{what}");
    };
    for attach in [knz_map_attach_metal_layer as Attach, knz_map_attach_android_window as Attach] {
        for (what, handle, viewport) in &refused {
            attempt(attach, what, *handle, viewport.as_ref(), "invalid_argument");
        }
        // A null map has nothing to detach, and is refused all the same.
        let mut out = empty();
        assert_eq!(unsafe { attach(ptr::null(), surface, &good, &mut out) }, KNZ_ERROR);
        assert_eq!(take(out)["code"], "invalid_argument");
    }
    // A call with nothing wrong but the platform detaches first too.
    #[cfg(not(target_vendor = "apple"))]
    attempt(knz_map_attach_metal_layer, "the wrong platform", surface, Some(&good), "unsupported_platform");
    #[cfg(not(target_os = "android"))]
    attempt(knz_map_attach_android_window, "the wrong platform", surface, Some(&good), "unsupported_platform");

    // Past the argument checks: a surface that cannot be made. Detached before the attempt and after it.
    {
        let mut map = map();
        let detached = map.detach_calls;
        let error =
            map.attach_surface(Viewport::new(1170, 2532).with_scale_factor(3.0), |_| Err(ApiError::new("surface_unusable", "no such window"))).unwrap_err();
        assert_eq!(error.code, "surface_unusable");
        assert_eq!(map.detach_calls, detached + 2);
        assert!(!map.is_surface_attached());
        assert_eq!(map.scene().viewport(), was, "a failed attach adopts no viewport");
        // A viewport that cannot be adopted: the old surface still goes, and no new one is ever made.
        let error = map.attach_surface(Viewport::new(u32::MAX, 844), |_| unreachable!("no surface is made for a refused viewport")).unwrap_err();
        assert_eq!(error.code, "invalid_argument");
        assert_eq!(map.detach_calls, detached + 3);
        assert!(!map.is_surface_attached());
    }

    // The map carries on as it was: nothing to draw to, every label where it stood.
    let (frame, labels) = host.settle();
    assert_eq!(frame.surface_status, KNZ_SURFACE_SKIPPED);
    assert_eq!(labels, before);
}

#[test]
fn extreme_finite_viewports_and_gestures_neither_allocate_nor_poison_the_view() {
    let host = Host::open();
    host.session("position.pin", json!({ "at": { "node_id": nodes::ENTRANCE }, "timestamp_ms": 1_000 }));
    let (_, before) = host.settle();
    let all_finite = |what: &str| {
        let (frame, labels) = host.frame(1.0 / 60.0);
        assert!(labels.iter().all(|l| l.x_pt.is_finite() && l.y_pt.is_finite() && l.depth.is_finite()), "{what}: {labels:?}");
        let p = frame.position;
        assert_eq!(p.flags & KNZ_POSITION_PRESENT, KNZ_POSITION_PRESENT, "{what}");
        assert!([p.x_pt, p.y_pt, p.accuracy_radius_pt, p.heading_screen_rad, p.accuracy_m].iter().all(|v| v.is_finite()), "{what}: {p:?}");
        let map = unsafe { &*host.map }.lock();
        let (rig, goal) = (map.scene().camera().rig(), map.scene().camera().goal());
        for v in [rig.x, rig.n, rig.y_m, rig.span, rig.azimuth, rig.tilt, rig.lens, goal.x, goal.n, goal.y_m, goal.span, goal.azimuth, goal.tilt, goal.lens] {
            assert!(v.is_finite(), "{what}: {rig:?} → {goal:?}");
        }
        (frame, labels)
    };

    // Finite, and absurd: each of these used to size the label grid, or divide into infinity.
    for refused in [
        viewport(390, 844, 1e-38),
        viewport(390, 844, 1e-3),
        viewport(390, 844, f32::MIN_POSITIVE),
        viewport(390, 844, 0.049),
        viewport(390, 844, 65.0),
        viewport(u32::MAX, 844, 1.0),
        viewport(390, u32::MAX, 64.0),
        viewport(u32::MAX, u32::MAX, 3.0),
        viewport(65_537, 844, 1.0),
        KnzViewport { pad_bottom_pt: 3e38, ..viewport(390, 844, 1.0) },
        KnzViewport { pad_left_pt: 65_537.0, ..viewport(390, 844, 1.0) },
    ] {
        let mut out = empty();
        assert_eq!(unsafe { knz_map_set_viewport(host.map, &refused, &mut out) }, KNZ_ERROR, "{refused:?}");
        assert_eq!(take(out)["code"], "invalid_argument", "{refused:?}");
        assert_eq!(all_finite("a refused viewport").1, before, "{refused:?} changed nothing");
    }

    // Gestures no finger makes. Each is ignored whole or stops at the edge of the station; none leaves a NaN behind.
    let (centre_x, centre_y) = (195.0, 422.0);
    for zoom in [1e-40, f32::MIN_POSITIVE, 1e-38, 3e38, f32::MAX] {
        unsafe { knz_map_gesture(host.map, centre_x, centre_y, 12.0, 12.0, zoom, 0.1, 0.0) };
        assert_eq!(all_finite("an extreme zoom").1, before, "zoom {zoom:e}: ignored whole, the drag it came with too");
    }
    for [cx, cy, dx, dy, zoom] in [
        [centre_x, centre_y, 3e38, 0.0, 1.0],
        [centre_x, centre_y, 0.0, -3e38, 1.0],
        [centre_x, centre_y, 3e38, 3e38, 1.0],
        [centre_x, centre_y, f32::MAX, f32::MIN, 2.0],
        [3e38, centre_y, 0.0, 0.0, 2.0],
        [centre_x, -3e38, 0.0, 0.0, 0.5],
        [f32::MAX, f32::MAX, f32::MAX, f32::MAX, 1.0e4],
        [f32::MIN, f32::MAX, 3e38, -3e38, 1.0e-4],
    ] {
        unsafe { knz_map_gesture(host.map, cx, cy, dx, dy, zoom, 0.0, 0.0) };
        all_finite("an extreme gesture");
    }
    host.ok("map.set_mode", json!({ "mode": "oblique_3d" }));
    for [dx, dy, zoom] in [[3e38, 3e38, 1.0], [-3e38, 3e38, 3.0], [f32::MAX, 0.0, 0.25]] {
        unsafe { knz_map_gesture(host.map, centre_x, centre_y, dx, dy, zoom, 0.3, 0.2) };
        all_finite("an extreme gesture mid-transition");
    }
    assert_eq!(host.settle().0.pacing, KNZ_PACING_IDLE);
    all_finite("at rest in 3D");
    // On a view of a few points a metre is many of them: the drag overflows on its way to metres,
    // east and north both, and what would be their difference is not a number. Undone whole.
    host.ok("map.set_mode", json!({ "mode": "plan_2d" }));
    host.set_viewport(&viewport(40, 40, 1.0));
    let (_, small) = host.settle();
    for [dx, dy] in [[3e38, 3e38], [-3e38, 3e38], [f32::MAX, f32::MAX]] {
        unsafe { knz_map_gesture(host.map, 20.0, 20.0, dx, dy, 1.0, 0.2, 0.0) };
        assert_eq!(all_finite("a drag that overflows").1, small, "({dx:e}, {dy:e}): ignored whole, the twist it came with too");
    }

    // The ends of what a viewport may be: taken, framed, and decluttered on a bounded grid.
    host.ok("map.set_mode", json!({ "mode": "plan_2d" }));
    for (extreme, side_pt) in [(viewport(3_276, 3_276, 0.05), 65_520.0), (viewport(65_536, 65_536, 1.0), 65_536.0), (viewport(64, 64, 64.0), 1.0)] {
        host.set_viewport(&extreme);
        host.ok("map.frame_station", Value::Null);
        host.settle();
        let (_, labels) = all_finite("an extreme viewport");
        assert!(labels.iter().all(|l| (0.0..=side_pt).contains(&l.x_pt) && (0.0..=side_pt).contains(&l.y_pt)), "{extreme:?}: {labels:?}");
        assert_eq!(host.ok("map.pick", json!({ "x_pt": side_pt * 0.5, "y_pt": side_pt * 0.5 }))["hit"]["level_id"], "level-1f", "{extreme:?}");
        unsafe { knz_map_gesture(host.map, side_pt * 0.5, side_pt * 0.5, side_pt, -side_pt, 1.5, 0.0, 0.0) };
        all_finite("a gesture across an extreme viewport");
    }
    // Back on a phone the map is none the worse.
    host.set_viewport(&viewport(390, 844, 1.0));
    host.ok("map.frame_station", Value::Null);
    let (_, labels) = host.settle();
    assert_eq!(by_id(&labels).len(), by_id(&before).len());
}

#[test]
fn the_label_buffer_is_checked_before_it_is_touched_and_need_not_be_aligned() {
    let host = Host::open_without_viewport();
    host.set_viewport(&viewport(1024, 768, 1.0));
    let (_, all) = host.settle();
    let total = all.len();
    assert!(total > 6);
    let stale_frame = || KnzFrameOut { pacing: 2, visible_labels: 77, labels_total: 77, package_generation: u64::MAX, ..blank_frame() };

    // A capacity whose size in bytes overflows, or is beyond anything a caller owns: refused before
    // a byte is written. The buffer is one record; a library that believed the count would run off it.
    let sentinel = KnzLabelAnchor { struct_size: 0xbeef, tier: 0xaa, flags: 0xaa, label_id: 0xdead_beef, x_pt: -1.0, y_pt: -1.0, depth: -1.0 };
    for labels_max in
        [usize::MAX, usize::MAX / size_of::<KnzLabelAnchor>() + 1, usize::MAX / size_of::<KnzLabelAnchor>(), isize::MAX as usize, KNZ_MAX_LABELS + 1]
    {
        for map in [host.map.cast_const(), ptr::null()] {
            let (mut one, mut frame, mut error) = ([sentinel], stale_frame(), empty());
            let status = unsafe { knz_map_render_frame(map, 0.016, one.as_mut_ptr(), labels_max, &mut frame, &mut error) };
            assert_eq!(status, KNZ_ERROR, "labels_max {labels_max}");
            let error = take(error);
            assert_eq!(error["code"], "invalid_argument", "labels_max {labels_max}");
            assert!(error["message"].as_str().unwrap().contains("labels_max"), "{error}");
            assert_eq!(frame, blank_frame(), "labels_max {labels_max}");
            assert_eq!(one, [sentinel], "labels_max {labels_max}: not one byte of the buffer is written");
        }
        // Null with such a capacity is refused the same way.
        let (mut frame, mut error) = (stale_frame(), empty());
        assert_eq!(unsafe { knz_map_render_frame(host.map, 0.016, ptr::null_mut(), labels_max, &mut frame, &mut error) }, KNZ_ERROR);
        assert_eq!(take(error)["code"], "invalid_argument");
        assert_eq!(frame, blank_frame());
    }
    // The limit itself is a buffer like any other: filled from the head, zeroed to its end.
    assert_eq!(KNZ_MAX_LABELS * size_of::<KnzLabelAnchor>(), KNZ_MAX_CALL_BYTES - KNZ_MAX_CALL_BYTES % size_of::<KnzLabelAnchor>());
    let mut largest = vec![sentinel; KNZ_MAX_LABELS];
    let frame = render(host.map, 0.0, &mut largest);
    assert_eq!(frame.visible_labels as usize, total);
    assert_eq!(&largest[..total], &all[..]);
    assert!(largest[total..].iter().all(|l| *l == blank_label()));
    drop(largest);

    // A buffer one byte off any alignment, inside a guard of bytes that must come back untouched.
    const GUARD: u8 = 0xa5;
    let record = size_of::<KnzLabelAnchor>();
    let room = total + 3;
    let mut words = vec![u32::from_ne_bytes([GUARD; 4]); (room * record + 8) / 4];
    let bytes = words.as_mut_ptr().cast::<u8>();
    for offset in [1, 2, 3] {
        unsafe { bytes.write_bytes(GUARD, words.len() * 4) };
        let labels = unsafe { bytes.add(offset) }.cast::<KnzLabelAnchor>();
        assert_ne!(labels as usize % std::mem::align_of::<KnzLabelAnchor>(), 0);
        let (mut frame, mut error) = (blank_frame(), empty());
        assert_eq!(unsafe { knz_map_render_frame(host.map, 0.0, labels, room, &mut frame, &mut error) }, KNZ_OK);
        assert!(error.ptr.is_null());
        assert_eq!((frame.visible_labels as usize, frame.labels_total as usize), (total, total));
        let read: Vec<KnzLabelAnchor> = (0..room).map(|slot| unsafe { labels.add(slot).read_unaligned() }).collect();
        assert_eq!(&read[..total], &all[..], "offset {offset}");
        assert!(read[total..].iter().all(|l| *l == blank_label()), "offset {offset}: the spare records are zeroed");
        let raw = unsafe { std::slice::from_raw_parts(bytes, words.len() * 4) };
        assert!(raw[..offset].iter().chain(&raw[offset + room * record..]).all(|b| *b == GUARD), "offset {offset}: nothing outside the buffer is written");

        // And on an error, with the same unaligned buffer: zeroed, bytewise, and no further.
        unsafe { bytes.write_bytes(GUARD, words.len() * 4) };
        let (mut frame, mut error) = (blank_frame(), empty());
        assert_eq!(unsafe { knz_map_render_frame(ptr::null(), 0.0, labels, room, &mut frame, &mut error) }, KNZ_ERROR);
        assert_eq!(take(error)["code"], "invalid_argument");
        let raw = unsafe { std::slice::from_raw_parts(bytes, words.len() * 4) };
        assert!(raw[offset..offset + room * record].iter().all(|b| *b == 0), "offset {offset}");
        assert!(raw[..offset].iter().chain(&raw[offset + room * record..]).all(|b| *b == GUARD), "offset {offset}");
    }
}

#[test]
fn selecting_a_tapped_label_highlights_that_pois_own_unit_or_none() {
    // A tablet in landscape: the facilities are labelled beside the landmarks.
    let host = Host::open_without_viewport();
    host.set_viewport(&viewport(1024, 768, 1.0));
    let (_, labels) = host.settle();
    let selection = || unsafe { &*host.map }.lock().scene().selection();
    let unit = |unit_id: &str| unsafe { &*host.map }.lock().scene().assets().find_unit(unit_id).unwrap_or_else(|| panic!("{unit_id} has a polygon"));
    let selected_labels = || -> Vec<u32> { host.frame(0.0).1.iter().filter(|l| l.flags & KNZ_LABEL_SELECTED != 0).map(|l| l.label_id).collect() };
    let label = |poi_id: &str| *labels.iter().find(|l| l.label_id == host.label_id(poi_id)).unwrap_or_else(|| panic!("{poi_id} is labelled"));
    // What lies under a point, labels aside.
    let under = |x: f32, y: f32| host.ok("map.pick", json!({ "x_pt": x, "y_pt": y, "hit_radius_pt": 0.0 }))["hit"]["unit_id"].clone();

    // Bare concourse, no label in reach: the polygon under the tap is what is selected.
    let gate = label("poi-gate");
    let bare = (1..200).map(|d| (gate.x_pt - 30.0 - d as f32 * 3.0, gate.y_pt + 40.0)).find(|&(x, y)| {
        let hit = host.ok("map.pick", json!({ "x_pt": x, "y_pt": y }));
        hit["hit"]["poi_id"].is_null() && hit["hit"]["unit_id"] == "unit-1f-concourse"
    });
    let (x, y) = bare.expect("open concourse beside the gate");
    let hit = host.ok("map.pick", json!({ "x_pt": x, "y_pt": y, "select": true }));
    assert_eq!((&hit["hit"]["unit_id"], &hit["hit"]["poi_id"]), (&json!("unit-1f-concourse"), &Value::Null));
    assert_eq!(selection(), Some(unit("unit-1f-concourse")));

    // The gate is a point POI standing on a concourse. Tapping its label selects the gate —
    // and clears the highlight: the slab under the label is not what was tapped.
    assert!(under(gate.x_pt + 5.0, gate.y_pt - 4.0).as_str().is_some_and(|id| id.ends_with("concourse")), "the gate's label is over a concourse");
    let hit = host.ok("map.pick", json!({ "x_pt": gate.x_pt + 5.0, "y_pt": gate.y_pt - 4.0, "select": true }));
    assert_eq!(hit["hit"]["poi_id"], "poi-gate");
    assert_eq!(hit["hit"]["unit_id"], Value::Null, "{hit}");
    assert_eq!(selection(), None, "no polygon is tinted for a point POI");
    assert_eq!(selected_labels(), [gate.label_id]);

    // The ticket office names its room. Its label is tapped where it hangs over the concourse
    // in front of the room: the room is reported and tinted, not the concourse.
    let office = label("poi-ticket-office");
    let reach =
        (1..=60).map(|d| d as f32).find(|d| under(office.x_pt, office.y_pt - d) == "unit-1f-concourse").expect("the concourse is in front of the office");
    let tap = json!({ "x_pt": office.x_pt, "y_pt": office.y_pt - reach, "hit_radius_pt": reach + 4.0, "select": true });
    let hit = host.ok("map.pick", tap);
    assert_eq!((&hit["hit"]["poi_id"], &hit["hit"]["unit_id"]), (&json!("poi-ticket-office"), &json!(UNIT_TICKET_OFFICE)), "{hit}");
    assert_eq!(selection(), Some(unit(UNIT_TICKET_OFFICE)));
    assert_eq!(selected_labels(), [office.label_id]);
    // The same answer without selecting, and nothing changes hands.
    let looked = host.ok("map.pick", json!({ "x_pt": office.x_pt, "y_pt": office.y_pt - reach, "hit_radius_pt": reach + 4.0 }));
    assert_eq!(looked, hit);
    assert_eq!(selection(), Some(unit(UNIT_TICKET_OFFICE)));

    // Back to the gate: the office's tint goes, the concourse's does not come.
    host.ok("map.pick", json!({ "x_pt": gate.x_pt, "y_pt": gate.y_pt, "select": true }));
    assert_eq!((selection(), selected_labels()), (None, vec![gate.label_id]));
    // A miss clears both.
    host.ok("map.pick", json!({ "x_pt": -500.0, "y_pt": -500.0, "select": true }));
    assert_eq!((selection(), selected_labels()), (None, vec![]));
}

#[test]
fn a_refused_preview_leaves_the_trip_in_progress_on_the_session_and_on_the_map() {
    let host = Host::open();
    let request =
        |profile: &str| json!({ "from": { "node_id": nodes::ENTRANCE }, "to": { "node_id": nodes::PLATFORM_3F }, "profile": profile, "now_unix_ms": NOW_MS });
    let preview = |profile: &str| {
        let mut request = request(profile);
        request["guidance"] = json!(false);
        request
    };
    let bridge = unsafe { &*host.session }.bridge.clone();
    let on_the_map = || unsafe { &*host.map }.lock().scene().route().is_some();

    let planned = host.session("route.plan", request("shortest"));
    assert_eq!(planned["outcome"], "route");
    let route = bridge.read().route.clone().expect("the trip is published for the map");
    let (frame, _) = host.settle();
    assert_eq!(frame.pacing, KNZ_PACING_SLOW, "the ribbon is on the map and its chevrons flow");
    assert!(on_the_map());
    let points = planned["guidance"]["points"].as_array().unwrap();
    let mid = &points[points.len() / 2]["xyz"];
    let walked = host.session("track.update", json!({ "x": mid[0], "y": mid[1] }))["progress_m"].as_f64().unwrap();
    assert!(walked > 1.0);

    // Both lifts out of service: nothing step-free reaches the platform.
    for asset in ["ev-a", "ev-b"] {
        host.session("asset.block", json!({ "asset_id": asset }));
    }
    let intact = |what: &str| {
        assert!(std::sync::Arc::ptr_eq(&route, bridge.read().route.as_ref().unwrap_or_else(|| panic!("{what}: the session dropped its route"))), "{what}");
        assert_eq!(bridge.read().route_progress_m, walked as f32, "{what}");
        let (frame, _) = host.settle();
        assert_eq!(frame.pacing, KNZ_PACING_SLOW, "{what}: the chevrons still flow");
        assert!(on_the_map(), "{what}");
        assert_eq!(host.ok("map.frame_route", Value::Null)["framed"], true, "{what}");
        host.settle();
        // The guidance is still the one being tracked, from where the traveller got to.
        let tracked = host.session("track.update", json!({ "x": mid[0], "y": mid[1] }));
        assert_eq!(tracked["progress_m"].as_f64(), Some(walked), "{what}");
    };

    // A preview that is refused — "could I do this step-free?" — reports the refusal and ends nothing.
    let refused = host.session("route.plan", preview("step_free"));
    assert_ne!(refused["outcome"], "route", "{refused}");
    assert!(refused["outcome"] == "step_free_blocked_by_outage" || refused["outcome"] == "no_route", "{refused}");
    assert!(refused["guidance"].is_null());
    intact("a refused preview");
    // Through the other door too: a detour previewed and refused.
    let detour = host.session("route.reroute_avoiding", json!({ "asset_id": "ev-a", "request": preview("step_free") }));
    assert_ne!(detour["outcome"], "route", "{detour}");
    intact("a refused detour preview");
    // Nothing in the station is wide enough for a 99 m load: no route at all, and still only a preview.
    let mut wide = preview("shortest");
    wide["min_width_m"] = json!(99.0);
    assert_eq!(host.session("route.plan", wide)["outcome"], "no_route");
    intact("a preview with no route");
    // A preview that finds a route leaves the trip alone as well.
    assert_eq!(host.session("route.plan", preview("shortest"))["outcome"], "route");
    intact("a preview");

    // The same request for real: a refusal ends the guidance, and the ribbon leaves the map.
    let refused = host.session("route.plan", request("step_free"));
    assert_ne!(refused["outcome"], "route", "{refused}");
    assert!(bridge.read().route.is_none());
    let (frame, _) = host.settle();
    assert_eq!(frame.pacing, KNZ_PACING_IDLE);
    assert!(!on_the_map());
    assert_eq!(host.ok("map.frame_route", Value::Null)["framed"], false);
}

/// One frame of a nav start: the screen point of the walk's start (the route's start pin), of the
/// traveller's dot, and the frame's pacing.
struct NavFrame {
    pin: (f32, f32),
    dot: (f32, f32),
    pacing: u8,
}

/// Points a nav sheet covers at the bottom of the screen.
const NAV_SHEET_PT: f32 = 200.0;

/// Nav start as the apps drive it, on a 120 Hz phone with a 200 pt sheet: the preview's
/// `map.frame_route` in 3D, `map.set_mode oblique_3d`, then a heading-up `map.fly_to` for every
/// demo-walk fix, about twenty a second at an uneven cadence. Returns every frame from Start.
fn nav_start(follow: bool, heading_at: impl Fn(f32) -> f32) -> Vec<NavFrame> {
    const HZ: f32 = 120.0;
    const WALK_MPS: f32 = 1.25;
    let host = Host::open();
    host.set_viewport(&KnzViewport { pad_bottom_pt: NAV_SHEET_PT, ..viewport(390, 844, 1.0) });
    let at = host.session("position.pin", json!({ "at": { "poi_id": "poi-info" }, "timestamp_ms": 1_000 }))["estimate"]["xyz"].clone();
    let start = (at[0].as_f64().unwrap() as f32, at[1].as_f64().unwrap() as f32);
    // The preview: a route from the traveller, framed whole in 3D.
    let from = json!({ "x": start.0, "y": start.1, "level_id": "level-1f" });
    let planned = host.session("route.plan", json!({ "from": from, "to": { "node_id": nodes::ANNEX }, "profile": "shortest", "now_unix_ms": NOW_MS }));
    assert_eq!(planned["outcome"], "route", "{planned}");
    host.ok("map.set_mode", json!({ "mode": "oblique_3d" }));
    assert_eq!(host.ok("map.frame_route", Value::Null)["framed"], true);
    host.settle();
    // Start.
    host.ok("map.set_mode", json!({ "mode": "oblique_3d" }));
    let dot = std::cell::Cell::new(start);
    // Where the walk is at `t`: straight on at the heading of the moment.
    let position = |t: f32| {
        let (mut e, mut n, step) = (start.0, start.1, 0.01);
        for i in 0..(t / step) as usize {
            let heading = heading_at(i as f32 * step);
            (e, n) = (e + heading.sin() * WALK_MPS * step, n + heading.cos() * WALK_MPS * step);
        }
        (e, n)
    };
    let fix = |t: f32| {
        let (east, north) = position(t);
        dot.set((east, north));
        let mut call = json!({ "east": east, "north": north, "span_m": 48.0, "azimuth_rad": -heading_at(t) });
        if follow {
            call["follow"] = json!(true);
        }
        host.ok("map.fly_to", call);
    };
    // Task.sleep(50 ms) on a busy main thread: 20 to 80 ms apart.
    let gaps = [0.035, 0.065, 0.05, 0.08, 0.02, 0.05];
    let (mut next_fix, mut gap) = (0.0f32, 0);
    let mut out = Vec::new();
    for frame in 0..(5.0 * HZ) as usize {
        let t = frame as f32 / HZ;
        if t >= next_fix {
            fix(t);
            next_fix += gaps[gap % gaps.len()];
            gap += 1;
        }
        let (frame, _) = host.frame(1.0 / HZ);
        let map = unsafe { &*host.map }.lock();
        let camera = map.scene().camera().snapshot(map.scene().explode());
        let project = |(east, north): (f32, f32)| {
            let p = camera.project(knz_scene::math::vec3(east, camera.target.y, -north));
            (p.x, p.y)
        };
        out.push(NavFrame { pin: project(start), dot: project(dot.get()), pacing: frame.pacing });
    }
    out
}

/// Per frame from `from_s`: the start pin's screen velocity in points per frame.
fn pin_steps(track: &[NavFrame], from_s: f32) -> Vec<(f32, f32)> {
    let from = (from_s * 120.0) as usize;
    track.windows(2).skip(from).map(|w| (w[1].pin.0 - w[0].pin.0, w[1].pin.1 - w[0].pin.1)).collect()
}

#[test]
fn following_from_nav_start_glides_without_reversing_stalling_or_jumping() {
    let walking_north = |_: f32| 0.0;
    let mut measured = Vec::new();
    for follow in [true, false] {
        let track = nav_start(follow, walking_north);
        // Pacing: the camera moves all the way, so every frame asks for the next refresh.
        let flips = track.windows(2).filter(|w| w[0].pacing != w[1].pacing).count();
        let full = track.iter().all(|f| f.pacing == KNZ_PACING_FULL);
        // From the first frame after Start: the dot comes into the middle of the area above the sheet and
        // never heads back out, and stays above the sheet throughout.
        let rest = track.last().unwrap().dot;
        let off = |p: (f32, f32)| (p.0 - rest.0).hypot(p.1 - rest.1);
        let (mut closest, mut away, mut hidden) = (f32::INFINITY, 0.0f32, 0);
        for f in &track {
            away = away.max(off(f.dot) - closest);
            closest = closest.min(off(f.dot));
            hidden += usize::from(!(0.0..=390.0).contains(&f.dot.0) || !(0.0..=844.0 - NAV_SHEET_PT).contains(&f.dot.1));
        }
        let settled_at = track.iter().rposition(|f| off(f.dot) > 4.0).map_or(0.0, |i| (i + 1) as f32 / 120.0);
        // Walking north, heading-up: once the camera has caught up, the start pin slides straight down the screen.
        let (lo, hi) = pin_steps(&track, 3.0).iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), s| (lo.min(s.1), hi.max(s.1)));
        let reversals = pin_steps(&track, 2.5).iter().filter(|s| s.1 < 0.0).count();
        // From one second after Start, when the swing into 3D is over: the largest change of the pin's velocity between two frames.
        let jerk = pin_steps(&track, 1.0).windows(2).map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt()).fold(0.0f32, f32::max);
        eprintln!("follow {follow}: pacing flips {flips}, the dot heads {away:.2} pt back out, {hidden} frames under the sheet or off-screen, within 4 pt of rest from {settled_at:.2} s; from 3 s {lo:.3}..{hi:.3} pt a frame down, {reversals} frames upward after 2.5 s, largest frame-to-frame velocity change after 1 s {jerk:.3} pt a frame");
        measured.push((follow, flips, full, lo, hi, reversals, jerk, away, hidden, settled_at));
    }
    let (_, flips, full, lo, hi, reversals, jerk, away, hidden, settled_at) = measured[0];
    assert!(flips == 0 && full, "pacing oscillates");
    // The view lands on the traveller; the spring then settles to trailing a walk by `2 / FOLLOW_OMEGA` s of it,
    // which carries the dot a few points on as it builds up.
    assert!(away < 2.5 && hidden == 0, "the dot swings away from where it rests by {away} pt, or out of view for {hidden} frames");
    assert!(settled_at <= 1.2, "the dot reaches its place only at {settled_at} s");
    assert!(lo > 0.0 && hi < 1.25 * lo, "the pin stalls or surges: {lo}..{hi} pt a frame");
    assert_eq!(reversals, 0, "the pin moves backwards");
    assert!(jerk < 0.06, "the pin jerks: its velocity changes by {jerk} pt a frame between two frames");
}

#[test]
fn following_round_a_corner_turns_the_view_without_a_jump() {
    // A right-angle turn 2.5 s into the walk: heading-up swings the view a quarter turn.
    let turning = |t: f32| if t < 2.5 { 0.0 } else { std::f32::consts::FRAC_PI_2 };
    for follow in [true, false] {
        let steps = pin_steps(&nav_start(follow, turning), 2.4);
        let biggest = steps.iter().map(|s| (s.0 * s.0 + s.1 * s.1).sqrt()).fold(0.0f32, f32::max);
        let jerk = steps.windows(2).map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt()).fold(0.0f32, f32::max);
        eprintln!(
            "follow {follow}: round the corner, the largest move in one frame {biggest:.3} pt, the largest frame-to-frame velocity change {jerk:.3} pt a frame"
        );
        if follow {
            // A fresh eased move per fix starts the swing at its fastest: 4 pt in one frame, from standing.
            assert!(biggest < 1.0 && jerk < 0.06, "{biggest} pt in a frame, velocity change {jerk}");
        }
    }
}

/// The corners of the station's footprint on the active storey, as the map shows them now, in points.
fn station_corners(host: &Host) -> Vec<(f32, f32)> {
    let map = unsafe { &*host.map }.lock();
    let scene = map.scene();
    let (b, y) = (scene.assets().bounds, scene.assets().floors[scene.active_floor()].y);
    let camera = scene.camera().snapshot(scene.explode());
    [(b.min.x, b.min.z), (b.max.x, b.min.z), (b.min.x, b.max.z), (b.max.x, b.max.z)]
        .into_iter()
        .map(|(x, z)| {
            let p = camera.project(knz_scene::math::vec3(x, y, z));
            (p.x, p.y)
        })
        .collect()
}

/// True when every corner of the station lies inside the area `padding` (`[top, right, bottom, left]`) leaves on a 390 × 844 view.
fn station_fits(host: &Host, [top, right, bottom, left]: [f32; 4]) -> bool {
    station_corners(host).iter().all(|&(x, y)| x >= left - 0.5 && x <= 390.0 - right + 0.5 && y >= top - 0.5 && y <= 844.0 - bottom + 0.5)
}

fn padded(top: f32, right: f32, bottom: f32) -> KnzViewport {
    KnzViewport { pad_top_pt: top, pad_right_pt: right, pad_bottom_pt: bottom, ..viewport(390, 844, 1.0) }
}

#[test]
fn the_station_framing_follows_the_padding_until_the_map_is_moved() {
    // A phone whose chrome reports its room only after the first frames: the station is framed in the
    // bare view first, then fitted to what the search bar, the floor rail and the sheet leave.
    let host = Host::open_without_viewport();
    host.set_viewport(&viewport(390, 844, 1.0));
    host.settle();
    let room = [140.0, 64.0, 300.0, 0.0];
    assert!(!station_fits(&host, room), "the bare framing spills under the chrome: {:?}", station_corners(&host));
    host.set_viewport(&padded(140.0, 64.0, 300.0));
    host.settle();
    assert!(station_fits(&host, room), "{:?}", station_corners(&host));
    let centre_y = |host: &Host| station_corners(host).iter().map(|c| c.1).sum::<f32>() / 4.0;
    let above_the_sheet = centre_y(&host);
    // A sheet changing detent, as at the end of a trip or a cancelled search, frames it again.
    host.set_viewport(&padded(140.0, 64.0, 120.0));
    host.settle();
    assert!(station_fits(&host, [140.0, 64.0, 120.0, 0.0]), "{:?}", station_corners(&host));
    assert!(centre_y(&host) > above_the_sheet + 80.0, "the station moves into the room the sheet gave back: {:?}", station_corners(&host));

    // Once the user drags the map, a new padding leaves their view alone …
    unsafe { knz_map_gesture(host.map, 195.0, 400.0, 30.0, 0.0, 1.0, 0.0, 0.0) };
    host.settle();
    let moved = station_corners(&host);
    host.set_viewport(&padded(140.0, 64.0, 300.0));
    host.settle();
    assert_eq!(station_corners(&host), moved);
    // … until the station is framed again, which follows the padding as before: it moves down into the
    // room a lower sheet gives back.
    host.ok("map.frame_station", Value::Null);
    host.settle();
    let above_the_sheet = centre_y(&host);
    host.set_viewport(&padded(140.0, 64.0, 120.0));
    host.settle();
    assert!(station_fits(&host, [140.0, 64.0, 120.0, 0.0]), "{:?}", station_corners(&host));
    assert!(centre_y(&host) > above_the_sheet + 80.0, "framed again: {:?}", station_corners(&host));
    // A camera command takes the view over too (a focused place follows the padding itself; see
    // `a_focused_place_follows_the_sheet_until_the_map_is_moved`).
    for (method, payload) in [("map.fly_to", json!({ "span_m": 80.0 })), ("map.fly_to", json!({ "east": 10.0 }))] {
        host.ok("map.frame_station", Value::Null);
        host.ok(method, payload);
        host.settle();
        let held = station_corners(&host);
        host.set_viewport(&padded(140.0, 64.0, 300.0));
        host.settle();
        assert_eq!(station_corners(&host), held, "after {method}");
        host.set_viewport(&padded(140.0, 64.0, 120.0));
    }
}

#[test]
fn padding_that_arrives_before_the_first_frame_is_framed_at_once() {
    let host = Host::open_without_viewport();
    host.set_viewport(&viewport(390, 844, 1.0));
    host.set_viewport(&padded(140.0, 64.0, 300.0));
    // No glide from the bare framing: nothing was drawn before the padding came.
    assert!(station_fits(&host, [140.0, 64.0, 300.0, 0.0]), "{:?}", station_corners(&host));
}

#[test]
fn labels_under_the_chrome_are_not_drawn_but_the_selected_one_is() {
    let host = Host::open_without_viewport();
    let (top, bottom) = (140.0, 300.0);
    host.set_viewport(&padded(top, 0.0, bottom));
    host.ok("map.focus_poi", json!({ "poi_id": "poi-gate", "select": true }));
    let (_, labels) = host.settle();
    let gate_id = host.label_id("poi-gate");
    let gate = *labels.iter().find(|l| l.label_id == gate_id).expect("the gate is labelled");
    // Drag the gate's label half under the search bar.
    unsafe { knz_map_gesture(host.map, 195.0, 400.0, 0.0, top - gate.y_pt, 1.0, 0.0, 0.0) };
    let (_, labels) = host.settle();
    let under = |l: &KnzLabelAnchor| l.y_pt - 13.0 < top || l.y_pt + 13.0 > 844.0 - bottom;
    let shown = labels.iter().find(|l| l.label_id == gate_id).expect("the selected label stays on show");
    assert!(under(shown) && shown.flags & KNZ_LABEL_SELECTED != 0, "{shown:?}");
    assert!(labels.iter().filter(|l| l.label_id != gate_id && l.flags & KNZ_LABEL_FLOOR_TAG == 0).all(|l| !under(l)), "{labels:?}");
    // Cleared, it goes the way of the others.
    host.ok("map.clear_selection", Value::Null);
    let (_, labels) = host.settle();
    assert!(labels.iter().all(|l| l.flags & KNZ_LABEL_SELECTED == 0 && !under(l)), "{labels:?}");
    // A POI with a room of its own loses its highlight too.
    let selection = || unsafe { &*host.map }.lock().scene().selection();
    host.ok("map.focus_poi", json!({ "poi_id": "poi-ticket-office", "select": true }));
    assert!(selection().is_some());
    host.ok("map.clear_selection", Value::Null);
    assert_eq!(selection(), None);
    assert!(host.settle().1.iter().all(|l| l.flags & KNZ_LABEL_SELECTED == 0));
}

#[test]
fn a_tap_reaches_the_labels_the_last_frame_drew() {
    let host = Host::open();
    let (_, labels) = host.settle();
    let gate = *labels.iter().find(|l| l.label_id == host.label_id("poi-gate")).expect("the gate is labelled");
    // The view moves on before the next frame is drawn: the tap lands on the label the host shows.
    unsafe { knz_map_gesture(host.map, 195.0, 400.0, 60.0, 0.0, 1.0, 0.0, 0.0) };
    let hit = host.ok("map.pick", json!({ "x_pt": gate.x_pt, "y_pt": gate.y_pt }));
    assert_eq!(hit["hit"]["poi_id"], "poi-gate", "{hit}");
}

#[test]
fn only_a_new_size_or_an_unconfigured_swapchain_resizes() {
    let size = (1170, 2532);
    // Padding alone, with no surface or a configured one: nothing to do.
    assert!(!Map::resize_due(size, size, false, false));
    assert!(!Map::resize_due(size, size, true, true));
    // A swapchain whose setup failed, or that was parked, is set up again even at the same size.
    assert!(Map::resize_due(size, size, true, false));
    assert!(Map::resize_due(size, (1170, 2400), true, true));
    assert!(Map::resize_due(size, (1170, 2400), false, false));
}

#[test]
fn a_route_overview_is_not_framed_over_by_the_station() {
    let host = Host::open();
    host.session(
        "route.plan",
        json!({ "from": { "node_id": nodes::ENTRANCE }, "to": { "node_id": nodes::PLATFORM_3F }, "profile": "shortest", "now_unix_ms": NOW_MS }),
    );
    host.ok("map.frame_station", Value::Null);
    assert_eq!(host.ok("map.frame_route", Value::Null)["framed"], true);
    host.settle();
    let overview = station_corners(&host);
    // The sheet changes detent: the overview stays as it is, not swapped for the station's framing.
    host.set_viewport(&padded(140.0, 64.0, 300.0));
    host.settle();
    assert_eq!(station_corners(&host), overview);
}

#[test]
fn a_sheet_leaving_a_sliver_of_map_keeps_the_framing() {
    // A sheet pulled up to leave 114 pt of an 844 pt view: framing the station into that is no use, so
    // the framing for the sheet's last detent stays; lowered again, the station is framed into the room.
    let host = Host::open_without_viewport();
    host.set_viewport(&padded(140.0, 64.0, 120.0));
    host.settle();
    let framed = station_corners(&host);
    host.set_viewport(&padded(140.0, 64.0, 590.0));
    host.settle();
    assert_eq!(station_corners(&host), framed);
    // A quarter of the view and more is room enough.
    host.set_viewport(&padded(140.0, 64.0, 300.0));
    host.settle();
    assert!(station_fits(&host, [140.0, 64.0, 300.0, 0.0]), "{:?}", station_corners(&host));
    assert_ne!(station_corners(&host), framed);
}

/// Where the focused POI's label is now, in points.
fn label_point(host: &Host, poi_id: &str) -> (f32, f32) {
    let id = host.label_id(poi_id);
    let (_, labels) = host.settle();
    let label = labels.iter().find(|l| l.label_id == id).unwrap_or_else(|| panic!("{poi_id} is labelled: {labels:?}"));
    (label.x_pt, label.y_pt)
}

#[test]
fn a_focused_place_follows_the_sheet_until_the_map_is_moved() {
    let host = Host::open();
    host.set_viewport(&padded(140.0, 64.0, 120.0));
    host.ok("map.focus_poi", json!({ "poi_id": "poi-gate", "select": true }));
    // Centred in the room the search bar, the floor rail and the sheet leave.
    let centre = |bottom: f32| ((390.0 - 64.0) / 2.0, (140.0 + 844.0 - bottom) / 2.0);
    let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 2.0 && (a.1 - b.1).abs() < 2.0;
    let at = label_point(&host, "poi-gate");
    let lift = at.1 - centre(120.0).1;
    assert!(near(at, (centre(120.0).0, centre(120.0).1 + lift)) && lift.abs() < 30.0, "{at:?}");
    // The sheet settles higher: the place is centred again above it.
    host.set_viewport(&padded(140.0, 64.0, 300.0));
    let at = label_point(&host, "poi-gate");
    assert!(near(at, (centre(300.0).0, centre(300.0).1 + lift)), "{at:?}, expected near {:?}", centre(300.0));
    // A move of the map, or the floor rail, leaves the view alone from then on.
    for leave in ["gesture", "map.set_floor"] {
        host.set_viewport(&padded(140.0, 64.0, 120.0));
        host.ok("map.focus_poi", json!({ "poi_id": "poi-gate", "select": true }));
        host.settle();
        match leave {
            "gesture" => unsafe { knz_map_gesture(host.map, 195.0, 400.0, 20.0, 0.0, 1.0, 0.0, 0.0) },
            _ => {
                let floor = unsafe { &*host.map }.lock().scene().active_floor();
                host.ok("map.set_floor", json!({ "floor": floor }));
            }
        }
        let held = label_point(&host, "poi-gate");
        host.set_viewport(&padded(140.0, 64.0, 300.0));
        assert_eq!(label_point(&host, "poi-gate"), held, "after {leave}");
    }
}

/// A floor rail and the 2D/3D button under it, at the right edge of a 390 × 844 phone, 12 pt in, as `x, y, w, h`.
const CONTROLS: [[f32; 4]; 2] = [[322.0, 134.0, 56.0, 184.0], [326.0, 326.0, 52.0, 48.0]];

fn set_controls(host: &Host, controls: &[[f32; 4]]) -> Value {
    let rects: Vec<Value> = controls.iter().map(|&[x, y, w, h]| json!({ "x": x, "y": y, "w": w, "h": h })).collect();
    host.ok("map.set_obstacles", json!({ "rects": rects }))
}

/// The station's extent on screen, `[x0, y0, x1, y1]`.
fn station_extent(host: &Host) -> [f32; 4] {
    station_corners(host)
        .iter()
        .fold([f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY], |[x0, y0, x1, y1], &(x, y)| [x0.min(x), y0.min(y), x1.max(x), y1.max(y)])
}

fn under_a_control(rect: [f32; 4], controls: &[[f32; 4]]) -> bool {
    controls.iter().any(|&[x, y, w, h]| rect[0] < x + w && rect[2] > x && rect[1] < y + h && rect[3] > y)
}

#[test]
fn the_station_fills_the_width_clear_of_the_floor_rail_and_its_labels_stay_out_from_under_it() {
    // The browse sheet at rest (184 pt), the search bar's 126 pt, and the rail reported as what it is: a column
    // down part of the right edge, not a strip the height of the screen.
    let host = Host::open_without_viewport();
    set_controls(&host, &CONTROLS);
    host.set_viewport(&padded(126.0, 0.0, 184.0));
    let (_, labels) = host.settle();
    let extent = station_extent(&host);
    let free_width = 390.0;
    eprintln!("the station spans {extent:?}: {:.0} pt of {free_width}", extent[2] - extent[0]);
    assert!(station_fits(&host, [126.0, 0.0, 184.0, 0.0]), "{extent:?}");
    assert!(!under_a_control(extent, &CONTROLS), "{extent:?} reaches under the rail");
    assert!(extent[2] - extent[0] >= 0.85 * free_width, "{extent:?}");
    // No label is drawn under the rail.
    let boxes = |labels: &[KnzLabelAnchor]| labels.iter().map(|l| [l.x_pt - 56.0, l.y_pt - 13.0, l.x_pt + 56.0, l.y_pt + 13.0]).collect::<Vec<_>>();
    assert!(boxes(&labels).iter().all(|&b| !under_a_control(b, &CONTROLS)), "{labels:?}");
    // Dragged so the station runs under the rail: its labels there are left out, the selected one is not.
    unsafe { knz_map_gesture(host.map, 195.0, 400.0, 100.0, -200.0, 1.0, 0.0, 0.0) };
    let (_, labels) = host.settle();
    assert!(!labels.is_empty() && boxes(&labels).iter().all(|&b| !under_a_control(b, &CONTROLS)), "{labels:?}");
    let without = {
        set_controls(&host, &[]);
        host.settle().1
    };
    assert!(boxes(&without).iter().any(|&b| under_a_control(b, &CONTROLS)), "the drag puts some label under the rail: {without:?}");
}

#[test]
fn obstacles_are_checked_replaced_and_cleared() {
    let host = Host::open();
    for bad in [
        json!({}),
        json!({ "rects": [{ "x": 0.0, "y": 0.0, "w": -1.0, "h": 1.0 }] }),
        json!({ "rects": [{ "x": 0.0, "y": 0.0, "w": 1.0 }] }),
        json!({ "rects": [{ "x": 1e30, "y": 0.0, "w": 1.0, "h": 1.0 }] }),
        json!({ "rects": [{ "x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "z": 0.0 }] }),
        json!({ "rects": vec![json!({ "x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0 }); 9] }),
    ] {
        assert_eq!(host.err("map.set_obstacles", bad.clone()), "invalid_request", "{bad}");
    }
    let obstacles = |host: &Host| unsafe { &*host.map }.lock().scene().camera().obstacles().rects().to_vec();
    set_controls(&host, &CONTROLS);
    assert_eq!(obstacles(&host), [[322.0, 134.0, 378.0, 318.0], [326.0, 326.0, 378.0, 374.0]]);
    set_controls(&host, &CONTROLS[..1]);
    assert_eq!(obstacles(&host).len(), 1, "a new set replaces the old");
    set_controls(&host, &[]);
    assert!(obstacles(&host).is_empty());
}

#[test]
fn new_obstacles_frame_the_station_again_until_the_map_is_moved() {
    let host = Host::open();
    host.set_viewport(&padded(126.0, 0.0, 184.0));
    host.settle();
    let bare = station_extent(&host);
    assert!(under_a_control(bare, &CONTROLS), "framed without the rail, the station reaches under it: {bare:?}");
    set_controls(&host, &CONTROLS);
    host.settle();
    assert!(!under_a_control(station_extent(&host), &CONTROLS), "{:?}", station_extent(&host));
    // Moved by the user, the view stays where it is.
    unsafe { knz_map_gesture(host.map, 195.0, 400.0, 20.0, 0.0, 1.0, 0.0, 0.0) };
    host.settle();
    let held = station_corners(&host);
    set_controls(&host, &[]);
    host.settle();
    assert_eq!(station_corners(&host), held);
}

#[test]
fn new_obstacles_under_a_tall_sheet_leave_the_station_framing_as_it_is() {
    // Framed for the browse sheet beside the rail, then a tall sheet keeps that framing; the controls hidden
    // (a search opening) must not squeeze the station into the sliver above the sheet either.
    let host = Host::open();
    set_controls(&host, &CONTROLS);
    host.set_viewport(&padded(126.0, 0.0, 184.0));
    host.settle();
    host.set_viewport(&padded(126.0, 0.0, 620.0));
    host.settle();
    let held = station_corners(&host);
    set_controls(&host, &[]);
    host.settle();
    assert_eq!(station_corners(&host), held);
}

#[test]
fn obstacles_that_change_under_a_tall_sheet_are_framed_for_once_the_sheet_comes_down() {
    // The rail is reported while a tall sheet is up: nothing moves then, and the sheet coming down frames the
    // station clear of it.
    let host = Host::open();
    host.set_viewport(&padded(126.0, 0.0, 184.0));
    host.settle();
    assert!(under_a_control(station_extent(&host), &CONTROLS), "framed without the rail, the station reaches under it");
    host.set_viewport(&padded(126.0, 0.0, 620.0));
    host.settle();
    let held = station_corners(&host);
    set_controls(&host, &CONTROLS);
    host.settle();
    assert_eq!(station_corners(&host), held);
    host.set_viewport(&padded(126.0, 0.0, 184.0));
    host.settle();
    let extent = station_extent(&host);
    assert!(station_fits(&host, [126.0, 0.0, 184.0, 0.0]) && !under_a_control(extent, &CONTROLS), "{extent:?}");
}

#[test]
fn a_focused_place_is_centred_again_above_a_tall_sheet() {
    // A place is a pan at a fixed span, not a fit: under a sheet leaving a sliver it is centred again, in the
    // largest room the controls leave. A wide control at the top right: with a low sheet the room below it is
    // the larger, in the sliver the room beside it.
    let host = Host::open();
    let control = [250.0, 60.0, 128.0, 90.0];
    set_controls(&host, &[control]);
    host.set_viewport(&padded(60.0, 0.0, 120.0));
    host.ok("map.focus_poi", json!({ "poi_id": "poi-gate", "select": true }));
    let below = (195.0, (150.0 + 844.0 - 120.0) / 2.0);
    let at = label_point(&host, "poi-gate");
    let lift = at.1 - below.1;
    assert!((at.0 - below.0).abs() < 2.0 && lift.abs() < 30.0, "{at:?}, expected near {below:?}");
    host.set_viewport(&padded(60.0, 0.0, 600.0));
    let beside = (125.0, (60.0 + 844.0 - 600.0) / 2.0 + lift);
    let at = label_point(&host, "poi-gate");
    assert!((at.0 - beside.0).abs() < 2.0 && (at.1 - beside.1).abs() < 2.0, "{at:?}, expected near {beside:?}");
}

#[test]
fn following_keeps_the_traveller_at_the_centre_of_the_free_area() {
    for bottom in [200.0, 590.0] {
        for mode in ["plan_2d", "oblique_3d"] {
            let host = Host::open();
            host.set_viewport(&padded(0.0, 0.0, bottom));
            host.ok("map.set_mode", json!({ "mode": mode }));
            let at = host.session("position.pin", json!({ "at": { "poi_id": "poi-info" }, "timestamp_ms": 1_000 }))["estimate"]["xyz"].clone();
            let (east, north) = (at[0].as_f64().unwrap() as f32, at[1].as_f64().unwrap() as f32);
            host.ok("map.fly_to", json!({ "east": east, "north": north, "span_m": 48.0, "follow": true }));
            let (frame, _) = host.settle();
            assert_ne!(frame.position.flags, 0);
            let (x, y) = (frame.position.x_pt, frame.position.y_pt);
            let centre = (195.0, (844.0 - bottom) / 2.0);
            assert!((x - centre.0).abs() < 1.0 && (y - centre.1).abs() < 1.0, "{mode}, {bottom} pt sheet: the dot at ({x}, {y}), not {centre:?}");
            // A tap on the dot reaches what is under it.
            let hit = host.ok("map.pick", json!({ "x_pt": x, "y_pt": y }));
            let enu = &hit["hit"]["enu"];
            assert!((enu[0].as_f64().unwrap() as f32 - east).abs() < 0.5 && (enu[1].as_f64().unwrap() as f32 - north).abs() < 0.5, "{mode}: {hit}");
        }
    }
}

#[test]
fn a_route_preview_beside_the_floor_rail_draws_the_names_that_clear_it() {
    // The iOS main flow's route preview to the cafe: a 402 × 874 phone, the search bar down to 126 pt, the preview
    // sheet up to 411 pt, the rail and the 2D/3D button where its screenshot shows them, and the map framed while
    // the route came into view, so labels passing under the rail on the way carry its hysteresis.
    let host = Host::open_without_viewport();
    let phone = |bottom: f32| KnzViewport { pad_top_pt: 126.0, pad_bottom_pt: bottom, ..viewport(402, 874, 1.0) };
    let controls = [[334.0, 135.0, 56.0, 183.0], [342.0, 326.0, 48.0, 48.0]];
    host.set_viewport(&phone(184.0));
    set_controls(&host, &controls);
    host.settle();
    host.session("position.pin", json!({ "at": { "poi_id": "poi-entrance-sw" }, "timestamp_ms": 1_000 }));
    host.ok("map.focus_poi", json!({ "poi_id": "poi-cafe", "select": true }));
    host.set_viewport(&phone(463.0));
    host.settle();
    let to_cafe = json!({ "from": { "poi_id": "poi-entrance-sw" }, "to": { "poi_id": "poi-cafe" }, "profile": "shortest", "now_unix_ms": NOW_MS });
    assert_eq!(host.session("route.plan", to_cafe)["outcome"], "route");
    // The screenshot predates single-floor focus: the stack at true scale.
    host.ok("map.set_cutaway_mode", json!({ "mode": "stack" }));
    host.ok("map.set_explode", json!({ "factor": 1.0 }));
    host.ok("map.set_mode", json!({ "mode": "oblique_3d" }));
    host.ok("map.frame_route", Value::Null);
    let (frame, labels) = host.settle();
    assert!((frame.position.x_pt - 147.0).abs() < 1.0 && (frame.position.y_pt - 336.0).abs() < 1.0, "the screenshot's state");
    let catalog = host.catalog();
    let name = |id: u32| catalog.iter().find(|c| c["label_id"].as_u64() == Some(id.into())).map(|c| c["name"]["en"].as_str().unwrap_or("").to_owned()).unwrap();
    let shown: Vec<String> = labels.iter().map(|l| name(l.label_id)).collect();
    // Main Gate's and the restrooms' collision boxes end 3 and 2 pt short of the rail, their names well clear of it.
    for drawn in ["Main Gate", "Restrooms", "Information", "Clinic"] {
        assert!(shown.iter().any(|n| n == drawn), "{drawn} is left out: {shown:?}");
    }
    let half = knz_scene::labels::CONTROL_CLEARANCE_WIDTH_PT * 0.5;
    let clear = |l: &KnzLabelAnchor| [l.x_pt - half, l.y_pt - 13.0, l.x_pt + half, l.y_pt + 13.0];
    assert!(labels.iter().all(|l| !under_a_control(clear(l), &controls)), "{labels:?}");
    // The ticket office beside the restrooms degrades to an icon/dot pill (never overlapping as a full/name label).
    assert!(
        labels.iter().filter(|l| name(l.label_id) == "Ticket Office").all(|l| ((l.flags & KNZ_LABEL_DEGRADE_MASK) >> KNZ_LABEL_DEGRADE_SHIFT) >= 2),
        "{labels:?}"
    );
}

#[test]
fn abi_5_preserves_markers_progressive_load_and_adds_pip_fields() {
    assert_eq!(crate::ABI_VERSION, 5);
    assert_eq!(super::super::knz_abi_version(), 5);
    assert_eq!(size_of::<KnzLabelAnchor>(), 20);
    assert_eq!(size_of::<KnzFrameOut>(), 96);
    let header = include_str!("../../../include/knz_ffi.h");
    assert!(header.contains("#define KNZ_LABEL_MARKER 0x04") && KNZ_LABEL_MARKER == 0x04);
    for (name, value) in [
        ("KNZ_MARKER_DESIGNATED_POINT", KNZ_MARKER_DESIGNATED_POINT),
        ("KNZ_MARKER_TRANSITION_NEXT", KNZ_MARKER_TRANSITION_NEXT),
        ("KNZ_MARKER_TRANSITION_BACK", KNZ_MARKER_TRANSITION_BACK),
        ("KNZ_MARKER_RESULT_PIN", KNZ_MARKER_RESULT_PIN),
        ("KNZ_MARKER_SAVED_SPOT", KNZ_MARKER_SAVED_SPOT),
    ] {
        assert!(header.contains(&format!("#define {name} {value} ")), "{name} is {value} in knz_ffi.h");
    }
    for (name, value) in [
        ("KNZ_LOAD_STAGE_0_2D_ACTIVE", KNZ_LOAD_STAGE_0_2D_ACTIVE),
        ("KNZ_LOAD_STAGE_1_2D_PLANS", KNZ_LOAD_STAGE_1_2D_PLANS),
        ("KNZ_LOAD_STAGE_2_3D_MESHES", KNZ_LOAD_STAGE_2_3D_MESHES),
        ("KNZ_LOAD_STAGE_3_COMPLETE", KNZ_LOAD_STAGE_3_COMPLETE),
    ] {
        assert!(header.contains(&format!("#define {name} {value} ")), "{name} is {value} in knz_ffi.h");
    }
    assert!(header.contains(&format!("#define KNZ_MAX_MARKERS {}", knz_scene::labels::MAX_MARKERS)));
    // A marker's record: its id where a label's catalog index goes, its class where a tier goes.
    let marker = crate::map::FrameLabel {
        label_id: 4242,
        x_pt: 1.0,
        y_pt: 2.0,
        depth: 0.5,
        tier: KNZ_MARKER_TRANSITION_NEXT,
        selected: false,
        floor_tag: false,
        marker: true,
        degrade: 0,
        side: 0,
        leaving: false,
        route_floor: false,
    };
    let record = KnzLabelAnchor::new(&marker);
    assert_eq!((record.struct_size, record.flags & 0x07, record.tier & 0x3F, record.label_id), (20, KNZ_LABEL_MARKER, KNZ_MARKER_TRANSITION_NEXT, 4242));
    // 4-level degradation, leaving, route_floor round-trip through flags.
    let degraded = crate::map::FrameLabel { degrade: 3, leaving: true, route_floor: true, side: 2, ..marker };
    let rec = KnzLabelAnchor::new(&degraded);
    assert_eq!(rec.flags & KNZ_LABEL_DEGRADE_MASK, KNZ_LABEL_DEGRADE_DOT);
    assert_ne!(rec.flags & KNZ_LABEL_LEAVING, 0);
    assert_ne!(rec.flags & KNZ_LABEL_ROUTE_FLOOR, 0);
    assert_eq!((rec.tier >> KNZ_LABEL_SIDE_SHIFT) & 0x03, 2);
    assert_eq!(std::mem::size_of::<KnzLabelAnchor>(), 20);
}

/// The level and `(east, north)` of the first POI label on show, as a tap on it reports them.
fn spot_of_a_label(host: &Host) -> (String, f64, f64) {
    let (_, labels) = host.settle();
    let label = labels.iter().find(|l| l.flags & KNZ_LABEL_FLOOR_TAG == 0).expect("a POI label");
    let hit = host.ok("map.pick", json!({ "x_pt": label.x_pt, "y_pt": label.y_pt }))["hit"].clone();
    (hit["level_id"].as_str().unwrap().to_owned(), hit["enu"][0].as_f64().unwrap(), hit["enu"][1].as_f64().unwrap())
}

#[test]
fn markers_lead_the_frame_flagged_and_clear_with_an_empty_set() {
    let host = Host::open();
    let (level_id, east, north) = spot_of_a_label(&host);
    let pin = json!({ "id": 42, "class": "designated_point", "level_id": level_id, "east_m": east, "north_m": north });
    assert_eq!(host.ok("map.set_markers", json!({ "markers": [pin] }))["markers"], 1);
    let (frame, labels) = host.settle();
    let first = labels[0];
    assert_eq!((first.flags, first.tier, first.label_id), (KNZ_LABEL_MARKER, KNZ_MARKER_DESIGNATED_POINT, 42));
    assert_eq!(labels.iter().filter(|l| l.flags & KNZ_LABEL_MARKER != 0).count(), 1);
    assert_eq!(frame.labels_total, labels.len() as u32, "the marker counts among the records on show");
    // A buffer with room for one record keeps the marker.
    let mut one = vec![blank_label(); 1];
    let frame = render(host.map, 0.0, &mut one);
    assert_eq!((frame.visible_labels, one[0].flags, one[0].label_id), (1, KNZ_LABEL_MARKER, 42));

    // Refused sets change nothing.
    let many: Vec<Value> = (0..65).map(|id| json!({ "id": id, "class": "saved_spot", "floor": 1, "east_m": east, "north_m": north })).collect();
    assert_eq!(host.err("map.set_markers", json!({ "markers": many })), "invalid_request");
    assert_eq!(host.err("map.set_markers", json!({ "markers": [{ "id": 1, "class": "balloon", "floor": 1, "east_m": 0, "north_m": 0 }] })), "invalid_request");
    assert_eq!(
        host.err("map.set_markers", json!({ "markers": [{ "id": 1, "class": "result_pin", "level_id": "level-9f", "east_m": 0, "north_m": 0 }] })),
        "unknown_level"
    );
    assert_eq!(
        host.err("map.set_markers", json!({ "markers": [{ "id": 1, "class": "result_pin", "floor": 99, "east_m": 0, "north_m": 0 }] })),
        "unknown_level"
    );
    let both = json!({ "id": 1, "class": "result_pin", "floor": 1, "level_id": level_id, "east_m": 0, "north_m": 0 });
    assert_eq!(host.err("map.set_markers", json!({ "markers": [both] })), "invalid_request");
    let twice = json!({ "id": 1, "class": "result_pin", "floor": 1, "east_m": 0, "north_m": 0 });
    assert_eq!(host.err("map.set_markers", json!({ "markers": [twice, twice] })), "invalid_request");
    assert_eq!(host.settle().1.iter().filter(|l| l.flags & KNZ_LABEL_MARKER != 0).map(|l| l.label_id).collect::<Vec<_>>(), [42]);
    // 64 are taken.
    let full: Vec<Value> = (0..64).map(|id| json!({ "id": id, "class": "saved_spot", "floor": 1, "east_m": east, "north_m": north })).collect();
    assert_eq!(host.ok("map.set_markers", json!({ "markers": full }))["markers"], 64);

    assert_eq!(host.ok("map.set_markers", json!({ "markers": [] }))["markers"], 0);
    assert!(host.settle().1.iter().all(|l| l.flags & KNZ_LABEL_MARKER == 0));
}

#[test]
fn a_route_is_paged_floor_by_floor_with_its_landings() {
    let host = Host::open();
    assert_eq!(host.ok("map.route_floors", Value::Null)["floors"], json!([]), "no route, no legs");
    assert_eq!(host.ok("map.show_route_floor", json!({ "leg_index": 0 }))["shown"], false);
    host.session(
        "route.plan",
        json!({ "from": { "node_id": nodes::ENTRANCE }, "to": { "node_id": nodes::PLATFORM_3F }, "profile": "shortest", "now_unix_ms": NOW_MS }),
    );
    let floors = host.ok("map.route_floors", Value::Null)["floors"].as_array().unwrap().clone();
    let levels: Vec<&str> = floors.iter().map(|f| f["level_id"].as_str().unwrap()).collect();
    assert_eq!(levels, ["level-1f", "level-2f", "level-3f"]);
    assert_eq!(floors.iter().map(|f| f["leg_index"].as_u64().unwrap()).collect::<Vec<_>>(), [0, 1, 2]);
    assert!(floors[0]["prev_anchor"].is_null() && floors[2]["next_anchor"].is_null());
    let next = &floors[0]["next_anchor"];
    assert_eq!((next["to_level_id"].as_str(), next["connector"].as_str()), (Some("level-2f"), Some("escalator")));
    assert_eq!(floors[1]["prev_anchor"]["to_level_id"], "level-1f");
    assert_eq!(floors[1]["next_anchor"]["to_floor_index"], floors[2]["floor_index"]);
    assert!(floors.iter().all(|f| f["short_name"].is_string()));

    // Paging to 2F: the plan shows that storey, with the leg's landings framed.
    let shown = host.ok("map.show_route_floor", json!({ "leg_index": 1 }));
    assert_eq!((shown["shown"].as_bool(), shown["leg_index"].as_u64(), shown["view"]["level_id"].as_str()), (Some(true), Some(1), Some("level-2f")));
    let leg = &floors[1];
    let bubble = |id: u32, class: &str, anchor: &Value| json!({ "id": id, "class": class, "level_id": leg["level_id"], "east_m": anchor["east_m"], "north_m": anchor["north_m"] });
    host.ok("map.set_markers", json!({ "markers": [bubble(1, "transition_next", &leg["next_anchor"]), bubble(2, "transition_back", &leg["prev_anchor"])] }));
    let (frame, labels) = host.settle();
    assert_eq!(frame.view_mode, KNZ_VIEW_PLAN_2D);
    let mut bubbles: Vec<(u32, u8)> = labels.iter().filter(|l| l.flags & KNZ_LABEL_MARKER != 0).map(|l| (l.label_id, l.tier)).collect();
    bubbles.sort_unstable();
    assert_eq!(bubbles, [(1, KNZ_MARKER_TRANSITION_NEXT), (2, KNZ_MARKER_TRANSITION_BACK)], "both landings of the 2F leg are in view");
    // Back on 1F the 2F bubbles are on a storey not on show.
    assert_eq!(host.ok("map.show_route_floor", json!({ "floor": frame.active_floor - 1 }))["leg_index"], 0);
    assert!(host.settle().1.iter().all(|l| l.flags & KNZ_LABEL_MARKER == 0));

    assert_eq!(host.ok("map.show_route_floor", json!({ "leg_index": 9 }))["shown"], false);
    assert_eq!(host.err("map.show_route_floor", json!({ "leg_index": 1, "floor": 2 })), "invalid_request");
    assert_eq!(host.err("map.show_route_floor", json!({})), "invalid_request");
}

#[test]
fn result_set_projects_result_pins_quiets_labels_picks_and_clears() {
    let host = Host::open();
    let catalog = host.ok("map.labels_catalog", Value::Null)["labels"].as_array().unwrap().clone();
    let (_, before) = host.settle();
    let regular_before = before.iter().filter(|l| l.flags & (KNZ_LABEL_MARKER | KNZ_LABEL_FLOOR_TAG) == 0).count();
    assert!(regular_before > 2);

    let set = host.ok("map.set_result_set", json!({ "poi_ids": ["poi-restroom-1f", "poi-lockers", "poi-nonexistent"] }));
    assert_eq!((set["count"].as_u64(), set["active"].as_bool()), (Some(2), Some(true)));

    let (_, active) = host.settle();
    let pins: Vec<_> = active.iter().filter(|l| l.flags & KNZ_LABEL_MARKER != 0 && l.tier == KNZ_MARKER_RESULT_PIN).copied().collect();
    let regular_during = active.iter().filter(|l| l.flags & (KNZ_LABEL_MARKER | KNZ_LABEL_FLOOR_TAG) == 0).count();
    assert_eq!(regular_during, 0, "regular POI labels go quiet while a result set is active");
    assert!(!pins.is_empty());

    // Tapping a result pin via map.pick resolves to its POI and marks it selected.
    let first_pin = pins[0];
    let expected_poi = catalog[first_pin.label_id as usize]["poi_id"].as_str().unwrap();
    assert!(matches!(expected_poi, "poi-restroom-1f" | "poi-lockers"));
    assert!(catalog[first_pin.label_id as usize]["stanavi_icon"].is_string());
    let picked = host.ok("map.pick", json!({ "x_pt": first_pin.x_pt, "y_pt": first_pin.y_pt, "select": true }));
    assert_eq!(picked["hit"]["poi_id"].as_str(), Some(expected_poi));

    let (_, after_select) = host.settle();
    let selected_pin = after_select
        .iter()
        .find(|l| l.flags & KNZ_LABEL_MARKER != 0 && l.tier == KNZ_MARKER_RESULT_PIN && l.label_id == first_pin.label_id)
        .expect("selected result pin stays visible");
    assert_ne!(selected_pin.flags & KNZ_LABEL_SELECTED, 0);

    // Clearing restores regular labels.
    let cleared = host.ok("map.set_result_set", json!({ "poi_ids": [] }));
    assert_eq!((cleared["count"].as_u64(), cleared["active"].as_bool()), (Some(0), Some(false)));
    host.ok("map.clear_selection", Value::Null);
    let (_, after_clear) = host.settle();
    assert!(after_clear.iter().all(|l| l.flags & KNZ_LABEL_MARKER == 0));
    let regular_after = after_clear.iter().filter(|l| l.flags & (KNZ_LABEL_MARKER | KNZ_LABEL_FLOOR_TAG) == 0).count();
    assert_eq!(regular_after, regular_before);
}

#[test]
fn host_result_pin_marker_does_not_collide_with_catalog_pois() {
    let host = Host::open();
    let catalog = host.ok("map.labels_catalog", Value::Null)["labels"].as_array().unwrap().clone();
    // Pick a catalog POI on 2F so it can never legitimately be picked on 1F.
    let cafe_entry = catalog.iter().find(|l| l["poi_id"].as_str() == Some("poi-cafe")).expect("poi-cafe in catalog");
    let cafe_label_id = cafe_entry["label_id"].as_u64().unwrap() as u32;
    assert_eq!(cafe_entry["level_id"].as_str(), Some("level-2f"));

    // Select poi-cafe (switches to 2F), then return to 1F while keeping poi-cafe selected.
    host.ok("map.focus_poi", json!({ "poi_id": "poi-cafe", "select": true }));
    host.ok("map.set_floor", json!({ "level_id": "level-1f" }));
    host.ok("map.frame_station", Value::Null);

    // Place a host-set `result_pin` marker on 1F whose id equals poi-cafe's catalog label_id.
    let (level_id, east, north) = spot_of_a_label(&host);
    assert_eq!(level_id, "level-1f");
    host.ok(
        "map.set_markers",
        json!({ "markers": [{ "id": cafe_label_id, "class": "result_pin", "level_id": "level-1f", "east_m": east, "north_m": north }] }),
    );

    // 1. With no active result set, the host marker is neither flagged selected nor picked as poi-cafe.
    let (_, labels) = host.settle();
    let host_pin = labels
        .iter()
        .find(|l| l.flags & KNZ_LABEL_MARKER != 0 && l.tier == KNZ_MARKER_RESULT_PIN && l.label_id == cafe_label_id)
        .copied()
        .expect("host result_pin marker is visible on 1F");
    assert_eq!(host_pin.flags & KNZ_LABEL_SELECTED, 0, "host result_pin must not inherit selected state from catalog label");
    let picked = host.ok("map.pick", json!({ "x_pt": host_pin.x_pt, "y_pt": host_pin.y_pt }));
    assert_ne!(picked["hit"]["poi_id"].as_str(), Some("poi-cafe"), "host result_pin must not mis-pick an unrelated catalog POI");

    // 2. Even when poi-cafe IS in the active result set, the host-set marker on 1F stays distinct.
    host.ok("map.set_result_set", json!({ "poi_ids": ["poi-cafe"] }));
    let (_, labels_with_rs) = host.settle();
    let host_pin_with_rs = labels_with_rs
        .iter()
        .find(|l| l.flags & KNZ_LABEL_MARKER != 0 && l.tier == KNZ_MARKER_RESULT_PIN && l.label_id == cafe_label_id)
        .copied()
        .expect("host result_pin marker stays visible on 1F");
    assert_eq!(host_pin_with_rs.flags & KNZ_LABEL_SELECTED, 0, "host result_pin must stay unselected even when result_set contains the same id");
    let picked_with_rs = host.ok("map.pick", json!({ "x_pt": host_pin_with_rs.x_pt, "y_pt": host_pin_with_rs.y_pt }));
    assert_ne!(picked_with_rs["hit"]["poi_id"].as_str(), Some("poi-cafe"), "host result_pin must not mis-pick even when result_set is active");
}

/// Points the collapsed nav sheet covers (`PR-G3`).
const COLLAPSED_SHEET_PT: f32 = 132.0;

/// A trip from the information desk to the annex, started and followed heading-up as the apps do, on a phone
/// with the collapsed nav sheet. Returns the host and the start.
fn trip_under_way(mode: &str) -> (Host, (f32, f32)) {
    let host = Host::open();
    host.set_viewport(&KnzViewport { pad_bottom_pt: COLLAPSED_SHEET_PT, ..viewport(390, 844, 1.0) });
    let at = host.session("position.pin", json!({ "at": { "poi_id": "poi-info" }, "timestamp_ms": 1_000 }))["estimate"]["xyz"].clone();
    let start = (at[0].as_f64().unwrap() as f32, at[1].as_f64().unwrap() as f32);
    let from = json!({ "x": start.0, "y": start.1, "level_id": "level-1f" });
    let planned = host.session("route.plan", json!({ "from": from, "to": { "node_id": nodes::ANNEX }, "profile": "shortest", "now_unix_ms": NOW_MS }));
    assert_eq!(planned["outcome"], "route", "{planned}");
    let started = host.session("nav.start", json!({ "mode": "live", "locale": "en", "voice": "alerts", "now_ms": 1_000 }));
    assert_eq!(started["nav"]["phase"]["kind"], "guiding", "{started}");
    host.ok("map.set_mode", json!({ "mode": mode }));
    host.ok("map.fly_to", json!({ "east": start.0, "north": start.1, "span_m": 48.0, "azimuth_rad": 0.0, "follow": true }));
    for _ in 0..180 {
        host.frame(1.0 / 60.0);
    }
    (host, start)
}

#[test]
fn an_active_trip_leads_the_traveller_into_the_lower_third_and_keeps_the_users_tilt() {
    for (mode, view) in [("plan_2d", KNZ_VIEW_PLAN_2D), ("oblique_3d", KNZ_VIEW_OBLIQUE_3D)] {
        let (host, _) = trip_under_way(mode);
        let (frame, _) = host.frame(1.0 / 60.0);
        assert_eq!(frame.view_mode, view, "{mode}: the director changed the user's mode");
        let p = frame.position;
        assert_eq!(p.flags & KNZ_POSITION_PRESENT, KNZ_POSITION_PRESENT);
        let at = p.y_pt / (844.0 - COLLAPSED_SHEET_PT);
        assert!(at > 2.0 / 3.0 && at < 0.76, "{mode}: the dot at {at} of the free height ({} pt)", p.y_pt);
        assert!((p.x_pt - 195.0).abs() < 1.0, "{mode}: the dot at x {}", p.x_pt);
        // The renderer draws the halo around the raw estimate during the trip; the host's disc yields to it.
        assert_eq!(p.accuracy_radius_pt, 0.0, "{mode}");
        let map = unsafe { &*host.map }.lock();
        let rig = map.scene().camera().rig();
        let tilt = if mode == "plan_2d" { 0.0 } else { knz_scene::camera::TILT_3D };
        assert!((rig.tilt - tilt).abs() < 1e-3, "{mode}: tilt {}", rig.tilt);
        assert!(map.nav_pinned().len() <= knz_scene::labels::MAX_PINNED);
    }
}

/// The principal-point shift that shows the focus at the centre of the free area above the collapsed sheet.
const FREE_CENTRE_SHIFT_PT: f32 = (844.0 - COLLAPSED_SHEET_PT) * 0.5 - 422.0;

#[test]
fn a_tap_on_the_led_traveller_picks_where_the_traveller_stands() {
    for mode in ["plan_2d", "oblique_3d"] {
        let (host, start) = trip_under_way(mode);
        let (frame, _) = host.frame(1.0 / 60.0);
        {
            let map = unsafe { &*host.map }.lock();
            assert_eq!(map.scene().camera().follow_lead(), knz_scene::nav_camera::LEAD_FRACTION, "{mode}: the view is led");
        }
        let p = frame.position;
        let picked = host.ok("map.pick", json!({ "x_pt": p.x_pt, "y_pt": p.y_pt, "select": false }));
        let hit = &picked["hit"];
        assert_eq!(hit["level_id"], "level-1f", "{mode}: {picked}");
        let enu = &hit["enu"];
        let (east, north) = (enu[0].as_f64().unwrap() as f32, enu[1].as_f64().unwrap() as f32);
        assert!((east - start.0).hypot(north - start.1) < 1.0, "{mode}: picked ({east}, {north}) for the traveller at {start:?}");
    }
}

#[test]
fn framing_out_of_a_heading_up_follow_centres_in_the_free_area_without_the_lead() {
    for mode in ["plan_2d", "oblique_3d"] {
        for (call, payload) in [("map.frame_route", Value::Null), ("map.focus_poi", json!({ "poi_id": "poi-cafe" }))] {
            let (host, _) = trip_under_way(mode);
            let goal = || unsafe { &*host.map }.lock().scene().camera().goal();
            {
                let map = unsafe { &*host.map }.lock();
                assert_eq!(map.scene().camera().follow_lead(), knz_scene::nav_camera::LEAD_FRACTION, "{mode} {call}");
            }
            host.ok(call, payload);
            let framed = goal();
            {
                let map = unsafe { &*host.map }.lock();
                assert_eq!(map.scene().camera().follow_lead(), 0.0, "{mode} {call}: the lead outlived the framing");
            }
            assert!((framed.shift_y - FREE_CENTRE_SHIFT_PT).abs() < 0.5, "{mode} {call}: framed with shift_y {}", framed.shift_y);
            for _ in 0..180 {
                host.frame(1.0 / 60.0);
            }
            let settled = goal();
            for (what, a, b) in
                [("x", framed.x, settled.x), ("n", framed.n, settled.n), ("span", framed.span, settled.span), ("shift_y", framed.shift_y, settled.shift_y)]
            {
                assert!((a - b).abs() < 1e-3, "{mode} {call}: the framing drifted in {what} from {a} to {b}");
            }
        }
    }
}

#[test]
fn a_north_up_follow_after_heading_up_lets_the_bearing_and_the_lead_go() {
    for mode in ["plan_2d", "oblique_3d"] {
        let (host, start) = trip_under_way(mode);
        {
            let map = unsafe { &*host.map }.lock();
            assert!(map.scene().camera().is_following_bearing(), "{mode}");
        }
        host.ok("map.fly_to", json!({ "east": start.0, "north": start.1, "follow": true }));
        for _ in 0..120 {
            host.frame(1.0 / 60.0);
        }
        let (frame, _) = host.frame(1.0 / 60.0);
        let map = unsafe { &*host.map }.lock();
        let camera = map.scene().camera();
        assert!(!camera.is_following_bearing(), "{mode}: the heading is still chased");
        assert!(camera.is_following(), "{mode}: the traveller is still followed");
        assert_eq!(camera.follow_lead(), 0.0, "{mode}");
        assert!((camera.rig().shift_y - FREE_CENTRE_SHIFT_PT).abs() < 0.5, "{mode}: shift_y {}", camera.rig().shift_y);
        let centre = (844.0 - COLLAPSED_SHEET_PT) * 0.5;
        assert!((frame.position.y_pt - centre).abs() < 2.0, "{mode}: the dot at {}, not {centre}", frame.position.y_pt);
    }
}

#[test]
fn a_step_jump_shows_its_place_at_the_free_areas_centre() {
    let (host, start) = trip_under_way("oblique_3d");
    host.ok("map.fly_to", json!({ "east": start.0 + 5.0, "north": start.1 }));
    let map = unsafe { &*host.map }.lock();
    assert_eq!(map.scene().camera().follow_lead(), 0.0);
    assert!((map.scene().camera().goal().shift_y - FREE_CENTRE_SHIFT_PT).abs() < 0.5, "shift_y {}", map.scene().camera().goal().shift_y);
}

#[test]
fn ending_the_trip_hands_the_view_back_centred_with_the_hosts_disc() {
    let (host, start) = trip_under_way("oblique_3d");
    host.session("nav.end", json!({ "now_ms": 5_000 }));
    host.ok("map.fly_to", json!({ "east": start.0, "north": start.1, "follow": true }));
    for _ in 0..180 {
        host.frame(1.0 / 60.0);
    }
    let (frame, _) = host.frame(1.0 / 60.0);
    let centre = (844.0 - COLLAPSED_SHEET_PT) * 0.5;
    assert!((frame.position.y_pt - centre).abs() < 2.0, "the dot at {} after the trip, not {centre}", frame.position.y_pt);
    let map = unsafe { &*host.map }.lock();
    assert_eq!(map.scene().camera().follow_lead(), 0.0);
    assert!(map.nav_pinned().is_empty());
    assert!(map.scene().route_cue().is_none());
}

#[test]
fn a_scrubbed_demo_walk_stays_locked_to_the_dot_frame_by_frame() {
    let (host, _) = trip_under_way("oblique_3d");
    for i in 1..=60 {
        let scrub = host.session("position.scrub", json!({ "progress_m": i as f32 * 0.05, "timestamp_ms": 2_000 + i * 16 }));
        let xyz = &scrub["estimate"]["xyz"];
        let enu = [xyz[0].as_f64().unwrap() as f32, xyz[1].as_f64().unwrap() as f32, xyz[2].as_f64().unwrap() as f32];
        let (frame, _) = host.frame(1.0 / 60.0);
        let map = unsafe { &*host.map }.lock();
        let want = map
            .scene()
            .project_position(&knz_scene::UserPosition {
                enu,
                level: map.scene().assets().floors[map.scene().active_floor()].levels.first().copied(),
                accuracy_m: 0.0,
                heading_deg: None,
            })
            .unwrap();
        assert!((frame.position.x_pt - want.x).abs() < 0.01 && (frame.position.y_pt - want.y).abs() < 0.01, "frame {i}: the dot lags the scrub");
    }
}

#[test]
fn the_maneuver_arrowhead_rides_ahead_and_the_trips_landmarks_are_pinned() {
    let (host, _) = trip_under_way("plan_2d");
    let walked = host.session("nav.state", json!({}))["nav"]["progress_m"].as_f64().unwrap() as f32;
    let map = unsafe { &*host.map }.lock();
    let cue = map.scene().route_cue().expect("walking towards the first turn, the ribbon carries its arrowhead");
    let length = map.scene().route().unwrap().length_m;
    assert!(cue > walked && cue < length, "the arrowhead at {cue} m, walked {walked} m of {length} m");
    let pinned = map.nav_pinned();
    assert!(!pinned.is_empty() && pinned.len() <= knz_scene::labels::MAX_PINNED, "{:?}", pinned.as_slice());
}

#[test]
fn pr_f16_route_stack_gesture_end_and_mid_tilt_pick_work_on_abi_5() {
    assert_eq!(super::super::knz_abi_version(), 5);
    assert_eq!(size_of::<KnzLabelAnchor>(), 20);
    let host = Host::open();
    // Additive RouteStack mode via map.set_cutaway_mode (falls back to SingleFloor explode_max=1 without route).
    let rs = host.ok("map.set_cutaway_mode", json!({ "mode": "route_stack" }));
    assert_eq!(rs["cutaway_mode"], "route_stack");
    assert_eq!(rs["cutaway"], "route_stack");
    assert_eq!(rs["explode_max"], 1.0);

    // Tilt gesture < 8° followed by map.gesture_end snaps cleanly back to exact 2D ortho keeping bearing.
    host.ok("map.set_mode", json!({ "mode": "oblique_3d" }));
    host.ok("map.fly_to", json!({ "azimuth_rad": 0.65, "tilt_rad": 0.4 }));
    host.settle();
    let tilt_below = 5.0_f32.to_radians() - 0.4;
    unsafe { knz_map_gesture(host.map, 195.0, 422.0, 0.0, 0.0, 1.0, 0.0, tilt_below) };
    let snapped = host.ok("map.gesture_end", Value::Null);
    assert_eq!(snapped["mode"], "plan_2d");
    assert_eq!(snapped["tilt_rad"].as_f64().unwrap(), 0.0);
    assert!((snapped["azimuth_rad"].as_f64().unwrap() - 0.65).abs() < 1e-3);

    // Mid-tilt pick parity across tau = 0.0, 0.5, 1.0.
    host.settle();
    for &tau in &[0.0f32, 0.5, 1.0] {
        if tau == 0.0 {
            host.ok("map.set_mode", json!({ "mode": "plan_2d" }));
            host.ok("map.fly_to", json!({ "east": 0.0, "north": 0.0, "span_m": 80.0 }));
            host.settle();
        } else {
            host.ok("map.set_mode", json!({ "mode": "oblique_3d" }));
            host.ok("map.fly_to", json!({ "east": 0.0, "north": 0.0, "span_m": 80.0, "tilt_rad": tau * knz_scene::camera::TILT_3D }));
            host.settle();
        }
        let target = {
            let map = unsafe { &*host.map }.lock();
            map.scene().camera().snapshot(map.scene().explode()).project(knz_scene::math::vec3(0.0, 0.0, 0.0))
        };
        let pick = host.ok("map.pick", json!({ "x_pt": target.x, "y_pt": target.y, "select": false }));
        let hit = pick["hit"].as_object().unwrap_or_else(|| panic!("tau={tau}: pick missed at {target:?}"));
        let enu = hit["enu"].as_array().unwrap();
        let dx = enu[0].as_f64().unwrap() as f32;
        let dy = enu[1].as_f64().unwrap() as f32;
        assert!(dx.hypot(dy) < 0.25, "tau={tau}: pick enu ({dx}, {dy}) drifted from (0, 0)");
    }
}

#[test]
fn pr_f19_set_pip_and_abi_5_frame_out_fields() {
    let host = Host::open();
    host.set_viewport(&viewport(390, 844, 1.0));
    let planned = host.session(
        "route.plan",
        json!({
            "from": { "node_id": nodes::ENTRANCE },
            "to": { "node_id": nodes::PLATFORM_3F },
            "profile": "step_free",
            "now_unix_ms": NOW_MS
        }),
    );
    assert_eq!(planned["outcome"], "route", "{planned}");

    // Disabled initially -> frame reports inactive PiP and KNZ_PIP_NONE.
    let (f0, _) = host.frame(0.0);
    assert_eq!(f0.pip_flags, 0);
    assert_eq!(f0.pip_transition_index, KNZ_PIP_NONE);

    // Enable PiP on transition 0 (elevator on step_free route) -> returns metadata + stops + sets KNZ_PIP_ACTIVE | KNZ_PIP_ELEVATOR.
    let res = host.ok(
        "map.set_pip",
        json!({
            "enabled": true,
            "rect_pt": [12.0, 500.0, 160.0, 612.0],
            "corner_radius_pt": 14.0,
            "expanded": false,
            "transition_index": 0
        }),
    );
    assert_eq!(res["active"], true);
    assert_eq!(res["kind"], "elevator");
    assert!(res["from_level"].is_string());
    assert!(res["to_level"].is_string());
    assert!(res["stops"].as_array().is_some_and(|s| s.len() >= 2));

    let (f1, _) = host.frame(0.0);
    assert_ne!(f1.pip_flags & KNZ_PIP_ACTIVE, 0);
    assert_ne!(f1.pip_flags & KNZ_PIP_ELEVATOR, 0);
    assert_eq!(f1.pip_transition_index, 0);

    // Disable with minimal payload `{ "enabled": false }`.
    let off = host.ok("map.set_pip", json!({ "enabled": false }));
    assert_eq!(off["active"], false);
    assert!(off["kind"].is_null());
    let (f2, _) = host.frame(0.0);
    assert_eq!(f2.pip_flags, 0);
    assert_eq!(f2.pip_transition_index, KNZ_PIP_NONE);
}

#[test]
fn position_stale_flag_tracks_sensor_age_and_keeps_abi_5_layout() {
    assert_eq!(super::super::knz_abi_version(), 5);
    assert_eq!(size_of::<KnzFrameOut>(), 96);
    assert_eq!(size_of::<KnzPositionAnchor>(), 40);
    assert_eq!(size_of::<KnzLabelAnchor>(), 20);
    assert_eq!(KNZ_POSITION_STALE, 1 << 5);

    let host = Host::open();
    host.set_viewport(&viewport(390, 844, 1.0));

    // Manual pin is never marked stale even after > 10 s without updates.
    let _ = host.session("position.pin", json!({ "at": { "node_id": nodes::ENTRANCE }, "timestamp_ms": 1_000 }));
    let (f_pin0, _) = host.frame(0.0);
    assert_ne!(f_pin0.position.flags & KNZ_POSITION_PRESENT, 0);
    assert_eq!(f_pin0.position.flags & KNZ_POSITION_STALE, 0);
    for _ in 0..12 {
        let (f_pin, _) = host.frame(1.0);
        assert_eq!(f_pin.position.flags & KNZ_POSITION_STALE, 0, "manual pin must never turn stale");
    }

    // Live sensor fix starts fresh, becomes stale after > 10 s without a new estimate, and recovers on a new fix.
    let _ = host.session(
        "position.sensors",
        json!({
            "steps": [{
                "timestamp_ms": 2_000,
                "step_length_m": 0.7,
                "heading_deg": 90.0,
                "heading_accuracy_deg": 15.0,
                "mag_field_ut": 46.0
            }]
        }),
    );
    let (f_fresh, _) = host.frame(0.0);
    assert_ne!(f_fresh.position.flags & KNZ_POSITION_PRESENT, 0);
    assert_eq!(f_fresh.position.flags & KNZ_POSITION_STALE, 0);

    for _ in 0..11 {
        let _ = host.frame(1.0);
    }
    let (f_stale, _) = host.frame(0.5);
    assert_ne!(f_stale.position.flags & KNZ_POSITION_STALE, 0, "sensor fix >10s old should set KNZ_POSITION_STALE");

    let _ = host.session(
        "position.sensors",
        json!({
            "steps": [{
                "timestamp_ms": 14_000,
                "step_length_m": 0.7,
                "heading_deg": 90.0,
                "heading_accuracy_deg": 15.0,
                "mag_field_ut": 46.0
            }]
        }),
    );
    let (f_recovered, _) = host.frame(0.0);
    assert_eq!(f_recovered.position.flags & KNZ_POSITION_STALE, 0, "fresh sensor fix should clear KNZ_POSITION_STALE");
}

#[test]
fn explore_idle_clock_stale_transition_zeroes_screen_radius_tints_gpu_halo_and_returns_idle() {
    let host = Host::open();
    host.set_viewport(&viewport(390, 844, 1.0));
    host.ok("map.set_floor", json!({ "level_id": "level-1f" }));

    // Seed with a manual pin then walk several PDR steps in Explore mode so the
    // live Sensor fix has a visible accuracy halo (`accuracy_m > 2 m`) without active nav.
    let _ = host.session("position.pin", json!({ "at": { "node_id": nodes::ENTRANCE }, "timestamp_ms": 1_000 }));
    let steps: Vec<_> = (0..10)
        .map(|i| {
            json!({
                "timestamp_ms": 2_000 + i * 500,
                "step_length_m": 0.7,
                "heading_deg": 90.0,
                "heading_accuracy_deg": 25.0,
                "mag_field_ut": 46.0
            })
        })
        .collect();
    let _ = host.session("position.sensors", json!({ "steps": steps }));

    // Settle initial animations (glide/halo). While fresh in Explore mode:
    // - GPU owns the halo, so screen accuracy_radius_pt is 0 (no host double halo)
    // - GPU halo uses route blue
    // - pacing stays KNZ_PACING_SLOW so an idle host wakes when STALE_AGE_S elapses
    let (fresh, _) = host.settle();
    assert_ne!(fresh.position.flags & KNZ_POSITION_PRESENT, 0);
    assert_eq!(fresh.position.flags & KNZ_POSITION_STALE, 0);
    assert!(fresh.position.accuracy_m > 1.5, "sensor fix has non-trivial accuracy");
    assert_eq!(fresh.position.accuracy_radius_pt, 0.0, "Explore mode GPU halo zeroes host screen disc");
    assert_eq!(fresh.pacing, KNZ_PACING_SLOW, "fresh live sensor fix wakes host until STALE_AGE_S");
    {
        let mut map = unsafe { &*host.map }.lock();
        let halo = map.scene_mut().snapshot().halo.expect("Explore GPU halo active");
        assert_eq!(halo.color, map.scene().theme().route.linear(), "fresh GPU halo is route blue");
    }

    // Simulate an idle pause (wall/monotonic clock advances past STALE_AGE_S = 10 s),
    // then resume with dt = 0.0 (matching Android MapHost's idle-resume dt reset).
    unsafe { &*host.map }.lock().advance_estimate_clock_for_test(11.0);
    let (stale, _) = host.frame(0.0);
    assert_ne!(stale.position.flags & KNZ_POSITION_STALE, 0, "dt=0 resume after idle clock >10s sets KNZ_POSITION_STALE");
    assert_eq!(stale.position.accuracy_radius_pt, 0.0);
    assert_eq!(stale.pacing, KNZ_PACING_IDLE, "pacing returns to Idle once stale is painted");
    {
        let mut map = unsafe { &*host.map }.lock();
        let halo = map.scene_mut().snapshot().halo.expect("stale Explore GPU halo remains visible");
        assert_eq!(halo.color, map.scene().theme().ink3.linear(), "stale GPU halo uses muted slate theme.ink3");
        assert_ne!(halo.color, map.scene().theme().route.linear());
    }
}

#[test]
fn duplicate_json_keys_in_map_calls_fail_without_mutating_camera() {
    let host = Host::open();
    host.ok("map.set_mode", json!({ "mode": "oblique_3d" }));
    let (_, labels_before) = host.settle();
    let (rig_before, goal_before) = {
        let map = unsafe { &*host.map }.lock();
        (map.scene().camera().rig(), map.scene().camera().goal())
    };

    let call_raw = |method: &str, raw: &str| {
        let method = CString::new(method).unwrap();
        let mut out = empty();
        let status = unsafe { knz_map_call(host.map, method.as_ptr(), raw.as_ptr(), raw.len(), &mut out) };
        (status, take(out))
    };

    for (method, raw) in [
        ("map.fly_to", r#"{"span_m":"bad","span_m":60}"#),
        ("map.fly_to", r#"{"span_m":60,"span\u005fm":25}"#),
        ("map.set_obstacles", r#"{"rects":[{"x":1,"x":2,"y":10,"w":24,"h":37}]}"#),
        ("map.set_markers", r#"{"markers":[{"id":1,"id":2,"class":"saved_spot","level_id":"level-1f","east_m":0.0,"north_m":0.0}]}"#),
    ] {
        let (status, err) = call_raw(method, raw);
        assert_eq!(status, KNZ_ERROR, "{method} {raw}: {err}");
        assert_eq!(err["code"], "invalid_request", "{method} {raw}: {err}");
    }

    let (_, labels_after) = host.settle();
    let (rig_after, goal_after) = {
        let map = unsafe { &*host.map }.lock();
        (map.scene().camera().rig(), map.scene().camera().goal())
    };
    assert_eq!(format!("{rig_after:?}"), format!("{rig_before:?}"), "rejected map calls must not move the camera");
    assert_eq!(format!("{goal_after:?}"), format!("{goal_before:?}"), "rejected map calls must not change the camera goal");
    assert_eq!(labels_after, labels_before);
}

#[test]
fn explicit_locate_recentres_after_rotation_and_keeps_view_still_across_padding() {
    let portrait = KnzViewport { pad_top_pt: 114.3, pad_bottom_pt: 236.2, ..viewport(1080, 2400, 2.625) };
    let landscape = KnzViewport { pad_top_pt: 92.2, pad_bottom_pt: 188.2, ..viewport(2400, 1080, 2.625) };
    let portrait_centre_y = (portrait.pad_top_pt + portrait.height_px as f32 / portrait.scale_factor - portrait.pad_bottom_pt) * 0.5;
    let portrait_shift_y = (portrait.pad_top_pt - portrait.pad_bottom_pt) * 0.5;
    let landscape_centre_y = (landscape.pad_top_pt + landscape.height_px as f32 / landscape.scale_factor - landscape.pad_bottom_pt) * 0.5;
    let landscape_shift_y = (landscape.pad_top_pt - landscape.pad_bottom_pt) * 0.5;
    assert!((landscape_shift_y - portrait_shift_y).abs() > 12.0, "test expects ~13 dp orientation shift delta");

    for mode in ["plan_2d", "oblique_3d"] {
        let host = Host::open_without_viewport();
        host.set_viewport(&portrait);
        host.ok("map.set_mode", json!({ "mode": mode }));
        let at = host.session("position.pin", json!({ "at": { "poi_id": "poi-info" }, "timestamp_ms": 1_000 }))["estimate"]["xyz"].clone();
        let (east, north) = (at[0].as_f64().unwrap() as f32, at[1].as_f64().unwrap() as f32);

        // Opening / Locate in Portrait centres the traveller in Portrait's free area.
        host.ok("map.fly_to", json!({ "east": east, "north": north, "span_m": 60.0 }));
        let (frame, _) = host.settle();
        assert!((frame.position.y_pt - portrait_centre_y).abs() < 0.5, "{mode} portrait open: dot y={} vs {portrait_centre_y}", frame.position.y_pt);

        // Rotate Portrait -> Landscape: must NOT auto-recenter before explicit Locate.
        host.set_viewport(&landscape);
        host.settle();
        {
            let map = unsafe { &*host.map }.lock();
            assert!(
                (map.scene().camera().rig().shift_y - portrait_shift_y).abs() < 0.5,
                "{mode} rotation alone must keep shift_y={portrait_shift_y}, got {}",
                map.scene().camera().rig().shift_y
            );
        }

        // Explicit Locate in Landscape updates shift_y to Landscape's free-area centre.
        host.ok("map.fly_to", json!({ "east": east, "north": north, "span_m": 60.0 }));
        let (frame, _) = host.settle();
        assert!((frame.position.y_pt - landscape_centre_y).abs() < 0.5, "{mode} landscape Locate: dot y={} vs {landscape_centre_y}", frame.position.y_pt);
        {
            let map = unsafe { &*host.map }.lock();
            assert!(
                (map.scene().camera().rig().shift_y - landscape_shift_y).abs() < 0.5,
                "{mode} landscape Locate shift_y={} vs {landscape_shift_y}",
                map.scene().camera().rig().shift_y
            );
        }

        // After Locate, a sheet/padding change alone keeps the view put (centre stays released).
        let after_locate_pos = (frame.position.x_pt, frame.position.y_pt);
        let landscape_peek = KnzViewport { pad_bottom_pt: 56.0, ..landscape };
        host.set_viewport(&landscape_peek);
        let (frame_peek, _) = host.settle();
        assert!(
            (frame_peek.position.x_pt - after_locate_pos.0).abs() < 0.1 && (frame_peek.position.y_pt - after_locate_pos.1).abs() < 0.1,
            "{mode} padding after Locate must keep dot put"
        );
        host.set_viewport(&landscape);
        host.settle();

        // Rotate Landscape -> Portrait: no auto-recenter, then explicit Locate restores Portrait's free-area centre.
        host.set_viewport(&portrait);
        host.settle();
        {
            let map = unsafe { &*host.map }.lock();
            assert!(
                (map.scene().camera().rig().shift_y - landscape_shift_y).abs() < 0.5,
                "{mode} reverse rotation alone must keep shift_y={landscape_shift_y}, got {}",
                map.scene().camera().rig().shift_y
            );
        }
        host.ok("map.fly_to", json!({ "east": east, "north": north, "span_m": 60.0 }));
        let (frame, _) = host.settle();
        assert!(
            (frame.position.y_pt - portrait_centre_y).abs() < 0.5,
            "{mode} portrait Locate after return rotation: dot y={} vs {portrait_centre_y}",
            frame.position.y_pt
        );

        // User pan/zoom persists across padding changes until explicit Locate recentres.
        unsafe { knz_map_gesture(host.map, 200.0, 400.0, 45.0, -30.0, 1.2, 0.0, 0.0) };
        let (panned, _) = host.settle();
        let portrait_tall = KnzViewport { pad_bottom_pt: 420.0, ..portrait };
        host.set_viewport(&portrait_tall);
        let (held, _) = host.settle();
        assert!(
            (held.position.x_pt - panned.position.x_pt).abs() < 0.1 && (held.position.y_pt - panned.position.y_pt).abs() < 0.1,
            "{mode} panned view must stay put on padding change"
        );
        host.set_viewport(&portrait);
        let (restored, _) = host.settle();
        assert!(
            (restored.position.x_pt - panned.position.x_pt).abs() < 0.1 && (restored.position.y_pt - panned.position.y_pt).abs() < 0.1,
            "{mode} panned view must stay put on padding restore"
        );
        host.ok("map.fly_to", json!({ "east": east, "north": north, "span_m": 60.0 }));
        let (relocated, _) = host.settle();
        assert!(
            (relocated.position.y_pt - portrait_centre_y).abs() < 0.5,
            "{mode} Locate after pan+padding: dot y={} vs {portrait_centre_y}",
            relocated.position.y_pt
        );
    }
}

#[test]
fn unpositioned_fly_to_keeps_existing_shift_after_viewport_change() {
    let portrait = KnzViewport { pad_top_pt: 114.3, pad_bottom_pt: 236.2, ..viewport(1080, 2400, 2.625) };
    let landscape = KnzViewport { pad_top_pt: 92.2, pad_bottom_pt: 188.2, ..viewport(2400, 1080, 2.625) };
    let host = Host::open_without_viewport();
    host.set_viewport(&portrait);
    host.ok("map.fly_to", json!({ "east": 0.0, "north": 0.0, "span_m": 60.0 }));
    host.settle();
    let stale_shift = {
        let map = unsafe { &*host.map }.lock();
        (map.scene().camera().rig().shift_x, map.scene().camera().rig().shift_y)
    };
    host.set_viewport(&landscape);
    host.settle();

    for payload in [json!({ "span_m": 80.0 }), json!({ "azimuth_rad": 0.5 }), json!({ "tilt_rad": 0.4 }), json!({})] {
        host.ok("map.fly_to", payload.clone());
        let map = unsafe { &*host.map }.lock();
        let goal = map.scene().camera().goal();
        assert_eq!((goal.shift_x, goal.shift_y), stale_shift, "unpositioned fly_to {payload} must not alter shift");
    }
}

#[test]
fn positioned_fly_to_after_gesture_during_heading_up_follow_drops_lead_and_recentres() {
    let (host, start) = trip_under_way("oblique_3d");
    // User pans slightly: releases centre while heading-up lead was active.
    unsafe { knz_map_gesture(host.map, 195.0, 400.0, 20.0, 0.0, 1.0, 0.0, 0.0) };
    host.settle();
    // Viewport padding also changes while uncentred.
    let next_bottom = 260.0;
    host.set_viewport(&padded(0.0, 0.0, next_bottom));
    host.settle();
    // Explicit jump to a place drops lead and centres on the current free area.
    host.ok("map.fly_to", json!({ "east": start.0 + 5.0, "north": start.1 }));
    let map = unsafe { &*host.map }.lock();
    assert_eq!(map.scene().camera().follow_lead(), 0.0);
    let expected_shift_y = -next_bottom * 0.5;
    assert!((map.scene().camera().goal().shift_y - expected_shift_y).abs() < 0.5, "shift_y {} vs {expected_shift_y}", map.scene().camera().goal().shift_y);
}

#[test]
fn positioned_fly_to_with_duration_ms_honours_duration_when_only_shift_changes() {
    let portrait = KnzViewport { pad_top_pt: 114.3, pad_bottom_pt: 236.2, ..viewport(1080, 2400, 2.625) };
    let landscape = KnzViewport { pad_top_pt: 92.2, pad_bottom_pt: 188.2, ..viewport(2400, 1080, 2.625) };
    let host = Host::open_without_viewport();
    host.set_viewport(&portrait);
    host.ok("map.fly_to", json!({ "east": 0.0, "north": 0.0, "span_m": 60.0 }));
    host.settle();
    let old_shift_y = unsafe { &*host.map }.lock().scene().camera().rig().shift_y;

    // Rotate so only shift_y will change when flying to the exact same (east, north, span_m).
    host.set_viewport(&landscape);
    host.settle();
    host.ok("map.fly_to", json!({ "east": 0.0, "north": 0.0, "span_m": 60.0, "duration_ms": 1600.0 }));
    // After 0.7 s (> default 0.65 s), a 1.6 s move must still be in progress.
    for _ in 0..42 {
        host.frame(1.0 / 60.0);
    }
    let mid_shift_y = unsafe { &*host.map }.lock().scene().camera().rig().shift_y;
    let target_shift_y = (landscape.pad_top_pt - landscape.pad_bottom_pt) * 0.5;
    assert!(
        (mid_shift_y - old_shift_y).abs() > 1.0 && (mid_shift_y - target_shift_y).abs() > 0.5,
        "1.6 s shift-only fly_to should still be easing at 0.7 s: old={old_shift_y}, mid={mid_shift_y}, target={target_shift_y}"
    );
    host.settle();
    let final_shift_y = unsafe { &*host.map }.lock().scene().camera().rig().shift_y;
    assert!((final_shift_y - target_shift_y).abs() < 0.1, "final={final_shift_y} vs {target_shift_y}");

    // A true no-op with duration_ms must not leak that duration into a later move.
    host.ok("map.fly_to", json!({ "east": 0.0, "north": 0.0, "span_m": 60.0, "duration_ms": 2000.0 }));
    host.ok("map.fly_to", json!({ "east": 15.0, "north": 0.0, "span_m": 60.0 }));
    for _ in 0..45 {
        host.frame(1.0 / 60.0);
    }
    let x = unsafe { &*host.map }.lock().scene().camera().rig().x;
    assert!((x - 15.0).abs() < 0.1, "stale 2.0 s override must not leak past a no-op fly_to: x={x}");
}
