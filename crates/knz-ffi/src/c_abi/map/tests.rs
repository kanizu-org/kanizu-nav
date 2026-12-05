//! Drives `knz_map_*` as a host would — raw pointers, caller-owned buffers —
//! on a synthetic station and without a GPU: a map with no surface does
//! everything but draw.

use std::collections::HashMap;
use std::ffi::CString;
use std::mem::{offset_of, size_of};
use std::ptr;
use std::sync::mpsc;
use std::time::Duration;

use knz_scene::testkit::{nodes, synthetic_station, StationOptions};
use serde_json::{json, Value};

use super::super::tests::{empty, take};
use super::super::{
    knz_package_free, knz_package_generation, knz_package_open_bytes, knz_session_call, knz_session_free, knz_session_new, knz_session_stage_package,
    KNZ_ERROR, KNZ_OK, KNZ_VERIFY_FULL,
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

    assert_eq!(size_of::<KnzFrameOut>(), 72);
    assert_eq!((offset_of!(KnzFrameOut, pacing), offset_of!(KnzFrameOut, surface_status), offset_of!(KnzFrameOut, visible_labels)), (4, 7, 8));
    assert_eq!((offset_of!(KnzFrameOut, labels_total), offset_of!(KnzFrameOut, package_generation), offset_of!(KnzFrameOut, position)), (12, 16, 32));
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
        // The host still gets its labels, to draw over a placeholder.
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
    assert_eq!(gate.flags, 0);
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

    assert_eq!(host.ok("map.set_cutaway", json!({ "mode": "ghost" }))["cutaway"], "ghost");
    assert_eq!(host.ok("map.set_explode", json!({ "factor": 2.5 }))["explode"].as_f64().map(|v| v >= 1.0), Some(true));
    assert_eq!(host.ok("map.frame_route", Value::Null)["framed"], false, "there is no route to frame");

    // With reduced motion nothing eases: one frame and the map is at rest.
    assert_eq!(host.ok("map.set_reduced_motion", json!({ "reduced": true }))["reduced_motion"], true);
    host.ok("map.set_mode", json!({ "mode": "plan_2d" }));
    let (frame, _) = host.frame(1.0 / 60.0);
    assert_eq!((frame.view_mode, frame.pacing), (KNZ_VIEW_PLAN_2D, KNZ_PACING_IDLE));

    assert_eq!(host.err("map.set_floor", json!({ "level_id": "level-9f" })), "unknown_level");
    assert_eq!(host.err("map.set_floor", json!({ "floor": 99 })), "unknown_level");
    assert_eq!(host.err("map.set_floor", json!({})), "invalid_request");
    assert_eq!(host.err("map.set_mode", json!({ "mode": "isometric" })), "invalid_request");
    assert_eq!(host.err("map.set_mode", json!({ "mode": "plan_2d", "extra": 1 })), "invalid_request");
    assert_eq!(host.err("map.pick", json!({ "x_pt": "left" })), "invalid_request");
    assert_eq!(host.err("map.teleport", json!({})), "unknown_method");
    assert_eq!(host.err("route.plan", json!({})), "unknown_method", "session methods stay on the session");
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
    assert!(position.accuracy_m > 0.0 && position.accuracy_radius_pt > 0.0);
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
    assert!(std::sync::Arc::ptr_eq(&assets(first), &assets(second)), "the second map reuses the first one's meshes");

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
