//! Live 2.5D/3D Cutaway Picture-in-Picture (PiP) planner (`PR-F19`).
//!
//! Builds directly on [`crate::transition::TransitionPlan`] to produce a
//! zero-allocation-per-frame [`PipFrame`] containing:
//!
//! - Exact physical offscreen target size clamped to [`PIP_MAX_WIDTH_PX`] × [`PIP_MAX_HEIGHT_PX`];
//! - Narrow-FOV (`28°`) cutaway [`CameraSnapshot`];
//! - Camera-side upper-slab cutback half-space (`cut_plane`, `cut_origin`) for `fs_lit_pip`,
//!   keeping stair/escalator treads, landings, and route ribbon `>= 85%` unobstructed;
//! - Separate 3D cutaway draw lists (`opaque`, `opaque_cutback`, `glass`), dedicated 3D
//!   `RibbonMesh` (never sharing GPU buffers with the main pass), and traveller beacon;
//! - Deterministic [`PipCacheKey`] (quantized to `0.25 m` walk steps / `4 Hz` updates) so
//!   static PiP frames skip Pass 1 and reuse the cached resolve texture, capped at `30 Hz`
//!   with frozen chevrons.

use crate::camera::CameraSnapshot;
use crate::math::{vec3, Vec3};
use crate::scene::{DrawItem, HaloFrame, RouteFrame};
use crate::transition::{InsetCamera, TransitionPlan};

/// Maximum physical width of the offscreen PiP resolve texture (caps VRAM).
pub const PIP_MAX_WIDTH_PX: u32 = 640;
/// Maximum physical height of the offscreen PiP resolve texture (caps VRAM).
pub const PIP_MAX_HEIGHT_PX: u32 = 480;
/// Minimum physical side length of an active offscreen PiP target.
pub const PIP_MIN_SIDE_PX: u32 = 32;
/// Default rounded corner radius in logical points.
pub const PIP_DEFAULT_CORNER_RADIUS_PT: f32 = 14.0;
/// Default approach lookahead distance (metres) when auto-selecting an active transition.
pub const PIP_LOOKAHEAD_M: f64 = 18.0;
/// Walked-distance quantization step for [`PipCacheKey`] (`0.25 m` / `~4 Hz` walking).
pub const PIP_PROGRESS_STEP_M: f32 = 0.25;
/// Maximum offscreen PiP redraw rate in Hz (1/30 s minimum interval between dirty Pass 1 renders).
pub const PIP_MAX_FPS: f32 = 30.0;
/// Minimum elapsed seconds between consecutive Pass 1 offscreen PiP redraws.
pub const PIP_MIN_REDRAW_INTERVAL_S: f32 = 1.0 / PIP_MAX_FPS;
/// Default horizontal cutback clearance behind the connector centreline, in metres.
pub const PIP_CUTBACK_CLEARANCE_M: f32 = 1.05;
/// Height above `lower_y_m` where camera-side cutback begins: keeps the full lower
/// concourse slab solid while slicing camera-side lower walls, intermediate slabs,
/// and upper-floor overhang cleanly out of the sightline.
pub const PIP_CUTBACK_LOWER_BASE_M: f32 = 0.25;
/// Architectural section-cut highlight band width along the cutback edge, metres.
pub const PIP_CUTBACK_EDGE_M: f32 = 0.08;
/// World-space radius of the traveller position beacon inside the 3D PiP.
pub const PIP_BEACON_RADIUS_M: f32 = 0.65;

/// Host-supplied configuration for the live 3D cutaway PiP (`map.set_pip`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PipConfig {
    pub enabled: bool,
    /// Logical viewport rect `[x0, y0, x1, y1]` in points (top-left origin).
    pub rect_pt: [f32; 4],
    /// Corner radius of the rounded PiP frame in logical points.
    pub corner_radius_pt: f32,
    /// True when the shell is showing the expanded (`260×200 pt`) PiP preset.
    pub expanded: bool,
    /// Optional explicit index into `GuidedRoute::transitions`; when `None`,
    /// the planner tracks the active or approaching vertical transition.
    pub transition_index: Option<usize>,
}

impl Default for PipConfig {
    fn default() -> Self {
        Self { enabled: false, rect_pt: [0.0; 4], corner_radius_pt: PIP_DEFAULT_CORNER_RADIUS_PT, expanded: false, transition_index: None }
    }
}

