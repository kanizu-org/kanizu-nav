//! The records a frame reports, in their C layout: `KnzFrameOut` and the
//! `KnzLabelAnchor` array. The C ABI writes them to the caller's memory
//! (`include/knz_ffi.h`); the web surface writes them to a buffer in wasm
//! memory that JavaScript reads through a `DataView`. Both little-endian on
//! every target Sta.Navi ships to.

use std::mem::size_of;

use knz_position::Tier;
use knz_render::FrameStatus;
use knz_scene::labels::MarkerClass;
use knz_scene::ViewMode;

use super::{Frame, FrameLabel};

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

/// [`KnzFrameOut::load_stage`]: Stage 0 active storey 2D plan ready, zero GLBs read.
pub const KNZ_LOAD_STAGE_0_2D_ACTIVE: u8 = 0;
/// Stage 1: remaining 2D floor plans scanning/uploading.
pub const KNZ_LOAD_STAGE_1_2D_PLANS: u8 = 1;
/// Stage 2: priority-queued 3D floor GLBs decoding/uploading.
pub const KNZ_LOAD_STAGE_2_3D_MESHES: u8 = 2;
/// Stage 3: all 2D plans and 3D floors resident.
pub const KNZ_LOAD_STAGE_3_COMPLETE: u8 = 3;

/// [`KnzFrameOut::pip_flags`] (ABI 5): PiP enabled with an active vertical transition.
pub const KNZ_PIP_ACTIVE: u32 = 1 << 0;
/// All required storeys and circulation meshes are GPU-resident for live 3D PiP.
pub const KNZ_PIP_READY: u32 = 1 << 1;
/// Active PiP transition is an elevator.
pub const KNZ_PIP_ELEVATOR: u32 = 1 << 2;
/// Offscreen PiP Pass 1 was skipped this frame and the cached resolve texture was reused.
pub const KNZ_PIP_CACHED_HIT: u32 = 1 << 3;
/// [`KnzFrameOut::pip_transition_index`] when no transition is active.
pub const KNZ_PIP_NONE: u32 = u32::MAX;

/// [`KnzLabelAnchor::flags`]: the POI last selected by `map.pick` or `map.focus_poi`.
pub const KNZ_LABEL_SELECTED: u8 = 1 << 0;
/// A storey's name tag rather than a POI.
pub const KNZ_LABEL_FLOOR_TAG: u8 = 1 << 1;
/// One of the host's markers (`map.set_markers`), not a catalog label:
/// `label_id` is the marker's id and `tier` its class (`KNZ_MARKER_*`).
pub const KNZ_LABEL_MARKER: u8 = 1 << 2;

/// 4-level degradation cascade packed into flags bits 3-4.
pub const KNZ_LABEL_DEGRADE_MASK: u8 = 0x03 << 3;
pub const KNZ_LABEL_DEGRADE_SHIFT: u32 = 3;
pub const KNZ_LABEL_DEGRADE_FULL: u8 = 0 << 3;
pub const KNZ_LABEL_DEGRADE_NAME: u8 = 1 << 3;
pub const KNZ_LABEL_DEGRADE_ICON: u8 = 2 << 3;
pub const KNZ_LABEL_DEGRADE_DOT: u8 = 3 << 3;

/// Smooth fade-out when a label leaves the viewport or zoom band.
pub const KNZ_LABEL_LEAVING: u8 = 1 << 5;
/// Floor-tag ring on 3D floor tags touched by the active route.
pub const KNZ_LABEL_ROUTE_FLOOR: u8 = 1 << 6;

/// 4 sticky sides packed into `tier` bits 6-7 (lower bits hold tier 0-2
/// or marker class 0-4).
pub const KNZ_LABEL_SIDE_MASK: u8 = 0xC0;
pub const KNZ_LABEL_SIDE_SHIFT: u32 = 6;
pub const KNZ_LABEL_SIDE_RIGHT: u8 = 0 << 6;
pub const KNZ_LABEL_SIDE_LEFT: u8 = 1 << 6;
pub const KNZ_LABEL_SIDE_TOP: u8 = 2 << 6;
pub const KNZ_LABEL_SIDE_BOTTOM: u8 = 3 << 6;

/// [`KnzLabelAnchor::tier`] of a [`KNZ_LABEL_MARKER`] record: the marker's
/// class, as `knz_scene::labels::MarkerClass` numbers it.
pub const KNZ_MARKER_DESIGNATED_POINT: u8 = MarkerClass::DesignatedPoint as u8;
pub const KNZ_MARKER_TRANSITION_NEXT: u8 = MarkerClass::TransitionNext as u8;
pub const KNZ_MARKER_TRANSITION_BACK: u8 = MarkerClass::TransitionBack as u8;
pub const KNZ_MARKER_RESULT_PIN: u8 = MarkerClass::ResultPin as u8;
pub const KNZ_MARKER_SAVED_SPOT: u8 = MarkerClass::SavedSpot as u8;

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
/// The position estimate is stale or degraded (age exceeded or low-confidence blackout): draw muted.
pub const KNZ_POSITION_STALE: u8 = 1 << 5;
/// [`KnzPositionAnchor::floor`] when the position's storey has no mesh.
pub const KNZ_FLOOR_NONE: u8 = 0xff;

/// One label to draw this frame. Exactly 20 bytes.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KnzLabelAnchor {
    /// 20, written by the library.
    pub struct_size: u16,
    /// `0` landmark, `1` facility, `2` tenant, `3`-`4` building name; a marker's class (`KNZ_MARKER_*`).
    pub tier: u8,
    /// `KNZ_LABEL_*` bits.
    pub flags: u8,
    /// Index into the `map.labels_catalog` array; a marker's own id.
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

/// What one frame did and found: `knz_map_render_frame`, `KnzMap.renderFrame`.
/// Exactly 96 bytes (ABI 5).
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
    /// `KNZ_LOAD_STAGE_*` (ABI 4).
    pub load_stage: u8,
    /// `1` when `active_floor`'s 3D mesh is resident on GPU, else `0` (ABI 4).
    pub active_floor_3d: u8,
    /// Count of storeys with 3D meshes resident on GPU (ABI 4).
    pub ready_floors_count: u8,
    /// Total storeys in the station (ABI 4).
    pub total_floors_count: u8,
    /// Bit `i` set when floor `i` (`i < 32`) has 3D geometry resident on GPU (ABI 4).
    pub floors_3d_mask: u32,
    /// Bit `i` set when floor `i` (`i < 32`) has its 2D plan resident on GPU (ABI 4).
    pub floors_plan_mask: u32,
    /// `0.0..=1.0` progressive 3D load ease for `active_floor` (ABI 4).
    pub load_i: f32,
    /// `KNZ_PIP_*` live 3D cutaway PiP flags (ABI 5).
    pub pip_flags: u32,
    /// Active PiP transition index into `GuidedRoute::transitions`, or [`KNZ_PIP_NONE`] (ABI 5).
    pub pip_transition_index: u32,
}

const _: () = {
    assert!(size_of::<KnzLabelAnchor>() == 20);
    assert!(size_of::<KnzPositionAnchor>() == 40);
    assert!(size_of::<KnzFrameOut>() == 96);
};

impl KnzLabelAnchor {
    pub fn new(label: &FrameLabel) -> Self {
        let bit = |on: bool, flag: u8| if on { flag } else { 0 };
        let flags = bit(label.selected, KNZ_LABEL_SELECTED)
            | bit(label.floor_tag, KNZ_LABEL_FLOOR_TAG)
            | bit(label.marker, KNZ_LABEL_MARKER)
            | ((label.degrade & 0x03) << KNZ_LABEL_DEGRADE_SHIFT)
            | bit(label.leaving, KNZ_LABEL_LEAVING)
            | bit(label.route_floor, KNZ_LABEL_ROUTE_FLOOR);
        let tier = (label.tier & 0x3F) | ((label.side & 0x03) << KNZ_LABEL_SIDE_SHIFT);
        Self { struct_size: size_of::<Self>() as u16, tier, flags, label_id: label.label_id, x_pt: label.x_pt, y_pt: label.y_pt, depth: label.depth }
    }
}

impl KnzFrameOut {
    pub const ZERO: Self = Self {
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
        load_stage: 0,
        active_floor_3d: 0,
        ready_floors_count: 0,
        total_floors_count: 0,
        floors_3d_mask: 0,
        floors_plan_mask: 0,
        load_i: 0.0,
        pip_flags: 0,
        pip_transition_index: KNZ_PIP_NONE,
    };

    pub fn new(frame: &Frame, visible_labels: u32, labels_total: u32) -> Self {
        let narrow = |v: usize| u8::try_from(v).unwrap_or(u8::MAX);
        let pip_bit = |on: bool, flag: u32| if on { flag } else { 0 };
        let pip_flags = pip_bit(frame.pip_active, KNZ_PIP_ACTIVE)
            | pip_bit(frame.pip_ready, KNZ_PIP_READY)
            | pip_bit(frame.pip_elevator, KNZ_PIP_ELEVATOR)
            | pip_bit(frame.pip_cached_hit, KNZ_PIP_CACHED_HIT);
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
                FrameStatus::Skipped | FrameStatus::Unchanged => KNZ_SURFACE_SKIPPED,
                FrameStatus::SurfaceLost => KNZ_SURFACE_LOST,
            },
            visible_labels,
            labels_total,
            package_generation: frame.fence.package_generation,
            overlay_revision: frame.fence.overlay_revision,
            load_stage: frame.load_stage as u8,
            active_floor_3d: u8::from(frame.active_floor_3d),
            ready_floors_count: narrow(frame.ready_floors_count),
            total_floors_count: narrow(frame.total_floors_count),
            floors_3d_mask: frame.floors_3d_mask,
            floors_plan_mask: frame.floors_plan_mask,
            load_i: frame.load_i,
            pip_flags,
            pip_transition_index: frame.pip_transition_index,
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
                    | bit(a.on_screen, KNZ_POSITION_ON_SCREEN)
                    | bit(p.stale, KNZ_POSITION_STALE),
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