impl PipConfig {
    /// True when the config requests a visible PiP with a finite, positive-area rect.
    pub fn is_valid_active(&self) -> bool {
        self.enabled
            && self.rect_pt.iter().all(|v| v.is_finite())
            && self.corner_radius_pt.is_finite()
            && self.corner_radius_pt >= 0.0
            && self.rect_pt[2] > self.rect_pt[0] + 1.0
            && self.rect_pt[3] > self.rect_pt[1] + 1.0
    }

    /// Physical offscreen render target dimensions `[width_px, height_px]` for `scale_factor`,
    /// clamped to `[PIP_MIN_SIDE_PX..=PIP_MAX_WIDTH_PX]` × `[PIP_MIN_SIDE_PX..=PIP_MAX_HEIGHT_PX]`.
    pub fn target_px(&self, scale_factor: f32) -> [u32; 2] {
        let scale = if scale_factor.is_finite() && scale_factor > 0.05 { scale_factor } else { 1.0 };
        let w_pt = (self.rect_pt[2] - self.rect_pt[0]).max(1.0);
        let h_pt = (self.rect_pt[3] - self.rect_pt[1]).max(1.0);
        let raw_w = (w_pt * scale).round().max(PIP_MIN_SIDE_PX as f32);
        let raw_h = (h_pt * scale).round().max(PIP_MIN_SIDE_PX as f32);
        // Preserve aspect ratio if either axis exceeds the VRAM clamp.
        let down = (PIP_MAX_WIDTH_PX as f32 / raw_w).min(PIP_MAX_HEIGHT_PX as f32 / raw_h).min(1.0);
        let w = ((raw_w * down).round() as u32).clamp(PIP_MIN_SIDE_PX, PIP_MAX_WIDTH_PX);
        let h = ((raw_h * down).round() as u32).clamp(PIP_MIN_SIDE_PX, PIP_MAX_HEIGHT_PX);
        [w, h]
    }
}

/// Deterministic FNV-1a 64-bit hash of a connector's `asset_id` so [`PipCacheKey`] stays `Copy`.
pub fn hash_asset_id(asset_id: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &b in asset_id.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Quantizes walked distance to [`PIP_PROGRESS_STEP_M`] (`0.25 m`) buckets.
pub fn quantize_progress_m(progress_m: f32) -> i32 {
    if !progress_m.is_finite() || progress_m < 0.0 {
        return -1;
    }
    (progress_m / PIP_PROGRESS_STEP_M).round() as i32
}

/// Cache key governing whether the offscreen 3D cutaway Pass 1 needs re-rendering.
///
/// Copyable and allocation-free: static frames match bit-for-bit and skip Pass 1,
/// reusing the cached resolve texture for Pass 2's rounded-rect composite quad.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct PipCacheKey {
    pub width_px: u32,
    pub height_px: u32,
    pub transition_index: u32,
    pub asset_hash: u64,
    pub active_floor: u32,
    /// Walked progress quantized to `0.25 m` steps (`-1` when none).
    pub progress_q25: i32,
    /// Theme scheme (`0` = light .. `100` = dark).
    pub scheme_q: u8,
    /// Resident 3D floor bitmask (`Scene::ready_3d_floors_mask`).
    pub floors_3d_mask: u32,
    pub circulation_3d_ready: bool,
    /// Quantized cutaway camera pose (`target` in mm, bearing/pitch in 0.1°, radius in cm).
    pub cam_target_mm: [i32; 3],
    pub cam_bearing_d10: i32,
    pub cam_pitch_d10: i32,
    pub cam_radius_cm: i32,
}

impl PipCacheKey {
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        target_px: [u32; 2],
        plan: &TransitionPlan,
        active_floor: usize,
        progress_m: f32,
        dark_remap: f32,
        floors_3d_mask: u32,
        circulation_3d_ready: bool,
    ) -> Self {
        let cam = &plan.camera;
        Self {
            width_px: target_px[0],
            height_px: target_px[1],
            transition_index: plan.key.transition_index as u32,
            asset_hash: hash_asset_id(&plan.key.asset_id),
            active_floor: active_floor as u32,
            progress_q25: quantize_progress_m(progress_m),
            scheme_q: (dark_remap.clamp(0.0, 1.0) * 100.0).round() as u8,
            floors_3d_mask,
            circulation_3d_ready,
            cam_target_mm: [(cam.target.x * 1000.0).round() as i32, (cam.target.y * 1000.0).round() as i32, (cam.target.z * 1000.0).round() as i32],
            cam_bearing_d10: (cam.view_bearing_deg * 10.0).round() as i32,
            cam_pitch_d10: (cam.pitch_deg * 10.0).round() as i32,
            cam_radius_cm: (cam.fit_radius_m * 100.0).round() as i32,
        }
    }
}

/// Computes the camera-side upper-slab cutback half-space `(cut_plane, cut_origin)` for `fs_lit_pip`.
///
/// - `cut_plane = [nx, 0.0, nz, cut_y_min]`, where `[nx, nz]` is the horizontal unit vector
///   pointing from the connector toward the cutaway camera eye, and `cut_y_min` is the world
///   elevation above which camera-side floor slab / wall fragments are discarded.
/// - `cut_origin = [ox, oy, oz, edge_width_m]`, positioned behind the connector's landings along
///   `-n` by [`PIP_CUTBACK_CLEARANCE_M`] so overhanging upper slabs and camera-side walls never
///   occlude the connector's lower landing, treads, or route ribbon while keeping the far-side
///   upper landing intact.
pub fn compute_cutback_plane(plan: &TransitionPlan) -> ([f32; 4], [f32; 4]) {
    let [nx, nz] = plan.camera.camera_side_xz();
    let dot_xz = |p: Vec3| p.x * nx + p.z * nz;
    let s_entry = dot_xz(plan.anchors.entry);
    let s_exit = dot_xz(plan.anchors.exit);
    let s_target = dot_xz(plan.camera.target);
    let s_back = s_entry.min(s_exit).min(s_target) - PIP_CUTBACK_CLEARANCE_M;
    let shift = s_back - s_target;
    let origin = vec3(plan.camera.target.x + nx * shift, plan.anchors.upper_y_m, plan.camera.target.z + nz * shift);
    let cut_y_min = plan.anchors.lower_y_m + PIP_CUTBACK_LOWER_BASE_M;
    ([nx, 0.0, nz, cut_y_min], [origin.x, origin.y, origin.z, PIP_CUTBACK_EDGE_M])
}

/// CPU mirror of `fs_lit_pip`'s cutback discard predicate (used by analytical visibility tests).
pub fn is_cutback_discarded(world_pos: Vec3, cut_plane: [f32; 4], cut_origin: [f32; 4]) -> bool {
    if cut_plane[3] > 1.0e5 {
        return false;
    }
    if world_pos.y < cut_plane[3] {
        return false;
    }
    let dx = world_pos.x - cut_origin[0];
    let dz = world_pos.z - cut_origin[2];
    dx * cut_plane[0] + dz * cut_plane[2] > 0.0
}

/// Evaluates whether a sightline from `camera`'s eye (for `aspect`) to `point` on the route
/// ribbon is occluded by a horizontal slab at `slab_y` (spanning `slab_min_xz..=slab_max_xz`)
/// after applying `fs_lit_pip`'s cutback `(cut_plane, cut_origin)`.
#[allow(clippy::too_many_arguments)]
pub fn is_occluded_by_upper_slab(
    camera: &InsetCamera,
    aspect: f32,
    point: Vec3,
    slab_y: f32,
    slab_min_xz: [f32; 2],
    slab_max_xz: [f32; 2],
    cut_plane: [f32; 4],
    cut_origin: [f32; 4],
) -> bool {
    let eye = camera.eye_for_aspect(aspect);
    if point.y >= slab_y - 1e-3 || eye.y <= slab_y + 1e-3 {
        return false;
    }
    let denom = eye.y - point.y;
    if denom.abs() < 1e-5 {
        return false;
    }
    let t = (slab_y - point.y) / denom;
    if !(0.0..1.0).contains(&t) {
        return false;
    }
    let hit = point + (eye - point) * t;
    let in_slab = hit.x >= slab_min_xz[0] && hit.x <= slab_max_xz[0] && hit.z >= slab_min_xz[1] && hit.z <= slab_max_xz[1];
    if !in_slab {
        return false;
    }
    !is_cutback_discarded(hit, cut_plane, cut_origin)
}

/// Everything the offscreen 3D cutaway PiP pass and Pass 2 SDF composite quad need.
///
/// Embedded directly in [`crate::scene::FrameSnapshot`] so every `Vec` retains its
/// capacity across frames (zero steady-state heap allocations).
#[derive(Debug, Clone, PartialEq)]
pub struct PipFrame {
    /// True when the host enabled the PiP and an active/planned transition exists.
    pub active: bool,
    /// True when every required storey and circulation mesh is GPU-resident for live 3D rendering.
    /// When `false`, the backend skips Pass 1 and Pass 2 composite so the shell shows its fallback card.
    pub ready: bool,
    /// True when the active transition is an elevator.
    pub is_elevator: bool,
    /// Index into `GuidedRoute::transitions` (`u32::MAX` when inactive).
    pub transition_index: u32,
    /// Logical viewport rect `[x0, y0, x1, y1]` in points.
    pub rect_pt: [f32; 4],
    /// Physical offscreen render target size `[width_px, height_px]` (clamped `<= 640×480`).
    pub target_px: [u32; 2],
    /// Rounded corner radius in logical points.
    pub corner_radius_pt: f32,
    /// Main viewport size in logical points (for SDF quad NDC mapping).
    pub viewport_pt: [f32; 2],
    /// Cache key for Pass 1 redraw skipping & 30 Hz rate cap.
    pub cache_key: PipCacheKey,
    /// Seconds since the scene was created, advancing on every `tick` (reduced motion
    /// included, unlike `FrameSnapshot::time_s`): the clock the PiP redraw cap reads.
    pub clock_s: f32,
    /// Minimum elapsed seconds between consecutive Pass 1 offscreen PiP redraws
    /// (30 Hz Nominal, 15 Hz Fair, 10 Hz Serious; infinity when frozen at Critical).
    pub min_redraw_interval_s: f32,
    /// True at Critical thermal tier: freeze PiP to its static preview snapshot after
    /// the active transition's first Pass 1 render.
    pub frozen: bool,
    /// Narrow-FOV cutaway camera snapshot for Pass 1.
    pub camera: CameraSnapshot,
    /// Camera-side cutback plane `[nx, 0.0, nz, cut_y_min]` for `fs_lit_pip`.
    pub cut_plane: [f32; 4],
    /// Camera-side cutback origin `[ox, oy, oz, edge_width_m]` for `fs_lit_pip`.
    pub cut_origin: [f32; 4],
    /// Opaque geometry drawn without cutback (circulation: stairs, escalators, ramps, elevator cabs).
    pub opaque: Vec<DrawItem>,
    /// Opaque storey slabs/walls drawn with `fs_lit_pip` camera-side cutback.
    pub opaque_cutback: Vec<DrawItem>,
    /// Glass geometry (elevator hoistways) drawn in Pass 1.
    pub glass: Vec<DrawItem>,
    /// Dedicated 3D cutaway route ribbon (uploaded to `route_pip`, separate from `route_main`).
    pub route: Option<RouteFrame>,
    /// Traveller beacon drawn inside Pass 1 at the current 3D position on the connector.
    pub halo: Option<HaloFrame>,
}

impl Default for PipFrame {
    fn default() -> Self {
        Self {
            active: false,
            ready: false,
            is_elevator: false,
            transition_index: u32::MAX,
            rect_pt: [0.0; 4],
            target_px: [0, 0],
            corner_radius_pt: PIP_DEFAULT_CORNER_RADIUS_PT,
            viewport_pt: [1.0, 1.0],
            cache_key: PipCacheKey::default(),
            clock_s: 0.0,
            min_redraw_interval_s: PIP_MIN_REDRAW_INTERVAL_S,
            frozen: false,
            camera: CameraSnapshot::default(),
            cut_plane: [0.0, 0.0, 0.0, 1.0e6],
            cut_origin: [0.0; 4],
            opaque: Vec::new(),
            opaque_cutback: Vec::new(),
            glass: Vec::new(),
            route: None,
            halo: None,
        }
    }
}

impl PipFrame {
    /// Clears per-frame state while preserving draw-list capacities (0 heap allocations).
    pub fn reset_inactive(&mut self) {
        self.active = false;
        self.ready = false;
        self.is_elevator = false;
        self.transition_index = u32::MAX;
        self.opaque.clear();
        self.opaque_cutback.clear();
        self.glass.clear();
        self.route = None;
        self.halo = None;
    }

    pub fn draw_item_count(&self) -> usize {
        self.opaque.len() + self.opaque_cutback.len() + self.glass.len()
    }
}
