//! Label anchors.
//!
//! ADR-02: Rust never shapes text. It answers *where* a label goes and
//! *whether it survives decluttering*; the platform (CoreText, Compose, the
//! DOM) draws the glyphs at the returned point. Anchors are projected through
//! the frame's camera, restricted to floors that are on show, gated by a
//! zoom-dependent tier, and thinned with a screen-space collision pass in
//! priority order.
//!
//! A label on a storey that is on show can still be out of sight: in the
//! three-quarter view the opaque slab of the storey above covers most of it.
//! Each floor therefore carries a [`SlabMask`] — its opaque geometry seen in
//! plan, as a bitmap with the atria and stair wells left open — and a POI
//! anchor whose sight line to the viewer crosses a solid cell of a shown
//! storey above it is reported as [`occluded`](LabelAnchor::occluded) instead
//! of floating over a slab that hides its subject. Cut-away and ghosted
//! storeys never occlude: cutting the building open is how those labels come
//! back. Floor tags are exempt; they are the handles of the stack itself,
//! so where two would overlap the upper one moves clear of the lower one
//! instead of being hidden (see `stack_floor_tags`). A tag held back while it
//! crosses another is only ever held while the view turns, tilts or zooms:
//! the per-frame pass remembers the last frame, so a still view, or one that
//! only slides, settles every tag, and a held tag stays held through jitter
//! at the edge of its crossing band.
//!
//! A host also hands the pass a few [`Marker`]s of its own — a dropped pin,
//! the next and previous floor-change bubbles of a route, a result pin — at
//! most [`MAX_MARKERS`] of them. They take the same road as a label (camera,
//! storeys on show, slabs above, the chrome and the floating controls) and
//! claim their room before any label does, so a marker is never hidden by a
//! name and a name under a marker gives way.

use std::collections::{HashMap, HashSet};

use knz_core::package::poi::PoiIdx;
use knz_core::search::category::PoiCategory;

use crate::camera::CameraSnapshot;
use crate::math::{Aabb, Vec3};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LabelKind {
    Poi(PoiIdx),
    /// The name tag of a floor slab (index into the scene's floors).
    Floor(usize),
}

/// Something that can carry a label.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabelSource {
    pub kind: LabelKind,
    /// World position in real metres (before floor explosion).
    pub position: Vec3,
    /// Index of the floor it belongs to.
    pub floor: usize,
    /// `0` = always shown, `1` = when zoomed in, `2` = only close up.
    pub tier: u8,
    /// Higher wins a collision within a tier.
    pub priority: f32,
}

/// Landmarks first, facilities next, tenants last.
pub fn tier_of(category: PoiCategory) -> u8 {
    use PoiCategory as C;
    match category {
        C::Exit | C::Gate | C::Platform | C::Elevator | C::Information => 0,
        C::Restroom
        | C::Ticketing
        | C::Escalator
        | C::Stairs
        | C::Locker
        | C::Atm
        | C::Bus
        | C::Taxi
        | C::FirstAid
        | C::Aed
        | C::NursingRoom
        | C::WaitingRoom => 1,
        C::Food | C::Shop | C::Room | C::Walkway | C::Other => 2,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabelOptions {
    /// Collision box the platform reserves per label, in logical points, centred on the anchor.
    pub box_pt: [f32; 2],
    /// Tier 1 appears below this many metres per logical point.
    pub tier1_max_mpp: f32,
    /// Tier 2 appears below this many metres per logical point.
    pub tier2_max_mpp: f32,
    /// Lift of the anchor above its floor, metres.
    pub lift_m: f32,
    /// The one POI label left on show when its box reaches under the chrome
    /// at the top or the bottom of the view (the viewport's padding there):
    /// the selected one. Every other one is left out.
    pub pinned: Option<LabelKind>,
    /// Box a [`Marker`] reserves, in logical points: it stands on the
    /// marker's anchor, centred across it, as a pin or a bubble is drawn.
    pub marker_box_pt: [f32; 2],
    /// The landmarks active navigation leans on (see [`PinnedSet`]).
    pub nav_pinned: PinnedSet,
    /// 4-band zoom thresholds (m/pt) for degradation: Full → Name → Icon → Dot.
    pub degrade_bands_mpp: [f32; 3],
    /// Deadband hysteresis factor (±fraction of each threshold).
    pub degrade_hysteresis: f32,
    /// Milliseconds a label must have stable clearance before promoting.
    pub degrade_dwell_ms: f32,
}

impl Default for LabelOptions {
    fn default() -> Self {
        Self {
            box_pt: [112.0, 26.0],
            tier1_max_mpp: 0.45,
            tier2_max_mpp: 0.2,
            lift_m: 1.2,
            pinned: None,
            marker_box_pt: [64.0, 36.0],
            nav_pinned: PinnedSet::EMPTY,
            degrade_bands_mpp: [0.60, 0.24, 0.10],
            degrade_hysteresis: 0.10,
            degrade_dwell_ms: 180.0,
        }
    }
}

/// How many POI labels active navigation may pin.
pub const MAX_PINNED: usize = 8;

/// The POIs active navigation leans on — the landmark the banner names, the
/// connector of the next floor change, the destination, the landmarks at the
/// next decision point — at most [`MAX_PINNED`], most important first.
///
/// A pinned POI's label is shown at any zoom (its tier does not hold it back),
/// claims its room before every other label, and stays while a result set
/// quiets the rest. It still takes part in the collision pass: pinning orders
/// the labels, it never adds a slot. `Copy` and fixed-size, so the options a
/// frame declutters with never allocate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PinnedSet {
    ids: [PoiIdx; MAX_PINNED],
    len: u8,
}

impl PinnedSet {
    pub const EMPTY: Self = Self { ids: [0; MAX_PINNED], len: 0 };

    /// The first [`MAX_PINNED`] distinct POIs of `pois`, in order.
    pub fn from_pois(pois: impl IntoIterator<Item = PoiIdx>) -> Self {
        let mut set = Self::EMPTY;
        for poi in pois {
            set.push(poi);
        }
        set
    }

    /// Adds `poi` at the end; false when it is already pinned or the set is full.
    pub fn push(&mut self, poi: PoiIdx) -> bool {
        if self.contains(poi) || self.len as usize >= MAX_PINNED {
            return false;
        }
        self.ids[self.len as usize] = poi;
        self.len += 1;
        true
    }

    pub fn as_slice(&self) -> &[PoiIdx] {
        &self.ids[..self.len as usize]
    }

    pub fn len(&self) -> usize {
        self.len as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn contains(&self, poi: PoiIdx) -> bool {
        self.as_slice().contains(&poi)
    }

    /// Where `kind` stands in the set, most important first; `None` when it is not pinned.
    pub fn rank(&self, kind: LabelKind) -> Option<usize> {
        match kind {
            LabelKind::Poi(poi) => self.as_slice().iter().position(|&p| p == poi),
            LabelKind::Floor(_) => None,
        }
    }
}

/// The most markers a host may hand over at once; more are refused, so the
/// records a frame reports stay bounded.
pub const MAX_MARKERS: usize = 64;

/// Maximum number of 3D floor tag anchors emitted per frame (Arena 6).
pub const MAX_3D_FLOOR_TAGS: usize = 6;

/// Number of perimeter support points in a compact [`SlabHull`].
pub const SLAB_HULL_POINTS: usize = 8;

/// Eight unit directions (45° steps) used to extract the compact 8-point
/// octagonal convex hull of a floor slab in world `(x, z)`.
const HULL_DIRS: [[f32; 2]; SLAB_HULL_POINTS] = [
    [1.0, 0.0],
    [std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2],
    [0.0, 1.0],
    [-std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2],
    [-1.0, 0.0],
    [-std::f32::consts::FRAC_1_SQRT_2, -std::f32::consts::FRAC_1_SQRT_2],
    [0.0, -1.0],
    [std::f32::consts::FRAC_1_SQRT_2, -std::f32::consts::FRAC_1_SQRT_2],
];

/// Compact 8-point convex/oriented perimeter hull of a storey's slab in world
/// `(x, z)`, used to compute zoom-sliding 3D floor tag anchors with zero
/// per-frame heap allocations (Arena 6).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SlabHull {
    points: [[f32; 2]; SLAB_HULL_POINTS],
    valid: bool,
}

impl SlabHull {
    pub const EMPTY: Self = Self { points: [[0.0; 2]; SLAB_HULL_POINTS], valid: false };

    /// Extracts the 8 extremal support points along [`HULL_DIRS`] from an
    /// iterator of world `(x, z)` coordinates.
    pub fn from_points_xz(points_xz: impl IntoIterator<Item = [f32; 2]>) -> Self {
        let mut best = [f32::NEG_INFINITY; SLAB_HULL_POINTS];
        let mut pts = [[0.0f32; 2]; SLAB_HULL_POINTS];
        let mut any = false;
        for [x, z] in points_xz {
            if !(x.is_finite() && z.is_finite()) {
                continue;
            }
            any = true;
            for (k, &[dx, dz]) in HULL_DIRS.iter().enumerate() {
                let d = x * dx + z * dz;
                if d > best[k] {
                    best[k] = d;
                    pts[k] = [x, z];
                }
            }
        }
        Self { points: pts, valid: any }
    }

    /// Builds an 8-point perimeter hull from an axis-aligned bounding box.
    pub fn from_aabb(bounds: &Aabb) -> Self {
        if bounds.is_empty() {
            return Self::EMPTY;
        }
        let (x0, x1) = (bounds.min.x, bounds.max.x);
        let (z0, z1) = (bounds.min.z, bounds.max.z);
        let (mx, mz) = ((x0 + x1) * 0.5, (z0 + z1) * 0.5);
        Self { points: [[x1, mz], [x1, z1], [mx, z1], [x0, z1], [x0, mz], [x0, z0], [mx, z0], [x1, z0]], valid: true }
    }

    pub fn is_valid(&self) -> bool {
        self.valid
    }

    pub fn points(&self) -> &[[f32; 2]; SLAB_HULL_POINTS] {
        &self.points
    }

    /// Computes the zoom-sliding screen anchor `(x_pt, y_pt, depth)` of this
    /// floor slab at exploded height `y_world`, clipping the 8-point hull
    /// polygon against `camera.free_area()` using stack buffers only (zero
    /// heap allocations). When `preferred` (the slab's projected anchor corner)
    /// is already inside `free_area`, returns it directly; when zoomed or panned
    /// so `preferred` leaves `free_area`, slides continuously along the closest
    /// visible edge of the clipped 8-point hull.
    pub fn screen_anchor(&self, y_world: f32, preferred: crate::camera::Projected, camera: &CameraSnapshot) -> Option<(f32, f32, f32)> {
        if !self.valid || !y_world.is_finite() {
            return None;
        }
        let [fx0, fy0, fx1, fy1] = camera.free_area();
        if preferred.in_depth_range
            && preferred.x.is_finite()
            && preferred.y.is_finite()
            && preferred.depth.is_finite()
            && preferred.x >= fx0
            && preferred.x <= fx1
            && preferred.y >= fy0
            && preferred.y <= fy1
        {
            return Some((preferred.x, preferred.y, preferred.depth));
        }

        // Transform the 8 hull vertices into homogeneous clip space and run a
        // stack-only 4D Sutherland-Hodgman clip against the near/far planes
        // before perspective divide so zoomed-in views over large station slabs
        // never drop edges whose endpoints lie behind the camera.
        let mut clip_a = [[0.0f32; 4]; 12];
        let mut clip_b = [[0.0f32; 4]; 12];
        let mut clip_len = 0usize;
        for &[x, z] in &self.points {
            let c = camera.view_proj.project(Vec3 { x, y: y_world, z });
            if c.iter().all(|v| v.is_finite()) {
                clip_a[clip_len] = c;
                clip_len += 1;
            }
        }
        if clip_len == 0 {
            return None;
        }
        let clip_4d = |src: &[[f32; 4]], src_len: usize, dst: &mut [[f32; 4]; 12], eval: &dyn Fn(&[f32; 4]) -> f32| -> usize {
            if src_len == 0 {
                return 0;
            }
            let mut out = 0usize;
            let mut prev = src[src_len - 1];
            let mut prev_d = eval(&prev);
            for &cur in &src[..src_len] {
                let cur_d = eval(&cur);
                if (cur_d >= 0.0) != (prev_d >= 0.0) {
                    let denom = prev_d - cur_d;
                    let t = if denom.abs() > 1e-12 { (prev_d / denom).clamp(0.0, 1.0) } else { 0.0 };
                    if out < dst.len() {
                        dst[out] = [
                            prev[0] + (cur[0] - prev[0]) * t,
                            prev[1] + (cur[1] - prev[1]) * t,
                            prev[2] + (cur[2] - prev[2]) * t,
                            prev[3] + (cur[3] - prev[3]) * t,
                        ];
                        out += 1;
                    }
                }
                if cur_d >= 0.0 && out < dst.len() {
                    dst[out] = cur;
                    out += 1;
                }
                prev = cur;
                prev_d = cur_d;
            }
            out
        };
        clip_len = clip_4d(&clip_a, clip_len, &mut clip_b, &|v| v[2]);
        clip_len = clip_4d(&clip_b, clip_len, &mut clip_a, &|v| v[3] - 1e-4);
        clip_len = clip_4d(&clip_a, clip_len, &mut clip_b, &|v| v[3] - v[2]);
        if clip_len == 0 {
            return None;
        }

        let mut buf_a = [[0.0f32; 3]; 16];
        let mut buf_b = [[0.0f32; 3]; 16];
        let mut len = 0usize;
        for c in &clip_b[..clip_len] {
            if c[3] <= 1e-6 {
                continue;
            }
            let inv = 1.0 / c[3];
            let x = (c[0] * inv * 0.5 + 0.5) * camera.viewport[0];
            let y = (0.5 - c[1] * inv * 0.5) * camera.viewport[1];
            let depth = (c[2] * inv).clamp(0.0, 1.0);
            if x.is_finite() && y.is_finite() && depth.is_finite() && (len == 0 || (buf_a[len - 1][0] - x).hypot(buf_a[len - 1][1] - y) > 0.25) {
                buf_a[len] = [x, y, depth];
                len += 1;
            }
        }
        if len > 1 && (buf_a[len - 1][0] - buf_a[0][0]).hypot(buf_a[len - 1][1] - buf_a[0][1]) <= 0.25 {
            len -= 1;
        }
        if len == 0 {
            return None;
        }
        let pad_x = 12.0f32.min((fx1 - fx0) * 0.45).max(0.0);
        let pad_y = 14.0f32.min((fy1 - fy0) * 0.45).max(0.0);
        let (rx0, ry0, rx1, ry1) = (fx0 + pad_x, fy0 + pad_y, fx1 - pad_x, fy1 - pad_y);

        if len == 1 {
            let p = buf_a[0];
            return (p[0] >= rx0 && p[0] <= rx1 && p[1] >= ry0 && p[1] <= ry1).then_some((p[0], p[1], p[2]));
        }

        // Clip projected polygon against the 4 half-planes of the inset free area.
        let clip_edge = |src: &[[f32; 3]], src_len: usize, dst: &mut [[f32; 3]; 16], axis: usize, limit: f32, keep_ge: bool| -> usize {
            if src_len == 0 {
                return 0;
            }
            let inside = |v: &[f32; 3]| if keep_ge { v[axis] >= limit } else { v[axis] <= limit };
            let mut out = 0usize;
            let mut prev = src[src_len - 1];
            let mut prev_in = inside(&prev);
            for &cur in &src[..src_len] {
                let cur_in = inside(&cur);
                if cur_in != prev_in {
                    let denom = cur[axis] - prev[axis];
                    let t = if denom.abs() > 1e-6 { ((limit - prev[axis]) / denom).clamp(0.0, 1.0) } else { 0.0 };
                    if out < dst.len() {
                        dst[out] = [prev[0] + (cur[0] - prev[0]) * t, prev[1] + (cur[1] - prev[1]) * t, prev[2] + (cur[2] - prev[2]) * t];
                        out += 1;
                    }
                }
                if cur_in && out < dst.len() {
                    dst[out] = cur;
                    out += 1;
                }
                prev = cur;
                prev_in = cur_in;
            }
            out
        };

        len = clip_edge(&buf_a, len, &mut buf_b, 0, rx0, true);
        len = clip_edge(&buf_b, len, &mut buf_a, 0, rx1, false);
        len = clip_edge(&buf_a, len, &mut buf_b, 1, ry0, true);
        len = clip_edge(&buf_b, len, &mut buf_a, 1, ry1, false);
        if len == 0 {
            return None;
        }
        if len == 1 {
            return Some((buf_a[0][0], buf_a[0][1], buf_a[0][2]));
        }

        // Project `target` onto the boundary of the clipped convex slab polygon `buf_a[0..len]`.
        let target = if preferred.in_depth_range && preferred.x.is_finite() && preferred.y.is_finite() { [preferred.x, preferred.y] } else { [rx0, ry1] };
        let mut best = buf_a[0];
        let mut best_dist = f32::INFINITY;
        for i in 0..len {
            let a = buf_a[i];
            let b = buf_a[(i + 1) % len];
            let dx = b[0] - a[0];
            let dy = b[1] - a[1];
            let l2 = dx * dx + dy * dy;
            let t = if l2 > 1e-6 { (((target[0] - a[0]) * dx + (target[1] - a[1]) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
            let cx = a[0] + dx * t;
            let cy = a[1] + dy * t;
            let dist = (cx - target[0]).hypot(cy - target[1]);
            if dist < best_dist {
                best_dist = dist;
                best = [cx, cy, a[2] + (b[2] - a[2]) * t];
            }
        }
        Some((best[0], best[1], best[2]))
    }
}

/// Maximum visible result pins emitted per frame from a [`ResultSet`], keeping
/// dense result sets (500+ POIs) bounded within the marker channel cap.
pub const MAX_RESULT_PINS: usize = MAX_MARKERS;

/// Collision box reserved for a result pin, in logical points (standing on its anchor).
const RESULT_PIN_BOX_PT: [f32; 2] = [32.0, 32.0];

/// Active search or category result set projected as [`MarkerClass::ResultPin`]
/// markers while non-matching regular POI labels go quiet.
#[derive(Debug, Clone, Default)]
pub struct ResultSet {
    /// Resolved result pins in rank order (highest priority first).
    /// Each marker's `id` is the POI's catalog `label_id` (`SceneAssets::labels` index).
    pins: Vec<Marker>,
    /// Sorted catalog `label_id`s belonging to this result set, for O(log N) membership checks.
    label_ids: Vec<u32>,
}

impl ResultSet {
    /// Resolves an ordered slice of POIs against the scene's label sources,
    /// deduplicating while preserving rank order. POIs with no label source
    /// (hidden or on a storey with no mesh) are skipped.
    pub fn from_pois(sources: &[LabelSource], pois: &[PoiIdx]) -> Self {
        if pois.is_empty() {
            return Self::default();
        }
        let mut by_poi: HashMap<PoiIdx, (u32, &LabelSource)> = HashMap::with_capacity(sources.len());
        for (idx, source) in sources.iter().enumerate() {
            if let LabelKind::Poi(poi) = source.kind {
                by_poi.entry(poi).or_insert((idx as u32, source));
            }
        }
        let mut seen: HashSet<PoiIdx> = HashSet::with_capacity(pois.len());
        let mut resolved: Vec<(u32, &LabelSource)> = Vec::with_capacity(pois.len());
        for &poi in pois {
            if seen.insert(poi) {
                if let Some(&entry) = by_poi.get(&poi) {
                    resolved.push(entry);
                }
            }
        }
        let total = resolved.len().max(1) as f32;
        let base = MarkerClass::ResultPin.default_priority();
        let mut label_ids = Vec::with_capacity(resolved.len());
        let pins = resolved
            .into_iter()
            .enumerate()
            .map(|(rank, (label_id, source))| {
                label_ids.push(label_id);
                Marker {
                    id: label_id,
                    class: MarkerClass::ResultPin,
                    floor: source.floor,
                    position: source.position,
                    priority: base + (total - rank as f32) / total,
                }
            })
            .collect();
        label_ids.sort_unstable();
        Self { pins, label_ids }
    }

    pub fn is_empty(&self) -> bool {
        self.pins.is_empty()
    }

    pub fn len(&self) -> usize {
        self.pins.len()
    }

    pub fn pins(&self) -> &[Marker] {
        &self.pins
    }

    /// True when `label_id` belongs to this active result set.
    pub fn contains_label(&self, label_id: u32) -> bool {
        self.label_ids.binary_search(&label_id).is_ok()
    }
}

/// Finds the nearest visible [`MarkerClass::ResultPin`] belonging to `result_set`
/// within `hit_radius_pt` of `(px, py)` (checking both anchor tip and pin face centre).
pub fn result_pin_under(
    px: f32,
    py: f32,
    hit_radius_pt: f32,
    markers: &[VisibleMarker],
    result_set: &ResultSet,
    sources: &[LabelSource],
) -> Option<(LabelSource, PoiIdx)> {
    if result_set.is_empty() {
        return None;
    }
    let reach = hit_radius_pt * hit_radius_pt;
    let half_h = RESULT_PIN_BOX_PT[1] * 0.5;
    let (_, source, poi) = markers
        .iter()
        .filter(|m| m.class == MarkerClass::ResultPin && result_set.contains_label(m.id))
        .filter_map(|m| {
            let source = *sources.get(m.id as usize)?;
            let LabelKind::Poi(poi) = source.kind else { return None };
            let d_anchor = (m.x - px).powi(2) + (m.y - py).powi(2);
            let d_head = (m.x - px).powi(2) + (m.y - half_h - py).powi(2);
            let d2 = d_anchor.min(d_head);
            (d2 <= reach).then_some((d2, source, poi))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))?;
    Some((source, poi))
}

/// What a host-drawn [`Marker`] stands for. The discriminants are the
/// ABI's `KNZ_MARKER_*` values and never change; new classes take new ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum MarkerClass {
    /// A spot the traveller picked on the floor: a pin.
    DesignatedPoint = 0,
    /// Where the route leaves the storey on show for the next one: a bubble.
    TransitionNext = 1,
    /// Where the route arrived on the storey on show from the previous one: a bubble.
    TransitionBack = 2,
    /// A search or category result.
    ResultPin = 3,
    /// A place the traveller saved.
    SavedSpot = 4,
}

impl MarkerClass {
    pub const ALL: [Self; 5] = [Self::DesignatedPoint, Self::TransitionNext, Self::TransitionBack, Self::ResultPin, Self::SavedSpot];

    /// The class's name in JSON.
    pub fn name(self) -> &'static str {
        match self {
            Self::DesignatedPoint => "designated_point",
            Self::TransitionNext => "transition_next",
            Self::TransitionBack => "transition_back",
            Self::ResultPin => "result_pin",
            Self::SavedSpot => "saved_spot",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|class| class.name() == name)
    }

    /// Who wins where two markers meet, unless the host says otherwise: what
    /// the traveller just did, then the way on, then the rest.
    pub fn default_priority(self) -> f32 {
        match self {
            Self::DesignatedPoint => 100.0,
            Self::TransitionNext => 90.0,
            Self::TransitionBack => 80.0,
            Self::ResultPin => 50.0,
            Self::SavedSpot => 40.0,
        }
    }
}

/// A point the host draws itself, projected and decluttered with the labels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Marker {
    /// The host's own id, reported back with the marker's point.
    pub id: u32,
    pub class: MarkerClass,
    /// Index of the storey it stands on.
    pub floor: usize,
    /// World position in real metres, on its storey's slab, before floor explosion.
    pub position: Vec3,
    /// Higher wins where two markers meet; every marker wins over every label.
    pub priority: f32,
}

/// A marker on show this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VisibleMarker {
    pub id: u32,
    pub class: MarkerClass,
    /// Points from the left edge: the anchor the pin or bubble stands on.
    pub x: f32,
    /// Points from the top edge.
    pub y: f32,
    /// Normalised depth, for platform-side ordering.
    pub depth: f32,
}

/// A label's place on screen for one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabelAnchor {
    pub kind: LabelKind,
    /// Points from the left edge.
    pub x: f32,
    /// Points from the top edge.
    pub y: f32,
    /// Normalised depth, for platform-side ordering.
    pub depth: f32,
    pub tier: u8,
    /// Draw it: on a shown floor, on screen, tier allowed, not under a slab,
    /// and not out-prioritised.
    pub visible: bool,
    /// On a shown floor and on screen, but hidden under the opaque slab of a
    /// storey above. Never `visible`, and it reserves no space on screen.
    pub occluded: bool,
}

/// Where a storey's opaque geometry is solid, seen in plan: a bitmap over
/// its footprint, with atria, stair wells and light wells left open.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SlabMask {
    /// World `(x, z)` of the outer corner of cell `(0, 0)`.
    origin: [f32; 2],
    /// Cells per metre.
    scale: f32,
    cols: usize,
    rows: usize,
    bits: Vec<u64>,
}

impl SlabMask {
    /// The finest cell, in metres; large storeys get coarser ones.
    const MIN_CELL_M: f32 = 0.5;
    /// Upper bound on the cells of one mask (8 KiB of bits) …
    const MAX_CELLS: f32 = 65_536.0;
    /// … and on its cells along one side, so a sliver of a storey cannot ask for more.
    const MAX_SIDE: f32 = 4_096.0;

    /// An empty mask over the plan extent of `bounds`.
    pub fn new(bounds: &Aabb) -> Self {
        let extent = bounds.extent();
        if bounds.is_empty() || !(extent.x.is_finite() && extent.z.is_finite()) {
            return Self::default();
        }
        let cell = (extent.x * extent.z / Self::MAX_CELLS).sqrt().max(extent.x.max(extent.z) / Self::MAX_SIDE).max(Self::MIN_CELL_M);
        let (cols, rows) = ((extent.x / cell).ceil().max(1.0) as usize, (extent.z / cell).ceil().max(1.0) as usize);
        Self { origin: [bounds.min.x, bounds.min.z], scale: 1.0 / cell, cols, rows, bits: vec![0; (cols * rows).div_ceil(64)] }
    }

    /// Marks the cells whose centre lies under the triangle. Upright
    /// triangles (walls) cover nothing; the winding does not matter.
    pub fn add_triangle(&mut self, a: Vec3, b: Vec3, c: Vec3) {
        if self.bits.is_empty() {
            return;
        }
        // In cell units, with cell centres at integer coordinates.
        let cells = |p: Vec3| [(p.x - self.origin[0]) * self.scale - 0.5, (p.z - self.origin[1]) * self.scale - 0.5];
        let (a, b, c) = (cells(a), cells(b), cells(c));
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if area.is_nan() || area.abs() <= 1e-6 {
            return;
        }
        let span = |lo: f32, hi: f32, limit: usize| (lo.ceil().max(0.0) as usize, (hi.floor().min(limit as f32 - 1.0) + 1.0).max(0.0) as usize);
        let (c0, c1) = span(a[0].min(b[0]).min(c[0]), a[0].max(b[0]).max(c[0]), self.cols);
        let (r0, r1) = span(a[1].min(b[1]).min(c[1]), a[1].max(b[1]).max(c[1]), self.rows);
        // Edge functions, oriented so the inside is non-negative.
        let sign = area.signum();
        let edge = |p: [f32; 2], q: [f32; 2], x: f32, y: f32| ((q[0] - p[0]) * (y - p[1]) - (q[1] - p[1]) * (x - p[0])) * sign;
        for row in r0..r1 {
            for col in c0..c1 {
                let (x, y) = (col as f32, row as f32);
                if edge(a, b, x, y) >= 0.0 && edge(b, c, x, y) >= 0.0 && edge(c, a, x, y) >= 0.0 {
                    let cell = row * self.cols + col;
                    self.bits[cell / 64] |= 1 << (cell % 64);
                }
            }
        }
    }

    /// True when the storey is solid above (or below) world `(x, z)`.
    pub fn covers(&self, x: f32, z: f32) -> bool {
        let (col, row) = (((x - self.origin[0]) * self.scale).floor(), ((z - self.origin[1]) * self.scale).floor());
        if !(col >= 0.0 && row >= 0.0 && col < self.cols as f32 && row < self.rows as f32) {
            return false;
        }
        let cell = row as usize * self.cols + col as usize;
        self.bits[cell / 64] >> (cell % 64) & 1 == 1
    }

    /// Solid plan area, in square metres.
    pub fn area_m2(&self) -> f32 {
        let cells: u32 = self.bits.iter().map(|w| w.count_ones()).sum();
        if cells == 0 {
            return 0.0;
        }
        cells as f32 / (self.scale * self.scale)
    }
}

/// An opaque storey that can come between a label and the viewer.
#[derive(Debug, Clone, Copy)]
pub struct Occluder<'a> {
    pub mask: &'a SlabMask,
    /// World `y` of the slab in the exploded scene.
    pub y: f32,
}

/// A slab has to be this far above an anchor to hide it: the anchor's own
/// floor, and a kerb or a platform edge beside it, never do.
const OCCLUDER_CLEARANCE_M: f32 = 0.05;

/// True when the straight line from `anchor` to the viewer passes through a solid cell of a slab above it.
fn is_occluded(anchor: Vec3, viewer: Vec3, occluders: &[Occluder<'_>]) -> bool {
    let sight = viewer - anchor;
    occluders.iter().any(|slab| {
        let rise = slab.y - anchor.y;
        // Only slabs between the two: above the anchor, below the viewer.
        if rise <= OCCLUDER_CLEARANCE_M || sight.y <= rise {
            return false;
        }
        let t = rise / sight.y;
        slab.mask.covers(anchor.x + sight.x * t, anchor.z + sight.z * t)
    })
}

/// Uniform grid of accepted boxes for the collision pass.
#[derive(Debug, Clone, Default)]
struct Grid {
    cell: f32,
    cols: usize,
    rows: usize,
    cells: Vec<Vec<[f32; 4]>>,
}

impl Grid {
    /// Upper bound on the cells of the grid, as for [`SlabMask`]: a viewport
    /// of any size costs a bounded allocation, in coarser cells.
    const MAX_CELLS: usize = 65_536;

    /// Empties the grid and sizes it for `viewport`, keeping its allocations.
    /// A cell is as large as a label box, and larger where the viewport
    /// would otherwise need more than [`MAX_CELLS`](Self::MAX_CELLS) of them.
    fn reset(&mut self, viewport: [f32; 2], box_pt: [f32; 2]) {
        // A side that is not a positive finite number has nothing on it to keep apart.
        let side = |points: f32| if points.is_finite() { points.max(1.0) } else { 1.0 };
        let (width, height) = (side(viewport[0]), side(viewport[1]));
        let dims = |cell: f32| ((width / cell).ceil().max(1.0) as usize, (height / cell).ceil().max(1.0) as usize);
        let mut cell = box_pt[0].max(box_pt[1]).max(8.0).max((width * height / Self::MAX_CELLS as f32).sqrt());
        let (mut cols, mut rows) = dims(cell);
        // Rounding each side up can overshoot the bound the square root aimed at; doubling ends at one cell.
        while cols.saturating_mul(rows) > Self::MAX_CELLS {
            cell *= 2.0;
            (cols, rows) = dims(cell);
        }
        (self.cell, self.cols, self.rows) = (cell, cols, rows);
        self.cells.iter_mut().for_each(Vec::clear);
        self.cells.resize_with(cols * rows, Vec::new);
    }

    fn span(&self, lo: f32, hi: f32, limit: usize) -> (usize, usize) {
        let a = (lo / self.cell).floor().clamp(0.0, (limit - 1) as f32) as usize;
        let b = (hi / self.cell).floor().clamp(0.0, (limit - 1) as f32) as usize;
        (a, b)
    }

    /// Inserts `rect` (`[x0, y0, x1, y1]`) unless it overlaps an accepted box.
    fn try_insert(&mut self, rect: [f32; 4]) -> bool {
        let t = TOUCH_PT;
        let (c0, c1) = self.span(rect[0], rect[2], self.cols);
        let (r0, r1) = self.span(rect[1], rect[3], self.rows);
        for r in r0..=r1 {
            for c in c0..=c1 {
                if self.cells[r * self.cols + c].iter().any(|o| rect[0] < o[2] - t && rect[2] > o[0] + t && rect[1] < o[3] - t && rect[3] > o[1] + t) {
                    return false;
                }
            }
        }
        for r in r0..=r1 {
            for c in c0..=c1 {
                self.cells[r * self.cols + c].push(rect);
            }
        }
        true
    }
}

/// Buffers the label pass reuses from frame to frame.
#[derive(Debug, Clone, Default)]
pub struct LabelScratch {
    /// `(source, x, y, depth)` of every label that takes part in the collision pass.
    candidates: Vec<(usize, f32, f32, f32)>,
    /// Indices into `candidates` of the floor tags, lowest storey first.
    tags: Vec<usize>,
    /// Parallel to `candidates`: a floor tag held back while it changes sides in the stack.
    held: Vec<bool>,
    grid: Grid,
    /// The last frame's floor tags, `(source, x, y)` before stacking: a frame
    /// that places them all where they were is a still view.
    last_tags: Vec<(usize, f32, f32)>,
    /// The sources of the floor tags held back in the last frame.
    was_held: Vec<usize>,
    /// The last frame's bearing, tilt, span, lens, focus height and size: a
    /// frame that keeps them all only slides the view.
    last_view: Option<[f32; 7]>,
    sides: Sides,
    /// The sources of the POI labels this frame keeps under the chrome,
    /// ascending, and the last frame's.
    under_chrome: Vec<usize>,
    was_under_chrome: Vec<usize>,
    /// The sources of the labels this frame keeps under a control floating
    /// over the view, ascending, and the last frame's.
    under_controls: Vec<usize>,
    was_under_controls: Vec<usize>,
    /// Indices of the markers in the order they claim room.
    marker_order: Vec<usize>,
    /// The markers on show in the last frame, in the order they claimed room.
    /// Host markers occupy `0..result_pins_start`; result-set pins occupy `result_pins_start..`.
    markers: Vec<VisibleMarker>,
    result_pins_start: usize,
}

impl LabelScratch {
    /// The markers the last pass put on show, the highest priority first.
    pub fn visible_markers(&self) -> &[VisibleMarker] {
        &self.markers
    }

    /// Start index of result-set pins inside [`Self::visible_markers`].
    pub fn result_pins_start(&self) -> usize {
        self.result_pins_start.min(self.markers.len())
    }

    /// Only the pins emitted from the active [`ResultSet`], excluding host-set markers.
    pub fn visible_result_pins(&self) -> &[VisibleMarker] {
        &self.markers[self.result_pins_start()..]
    }
}

/// 4-level label degradation cascade.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum DegradeLevel {
    Full = 0,
    Name = 1,
    Icon = 2,
    Dot = 3,
}

/// A label that survived decluttering this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VisibleLabel {
    /// Index of its [`LabelSource`].
    pub source: u32,
    /// Points from the left edge.
    pub x: f32,
    /// Points from the top edge.
    pub y: f32,
    /// Normalised depth, for platform-side ordering.
    pub depth: f32,
    pub tier: u8,
    /// 4-level degradation for this label.
    pub degrade: DegradeLevel,
}

/// Computes the degradation level for the current zoom.
fn degrade_for_zoom(camera: &CameraSnapshot, options: &LabelOptions) -> DegradeLevel {
    let mpp = camera.metres_per_point();
    let [b0, b1, b2] = options.degrade_bands_mpp;
    if mpp > b0 {
        DegradeLevel::Dot
    } else if mpp > b1 {
        DegradeLevel::Icon
    } else if mpp > b2 {
        DegradeLevel::Name
    } else {
        DegradeLevel::Full
    }
}

fn max_tier(camera: &CameraSnapshot, options: &LabelOptions) -> u8 {
    let mpp = camera.metres_per_point();
    if mpp <= options.tier2_max_mpp {
        2
    } else if mpp <= options.tier1_max_mpp {
        1
    } else {
        0
    }
}

/// Where one source lands, when its floor is on show.
struct Placed {
    x: f32,
    y: f32,
    depth: f32,
    /// Takes part in the collision pass.
    candidate: bool,
    occluded: bool,
    /// A POI label whose box reaches under the chrome: it keeps its room in
    /// the collision pass, but is not drawn.
    under_chrome: bool,
}

/// How far, in points, a POI label kept under the chrome in the last frame
/// must get clear of it to be drawn again: a view jittering at the edge, or
/// a label on it, must not flash it on and off.
const CHROME_HYSTERESIS_PT: f32 = 4.0;

#[allow(clippy::too_many_arguments)]
fn place(
    source: &LabelSource,
    camera: &CameraSnapshot,
    floor_state: &impl Fn(usize) -> Option<f32>,
    floor_hull: &impl Fn(usize) -> Option<SlabHull>,
    occluders: &[Occluder<'_>],
    options: &LabelOptions,
    max_tier: u8,
    wanted: &impl Fn(&LabelSource) -> bool,
    was_under_chrome: bool,
) -> Option<Placed> {
    let y_offset = floor_state(source.floor)?;
    let [w, h] = camera.viewport;
    let world = source.position + Vec3 { x: 0.0, y: y_offset + options.lift_m, z: 0.0 };
    let p = camera.project(world);
    let (px, py, pdepth, in_depth_range, hull_used) = if let LabelKind::Floor(f) = source.kind {
        if let Some(hull) = floor_hull(f).filter(SlabHull::is_valid) {
            match hull.screen_anchor(world.y, p, camera) {
                Some((ax, ay, ad)) => (ax, ay, ad, true, true),
                None => (p.x, p.y, p.depth, false, true),
            }
        } else {
            (p.x, p.y, p.depth, p.in_depth_range, false)
        }
    } else {
        (p.x, p.y, p.depth, p.in_depth_range, false)
    };
    let mut placed = Placed { x: px, y: py, depth: pdepth, candidate: false, occluded: false, under_chrome: false };
    // A floor tag under the chrome is out of reach, so it must not push the tags above it either.
    let [x0, y0, x1, y1] = if matches!(source.kind, LabelKind::Floor(_)) { camera.free_area() } else { [0.0, 0.0, w, h] };
    // A POI label reaching under the search bar or the sheet, both as wide as the view, is not drawn,
    // but keeps its room: a neighbour does not pop in as it pops out. The side padding is not chrome
    // across the whole height (a floor rail is a short column), so labels beside it stay.
    let [_, top, _, bottom] = camera.free_area();
    let (half, slack) = (options.box_pt[1] * 0.5, if was_under_chrome { CHROME_HYSTERESIS_PT } else { 0.0 });
    placed.under_chrome = matches!(source.kind, LabelKind::Poi(_))
        && options.pinned != Some(source.kind)
        && ((top > 0.0 && py - half < top + slack) || (bottom < h && py + half > bottom - slack));
    let tier_ok = source.tier <= max_tier || options.nav_pinned.rank(source.kind).is_some();
    let in_bounds = hull_used || (px >= x0 && px <= x1 && py >= y0 && py <= y1);
    if wanted(source) && tier_ok && in_depth_range && in_bounds {
        // A floor tag names its storey from the slab's perimeter and stays up while the
        // storey is on show; a POI label is only worth drawing if its subject can be seen.
        // The viewer's end of the sight line is the anchor's point on the near plane,
        // which holds for the plan's parallel rays as for a perspective.
        let hideable = matches!(source.kind, LabelKind::Poi(_)) && !occluders.is_empty();
        placed.occluded = hideable && is_occluded(world, camera.screen_ray(px, py).origin, occluders);
        placed.candidate = !placed.occluded;
    }
    Some(placed)
}

/// Width, in points, of the box a label keeps clear of the controls floating
/// over the view: narrower than the collision box, about what a name is drawn
/// as (a dozen Latin letters, or six kanji, at 12 to 13 pt), so a name that
/// clears a floor rail is not left out for its collision box reaching under it.
pub const CONTROL_CLEARANCE_WIDTH_PT: f32 = 80.0;

/// A label at `(x, y)`, `height` tall, reaches under a control floating over
/// the view (see [`Obstacles`](crate::camera::Obstacles)), its box
/// [`CONTROL_CLEARANCE_WIDTH_PT`] wide and widened by `slack` on every side
/// for a label left out in the last frame, as at the edge of the chrome.
fn under_a_control(x: f32, y: f32, height: f32, camera: &CameraSnapshot, slack: f32) -> bool {
    let (hw, hh) = (CONTROL_CLEARANCE_WIDTH_PT * 0.5 + slack, height * 0.5 + slack);
    camera.obstacles.rects().iter().any(|o| x - hw < o[2] && x + hw > o[0] && y - hh < o[3] && y + hh > o[1])
}

/// `rect` (`[x0, y0, x1, y1]`) reaches under a control floating over the view.
fn rect_under_a_control(rect: [f32; 4], camera: &CameraSnapshot) -> bool {
    camera.obstacles.rects().iter().any(|o| rect[0] < o[2] && rect[2] > o[0] && rect[1] < o[3] && rect[3] > o[1])
}

/// Places the markers ahead of every label, highest priority first: one on
/// a storey on show, in the depth range, its box on screen and clear of the
/// chrome and of every floating control, not under the slab of a storey
/// above, and clear of the markers placed before it, is on show and keeps
/// its box from the labels. One that is not reserves nothing.
#[allow(clippy::too_many_arguments)]
fn claim_markers(
    markers: &[Marker],
    camera: &CameraSnapshot,
    floor_state: &impl Fn(usize) -> Option<f32>,
    occluders: &[Occluder<'_>],
    options: &LabelOptions,
    grid: &mut Grid,
    order: &mut Vec<usize>,
    out: &mut Vec<VisibleMarker>,
) {
    out.clear();
    order.clear();
    order.extend(0..markers.len().min(MAX_MARKERS));
    order.sort_by(|&a, &b| markers[b].priority.total_cmp(&markers[a].priority).then(markers[a].id.cmp(&markers[b].id)).then(a.cmp(&b)));
    let [w, _] = camera.viewport;
    let [_, top, _, bottom] = camera.free_area();
    let [bw, bh] = options.marker_box_pt;
    for &i in order.iter() {
        let marker = &markers[i];
        let Some(y_offset) = floor_state(marker.floor) else { continue };
        let world = marker.position + Vec3 { x: 0.0, y: y_offset, z: 0.0 };
        let p = camera.project(world);
        let rect = [p.x - bw * 0.5, p.y - bh, p.x + bw * 0.5, p.y];
        let on_screen = p.in_depth_range && p.x >= 0.0 && p.x <= w && rect[1] >= top && p.y <= bottom;
        if !on_screen || rect_under_a_control(rect, camera) {
            continue;
        }
        if !occluders.is_empty() && is_occluded(world, camera.screen_ray(p.x, p.y).origin, occluders) {
            continue;
        }
        if grid.try_insert(rect) {
            out.push(VisibleMarker { id: marker.id, class: marker.class, x: p.x, y: p.y, depth: p.depth });
        }
    }
}

/// Places up to [`MAX_RESULT_PINS`] pins from `result_set` after host markers.
/// Pins are pre-sorted in rank order at `set_result_set` time so this pass does
/// zero sorting and short-circuits once the visible cap is reached. If the
/// selected POI (`pinned`) is in the result set, it claims room first so it
/// stays visible when opening Place Detail. Returns the selected pin's catalog
/// index when it was placed.
#[allow(clippy::too_many_arguments)]
fn claim_result_pins(
    result_set: &ResultSet,
    sources: &[LabelSource],
    camera: &CameraSnapshot,
    floor_state: &impl Fn(usize) -> Option<f32>,
    occluders: &[Occluder<'_>],
    options: &LabelOptions,
    grid: &mut Grid,
    out: &mut Vec<VisibleMarker>,
) -> Option<u32> {
    if result_set.is_empty() {
        return None;
    }
    let [w, _] = camera.viewport;
    let [_, top, _, bottom] = camera.free_area();
    let [bw, bh] = RESULT_PIN_BOX_PT;
    let mut emitted = 0usize;
    let mut pinned_id: Option<u32> = None;

    let mut try_place = |marker: &Marker, is_pinned: bool| -> bool {
        let Some(y_offset) = floor_state(marker.floor) else { return false };
        let world = marker.position + Vec3 { x: 0.0, y: y_offset, z: 0.0 };
        let p = camera.project(world);
        let rect = [p.x - bw * 0.5, p.y - bh, p.x + bw * 0.5, p.y];
        let in_view = p.in_depth_range && p.x >= 0.0 && p.x <= w;
        let clear_of_ui = is_pinned || (rect[1] >= top && p.y <= bottom && !rect_under_a_control(rect, camera));
        if !in_view || !clear_of_ui {
            return false;
        }
        if !occluders.is_empty() && is_occluded(world, camera.screen_ray(p.x, p.y).origin, occluders) {
            return false;
        }
        if is_pinned {
            let _ = grid.try_insert(rect);
            out.push(VisibleMarker { id: marker.id, class: marker.class, x: p.x, y: p.y, depth: p.depth });
            true
        } else if grid.try_insert(rect) {
            out.push(VisibleMarker { id: marker.id, class: marker.class, x: p.x, y: p.y, depth: p.depth });
            true
        } else {
            false
        }
    };

    if let Some(pinned) = options.pinned {
        if let Some(pin) = result_set.pins().iter().find(|m| sources.get(m.id as usize).is_some_and(|s| s.kind == pinned)) {
            if try_place(pin, true) {
                pinned_id = Some(pin.id);
                emitted += 1;
            }
        }
    }

    for marker in result_set.pins() {
        if emitted >= MAX_RESULT_PINS {
            break;
        }
        if Some(marker.id) == pinned_id {
            continue;
        }
        if try_place(marker, false) {
            emitted += 1;
        }
    }
    pinned_id
}

/// Boxes that meet by less than this, in points, only touch: a floor tag
/// stacked one box above another lands there give or take a rounding.
const TOUCH_PT: f32 = 1e-3;

/// Which side of each tag it is crossing a crossing tag waits on, as
/// `(upper source, lower source, side)`: the last frame's, and this one's.
#[derive(Debug, Clone, Default)]
struct Sides {
    last: Vec<(usize, usize, f32)>,
    next: Vec<(usize, usize, f32)>,
}

/// Half the width of the band in which an upper storey's tag changes sides
/// of a lower one's it overlaps, in points.
const SWAP_HALF_BAND_PT: f32 = 4.0;
/// How far, in points, a tag held back in the last frame must get past the
/// edge of its crossing band to be shown again: a view jittering at the edge
/// must not flash it on and off.
const HOLD_HYSTERESIS_PT: f32 = 3.0;

/// Floor tags are the handles of the stack, so none may hide another: where
/// two overlap, the upper storey's tag moves clear of the lower one's. At a
/// whole-station zoom storeys stand closer on screen than a tag is tall, and
/// a hidden tag would be a storey out of reach.
///
/// Storeys are taken lowest first, and each upper tag moves, never a lower
/// one. Where it goes is a continuous function of where the two would sit,
/// so a small camera move never makes a tag jump:
/// - Only boxes that overlap vertically (`|dy| < h`) push at all.
/// - An upper tag level with the lower one, above it, or less than half a
///   box below it ends one box above it, as a stack reads. One further down
///   ends one box below it instead: the shorter way out.
/// - Between the two it changes sides within a band either side of half a
///   box: [`SWAP_HALF_BAND_PT`] each way where the boxes overlap sideways,
///   widening to half a box where they barely meet or only nearly meet, so
///   a tag on show there glides. A tag crossing over sideways-overlapping
///   ones waits on one side (the nearer when it enters the band) and is
///   `held` back until it is through, and so is every tag within reach of
///   it: it would jump to the other side. A tag held in the last frame stays
///   held until it is [`HOLD_HYSTERESIS_PT`] past the band.
/// - Pushed past one tag, a tag can land on another: it is lifted clear of
///   every tag below it, and held.
///
/// Held tags are not drawn while the view turns, tilts or zooms; a still
/// view, or one that only slides, draws them where they wait (see
/// [`project_visible_labels_where`]).
/// - Sideways the push is full while the boxes overlap and fades out over
///   one box height of clear space beside them.
fn stack_floor_tags(
    sources: &[LabelSource],
    candidates: &mut [(usize, f32, f32, f32)],
    tags: &mut Vec<usize>,
    held: &mut Vec<bool>,
    [w, h]: [f32; 2],
    was_held: &[usize],
    sides: &mut Sides,
) {
    held.clear();
    held.resize(candidates.len(), false);
    tags.clear();
    tags.extend((0..candidates.len()).filter(|&j| matches!(sources[candidates[j].0].kind, LabelKind::Floor(_))));
    // Ties keep source order, so the stack is the same from frame to frame.
    tags.sort_by_key(|&j| (sources[candidates[j].0].floor, candidates[j].0));
    sides.next.clear();
    let fade = h.max(1.0);
    let (wide, narrow) = (h * 0.5, SWAP_HALF_BAND_PT.min(h * 0.5));
    for (n, &j) in tags.iter().enumerate() {
        let margin = if was_held.contains(&candidates[j].0) { HOLD_HYSTERESIS_PT } else { 0.0 };
        for &k in &tags[..n] {
            let below = candidates[k];
            let above = &mut candidates[j];
            let (dx, dy) = ((above.1 - below.1).abs(), above.2 - below.2);
            let beside = ((w + fade - dx) / fade).clamp(0.0, 1.0);
            let overlap = ((w - dx) / fade).clamp(0.0, 1.0);
            let band = (wide + (narrow - wide) * overlap).max(f32::MIN_POSITIVE);
            let reach = dy.abs() < h + margin;
            // Within reach of a held tag: pushed by it now, or about to be.
            held[j] |= held[k] && reach && dx < w + fade + margin;
            // Crossing over it.
            held[j] |= reach && dx < w + margin && (dy - h * 0.5).abs() < band + margin;
            if dy.abs() >= h || beside == 0.0 {
                continue;
            }
            // -1: one box above the lower tag; +1: one box below it.
            let mut side = ((dy - h * 0.5) / band).clamp(-1.0, 1.0);
            if dx < w && side.abs() < 1.0 {
                // Crossing: it waits on one side, the one it waited on last frame or else the nearer,
                // so the stack around it is the one a still view settles on.
                let key = (above.0, below.0);
                side = sides.last.iter().find(|s| (s.0, s.1) == key).map_or(if side > 0.0 { 1.0 } else { -1.0 }, |s| s.2);
                sides.next.push((key.0, key.1, side));
            }
            above.2 += (below.2 + side * h - above.2) * beside;
        }
        // Pushed past one tag, it can land on another: lift it clear of every one below it. Each lift
        // moves it up past one of them for good, so this ends.
        let mut lifted = false;
        while let Some(&k) = tags[..n].iter().find(|&&k| {
            let (dx, dy) = ((candidates[j].1 - candidates[k].1).abs(), (candidates[j].2 - candidates[k].2).abs());
            dx < w - TOUCH_PT && dy < h - TOUCH_PT
        }) {
            candidates[j].2 = candidates[k].2 - h;
            lifted = true;
        }
        held[j] |= lifted;
    }
    std::mem::swap(&mut sides.last, &mut sides.next);
}

/// Caps 3D floor tag candidates to at most [`MAX_3D_FLOOR_TAGS`], keeping the
/// storeys closest to `active_floor` (zero heap allocations).
fn cap_floor_tags(sources: &[LabelSource], candidates: &mut Vec<(usize, f32, f32, f32)>, active_floor: usize) {
    let tag_count = candidates.iter().filter(|c| matches!(sources[c.0].kind, LabelKind::Floor(_))).count();
    if tag_count <= MAX_3D_FLOOR_TAGS {
        return;
    }
    // Keep the `MAX_3D_FLOOR_TAGS` floor tags with smallest `(abs_diff(active_floor), floor, source)`.
    let mut keep = [(usize::MAX, usize::MAX, usize::MAX); MAX_3D_FLOOR_TAGS];
    for c in candidates.iter() {
        let LabelKind::Floor(f) = sources[c.0].kind else { continue };
        let key = (f.abs_diff(active_floor), f, c.0);
        if key < keep[MAX_3D_FLOOR_TAGS - 1] {
            keep[MAX_3D_FLOOR_TAGS - 1] = key;
            // Insertion-sort back into place (6 elements).
            let mut k = MAX_3D_FLOOR_TAGS - 1;
            while k > 0 && keep[k] < keep[k - 1] {
                keep.swap(k, k - 1);
                k -= 1;
            }
        }
    }
    candidates.retain(|c| !matches!(sources[c.0].kind, LabelKind::Floor(_)) || keep.iter().any(|&(_, _, src)| src == c.0));
}

/// Drops the floor tags the stack holds back, and those it pushed out of the
/// area the padding leaves free: a tag above the top of the screen or under
/// the chrome cannot be drawn.
fn drop_floor_tags(sources: &[LabelSource], candidates: &mut Vec<(usize, f32, f32, f32)>, held: &[bool], box_h: f32, camera: &CameraSnapshot) {
    let [_, top, _, bottom] = camera.free_area();
    let half = box_h * 0.5;
    // `retain` visits in order, so `n` is each candidate's index.
    let mut n = 0;
    candidates.retain(|&(i, _, y, _)| {
        let keep = !matches!(sources[i].kind, LabelKind::Floor(_)) || (!held[n] && y - half >= top && y + half <= bottom);
        n += 1;
        keep
    });
}

/// Landmarks claim their space first; ties go to the authored priority, then to stable order.
fn claim_order(sources: &[LabelSource], options: &LabelOptions, a: usize, b: usize) -> std::cmp::Ordering {
    // Navigation's pinned landmarks claim their room first, in the order they were pinned.
    let pinned = |i: usize| options.nav_pinned.rank(sources[i].kind).unwrap_or(MAX_PINNED);
    pinned(a).cmp(&pinned(b)).then(sources[a].tier.cmp(&sources[b].tier)).then(sources[b].priority.total_cmp(&sources[a].priority)).then(a.cmp(&b))
}

/// Projects and declutters. `floor_state(floor)` returns `Some(y_offset)` —
/// the floor's world offset under the current explosion — when the floor is
/// on show, `None` when it is cut away or ghosted. `occluders` are the slabs
/// of the storeys on show; an anchor under one of them is marked
/// [`occluded`](LabelAnchor::occluded). The output is parallel to `sources`.
pub fn project_labels(
    sources: &[LabelSource],
    camera: &CameraSnapshot,
    floor_state: impl Fn(usize) -> Option<f32>,
    occluders: &[Occluder<'_>],
    options: &LabelOptions,
) -> Vec<LabelAnchor> {
    project_labels_where(sources, camera, floor_state, |_| None, 0, occluders, options, |_| true)
}

/// [`project_labels`] over the sources `wanted` accepts. A source it turns
/// down still gets its point, but is never `visible` and takes no part in the
/// collision pass, so it cannot push a wanted label off the screen.
#[allow(clippy::too_many_arguments)]
pub(crate) fn project_labels_where(
    sources: &[LabelSource],
    camera: &CameraSnapshot,
    floor_state: impl Fn(usize) -> Option<f32>,
    floor_hull: impl Fn(usize) -> Option<SlabHull>,
    active_floor: usize,
    occluders: &[Occluder<'_>],
    options: &LabelOptions,
    wanted: impl Fn(&LabelSource) -> bool,
) -> Vec<LabelAnchor> {
    let max_tier = max_tier(camera, options);
    let mut anchors: Vec<LabelAnchor> = Vec::with_capacity(sources.len());
    let (mut candidates, mut under_chrome) = (Vec::new(), Vec::new());
    for (i, source) in sources.iter().enumerate() {
        let mut anchor = LabelAnchor { kind: source.kind, x: 0.0, y: 0.0, depth: 1.0, tier: source.tier, visible: false, occluded: false };
        if let Some(placed) = place(source, camera, &floor_state, &floor_hull, occluders, options, max_tier, &wanted, false) {
            (anchor.x, anchor.y, anchor.depth, anchor.occluded) = (placed.x, placed.y, placed.depth, placed.occluded);
            if placed.candidate {
                candidates.push((i, placed.x, placed.y, placed.depth));
                if placed.under_chrome {
                    under_chrome.push(i);
                }
            }
        }
        anchors.push(anchor);
    }
    cap_floor_tags(sources, &mut candidates, active_floor);
    let mut held = Vec::new();
    // One frame on its own: as if the view were moving, with nothing held before.
    stack_floor_tags(sources, &mut candidates, &mut Vec::new(), &mut held, options.box_pt, &[], &mut Sides::default());
    // A tag held back or pushed off the free area keeps the point it was pushed to, and is not drawn.
    for &(i, _, y, _) in &candidates {
        anchors[i].y = y;
    }
    drop_floor_tags(sources, &mut candidates, &held, options.box_pt[1], camera);
    candidates.sort_by(|a, b| claim_order(sources, options, a.0, b.0));
    let mut grid = Grid::default();
    grid.reset(camera.viewport, options.box_pt);
    let (hw, hh) = (options.box_pt[0] * 0.5, options.box_pt[1] * 0.5);
    for (i, x, y, _) in candidates {
        // Under a floating control, a POI label or a floor tag keeps its room, as under the chrome, but is not drawn.
        let rect = [x - hw, y - hh, x + hw, y + hh];
        let covered = options.pinned != Some(sources[i].kind) && under_a_control(x, y, options.box_pt[1], camera, 0.0);
        anchors[i].visible = grid.try_insert(rect) && under_chrome.binary_search(&i).is_err() && !covered;
    }
    anchors
}

/// The labels [`project_labels_where`] would mark visible, and nothing else:
/// `out` is cleared and filled in claim order — lowest tier first, then
/// highest priority — so a caller with room for only some of them keeps the
/// most important by truncating. Nothing proportional to the number of
/// sources is allocated or returned; `scratch` keeps its buffers between
/// frames, and remembers the last one: a floor tag held back while the view
/// moves is settled once it stops (see `stack_floor_tags`). A view that only
/// slides since the last frame (a camera following a traveller) is settled
/// as a still one is, unless `spreading` says the storeys move apart or
/// together this frame. The `markers` claim their room first (see
/// `claim_markers`); those on show are left in
/// [`scratch.visible_markers()`](LabelScratch::visible_markers).
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn project_visible_labels_where(
    sources: &[LabelSource],
    markers: &[Marker],
    result_set: &ResultSet,
    camera: &CameraSnapshot,
    floor_state: impl Fn(usize) -> Option<f32>,
    occluders: &[Occluder<'_>],
    options: &LabelOptions,
    wanted: impl Fn(&LabelSource) -> bool,
    spreading: bool,
    scratch: &mut LabelScratch,
    out: &mut Vec<VisibleLabel>,
) {
    project_visible_labels_with_hulls(sources, markers, result_set, camera, floor_state, |_| None, 0, occluders, options, wanted, spreading, scratch, out);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn project_visible_labels_with_hulls(
    sources: &[LabelSource],
    markers: &[Marker],
    result_set: &ResultSet,
    camera: &CameraSnapshot,
    floor_state: impl Fn(usize) -> Option<f32>,
    floor_hull: impl Fn(usize) -> Option<SlabHull>,
    active_floor: usize,
    occluders: &[Occluder<'_>],
    options: &LabelOptions,
    wanted: impl Fn(&LabelSource) -> bool,
    spreading: bool,
    scratch: &mut LabelScratch,
    out: &mut Vec<VisibleLabel>,
) {
    out.clear();
    let max_tier = max_tier(camera, options);
    let LabelScratch {
        candidates,
        tags,
        held,
        grid,
        last_tags,
        was_held,
        last_view,
        sides,
        under_chrome,
        was_under_chrome,
        under_controls,
        was_under_controls,
        marker_order,
        markers: visible_markers,
        result_pins_start,
    } = scratch;
    candidates.clear();
    std::mem::swap(under_chrome, was_under_chrome);
    under_chrome.clear();
    let quiet = !result_set.is_empty();
    let keep = |source: &LabelSource| {
        if !wanted(source) {
            return false;
        }
        if quiet {
            // While a result set is active, non-matching regular POI labels go quiet
            // so result pins stand out cleanly; floor tags and a pinned POI stay.
            matches!(source.kind, LabelKind::Floor(_)) || options.pinned == Some(source.kind) || options.nav_pinned.rank(source.kind).is_some()
        } else {
            true
        }
    };
    for (i, source) in sources.iter().enumerate() {
        let was_under = was_under_chrome.binary_search(&i).is_ok();
        if let Some(placed) = place(source, camera, &floor_state, &floor_hull, occluders, options, max_tier, &keep, was_under).filter(|p| p.candidate) {
            candidates.push((i, placed.x, placed.y, placed.depth));
            if placed.under_chrome {
                under_chrome.push(i);
            }
        }
    }
    cap_floor_tags(sources, candidates, active_floor);
    let floor_tags = candidates.iter().filter(|c| matches!(sources[c.0].kind, LabelKind::Floor(_))).map(|&(i, x, y, _)| (i, x, y));
    let rig = &camera.rig;
    let view = [rig.azimuth, rig.tilt, rig.span, rig.lens, camera.target.y, camera.viewport[0], camera.viewport[1]];
    let slides = last_view.replace(view) == Some(view) && !spreading;
    let still = slides || floor_tags.clone().eq(last_tags.iter().copied());
    last_tags.clear();
    last_tags.extend(floor_tags);
    stack_floor_tags(sources, candidates, tags, held, options.box_pt, was_held, sides);
    // Remembered whether or not they are drawn: moving on from a still view starts from the same holds.
    was_held.clear();
    was_held.extend(candidates.iter().zip(held.iter()).filter(|(_, held)| **held).map(|(c, _)| c.0));
    if still {
        // Every tag is already where a still view puts it: stopping shows the held ones and moves none.
        held.fill(false);
    }
    drop_floor_tags(sources, candidates, held, options.box_pt[1], camera);
    candidates.sort_unstable_by(|a, b| claim_order(sources, options, a.0, b.0));
    grid.reset(camera.viewport, options.box_pt);
    claim_markers(markers, camera, &floor_state, occluders, options, grid, marker_order, visible_markers);
    *result_pins_start = visible_markers.len();
    let pinned_result = claim_result_pins(result_set, sources, camera, &floor_state, occluders, options, grid, visible_markers);
    let (hw, hh) = (options.box_pt[0] * 0.5, options.box_pt[1] * 0.5);
    std::mem::swap(under_controls, was_under_controls);
    under_controls.clear();
    for &(i, x, y, depth) in candidates.iter() {
        // Avoid duplicating a selected POI that is already shown as a result pin.
        if pinned_result == Some(i as u32) {
            continue;
        }
        let rect = [x - hw, y - hh, x + hw, y + hh];
        let slack = if was_under_controls.binary_search(&i).is_ok() { CHROME_HYSTERESIS_PT } else { 0.0 };
        let covered = options.pinned != Some(sources[i].kind) && under_a_control(x, y, options.box_pt[1], camera, slack);
        if covered {
            under_controls.push(i);
        }
        if grid.try_insert(rect) && under_chrome.binary_search(&i).is_err() && !covered {
            out.push(VisibleLabel { source: i as u32, x, y, depth, tier: sources[i].tier, degrade: degrade_for_zoom(camera, options) });
        }
    }
    under_controls.sort_unstable();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;
    use crate::math::vec3;

    #[test]
    fn the_collision_grid_is_bounded_whatever_the_viewport() {
        let mut grid = Grid::default();
        let box_pt = LabelOptions::default().box_pt;
        // A phone: one cell per label box, as ever.
        grid.reset([390.0, 844.0], box_pt);
        assert_eq!((grid.cell, grid.cols, grid.rows, grid.cells.len()), (112.0, 4, 8, 32));
        for viewport in [
            [65_536.0, 65_536.0],
            [65_000.0, 65_000.0],
            [8.0e5, 6.0e5],
            [4.3e9, 844.0],
            [1.0e38, 1.0e38],
            [f32::MAX, f32::MAX],
            [f32::INFINITY, 844.0],
            [f32::NAN, f32::NAN],
            [-5.0, 0.0],
        ] {
            grid.reset(viewport, box_pt);
            assert!(grid.cols >= 1 && grid.rows >= 1 && grid.cols * grid.rows <= Grid::MAX_CELLS, "{viewport:?}: {} × {}", grid.cols, grid.rows);
            assert_eq!(grid.cells.len(), grid.cols * grid.rows, "{viewport:?}");
            assert!(grid.cell >= 112.0, "{viewport:?}: cell {}", grid.cell);
            // Boxes anywhere, off the grid included, are placed without a panic; a second on the same spot collides.
            assert!(grid.try_insert([10.0, 10.0, 122.0, 36.0]), "{viewport:?}");
            assert!(!grid.try_insert([20.0, 12.0, 132.0, 38.0]), "{viewport:?}");
            assert!(grid.try_insert([3.0e38, 3.0e38, f32::INFINITY, f32::INFINITY]) || viewport[0].is_nan() || viewport[0] <= 0.0, "{viewport:?}");
            let _ = grid.try_insert([f32::NAN, f32::NAN, f32::NAN, f32::NAN]);
        }
        // Box sizes that are not sizes fall back to the 8 pt floor or to one cell.
        for box_pt in [[f32::NAN, f32::NAN], [0.0, 0.0], [-3.0, f32::NEG_INFINITY], [f32::INFINITY, 26.0]] {
            grid.reset([65_536.0, 65_536.0], box_pt);
            assert!(grid.cols * grid.rows <= Grid::MAX_CELLS && grid.cells.len() == grid.cols * grid.rows, "{box_pt:?}");
        }
        // Back on a phone the grid is fine again: the bound coarsens cells, it does not stick.
        grid.reset([390.0, 844.0], box_pt);
        assert_eq!((grid.cell, grid.cells.len()), (112.0, 32));
    }

    #[test]
    fn a_viewport_of_absurd_size_declutters_without_an_absurd_allocation() {
        // What a snapshot would hold if a huge viewport ever reached one.
        let mut cam = camera(80.0);
        let sources = [source(0, 0.0, 0.0, 0, 0, 1.0), source(1, 2.0, 0.0, 0, 0, 0.5), source(2, 30.0, 20.0, 0, 0, 0.5)];
        for viewport in [[4.0e9, 4.0e9], [f32::MAX, 844.0], [f32::INFINITY, f32::INFINITY]] {
            cam.viewport = viewport;
            let anchors = project_labels(&sources, &cam, |_| Some(0.0), &[], &LabelOptions::default());
            assert_eq!(anchors.len(), sources.len());
            let (mut scratch, mut visible) = (LabelScratch::default(), Vec::new());
            project_visible_labels_where(
                &sources,
                &[],
                &ResultSet::default(),
                &cam,
                |_| Some(0.0),
                &[],
                &LabelOptions::default(),
                |_| true,
                true,
                &mut scratch,
                &mut visible,
            );
            assert!(scratch.grid.cells.len() <= Grid::MAX_CELLS, "{viewport:?}");
            assert_eq!(visible.len(), anchors.iter().filter(|a| a.visible).count(), "{viewport:?}");
        }
    }

    fn camera(span: f32) -> CameraSnapshot {
        let mut camera = Camera::new(1000, 800);
        camera.fly_to(Some(0.0), Some(0.0), None, Some(span), None, None);
        camera.snap();
        camera.snapshot(1.0)
    }

    fn source(i: u32, x: f32, north: f32, floor: usize, tier: u8, priority: f32) -> LabelSource {
        LabelSource { kind: LabelKind::Poi(i), position: vec3(x, 0.0, -north), floor, tier, priority }
    }

    #[test]
    fn projects_to_points_and_hides_cut_away_floors() {
        // 80 m across 800 px: 10 px per metre.
        let cam = camera(80.0);
        let sources = [source(0, 10.0, 5.0, 0, 0, 1.0), source(1, -20.0, 0.0, 1, 0, 1.0)];
        let anchors = project_labels(&sources, &cam, |f| (f == 0).then_some(0.0), &[], &LabelOptions::default());
        assert!(anchors[0].visible && (anchors[0].x - 600.0).abs() < 0.1 && (anchors[0].y - 350.0).abs() < 0.1, "{:?}", anchors[0]);
        assert!(!anchors[1].visible, "a label on a cut-away floor must not show");
    }

    #[test]
    fn floor_tags_stack_up_instead_of_hiding_each_other() {
        let cam = camera(80.0);
        let tag = |floor: usize, x: f32| LabelSource { kind: LabelKind::Floor(floor), ..source(0, x, 0.0, floor, 0, 1.0e6) };
        // Three storeys on one spot, listed out of order, and one far to the side.
        let sources = [tag(2, 0.0), tag(0, 0.0), tag(1, 1.0), tag(3, 40.0)];
        let options = LabelOptions::default();
        let anchors = project_labels(&sources, &cam, |_| Some(0.0), &[], &options);
        assert!(anchors.iter().all(|a| a.visible), "{anchors:?}");
        let h = options.box_pt[1];
        // The lowest storey keeps its point; each one above clears the one below it.
        assert!((anchors[1].y - 400.0).abs() < 0.1, "{:?}", anchors[1]);
        assert!((anchors[2].y - (400.0 - h)).abs() < 0.1, "{:?}", anchors[2]);
        assert!((anchors[0].y - (400.0 - 2.0 * h)).abs() < 0.1, "{:?}", anchors[0]);
        // Nothing overlaps it, so the far tag stays where it was.
        assert!((anchors[3].y - 400.0).abs() < 0.1, "{:?}", anchors[3]);
        let (mut scratch, mut visible) = (LabelScratch::default(), Vec::new());
        project_visible_labels_where(&sources, &[], &ResultSet::default(), &cam, |_| Some(0.0), &[], &options, |_| true, true, &mut scratch, &mut visible);
        for v in &visible {
            let a = &anchors[v.source as usize];
            assert_eq!((v.x, v.y), (a.x, a.y));
        }
        assert_eq!(visible.len(), 4);
    }

    fn tag(floor: usize, x: f32, north: f32) -> LabelSource {
        LabelSource { kind: LabelKind::Floor(floor), ..source(0, x, north, floor, 0, 1.0e6) }
    }

    #[test]
    fn a_floor_tag_clear_of_the_others_is_not_moved() {
        // 10 px per metre; a tag box is 112 × 26 pt.
        let cam = camera(80.0);
        let options = LabelOptions::default();
        // The upper storey's tag sits 10 m (100 pt) lower on screen than the lower one's, right under it,
        // and another sits 20 m (200 pt) to the side of it at the same height.
        let sources = [tag(0, 0.0, 0.0), tag(1, 0.0, -10.0), tag(2, 20.0, 0.0)];
        let anchors = project_labels(&sources, &cam, |_| Some(0.0), &[], &options);
        assert!(anchors.iter().all(|a| a.visible), "{anchors:?}");
        assert!((anchors[1].y - 500.0).abs() < 0.01, "a tag far below is left where it is: {:?}", anchors[1]);
        assert!((anchors[2].y - 400.0).abs() < 0.01, "a tag far to the side is left where it is: {:?}", anchors[2]);
    }

    #[test]
    fn a_stacked_tag_on_show_never_jumps() {
        // Slide an upper storey's tag past a lower one's, 0.1 m (1 pt) at a time, sideways and up and down.
        // Between two steps it is on show in, it moves no more than two and a half points.
        let cam = camera(80.0);
        let options = LabelOptions::default();
        let place = |east: f32, north: f32| project_labels(&[tag(0, 0.0, 0.0), tag(1, east, north)], &cam, |_| Some(0.0), &[], &options)[1];
        let check = |last: LabelAnchor, now: LabelAnchor, at: (f32, f32)| {
            assert!(!(last.visible && now.visible) || (now.y - last.y).abs() <= 2.5, "at {at:?}: {} → {}", last.y, now.y);
        };
        let grid = |n: i32| (-n..=n).map(|i| i as f32 * 0.1);
        let mut shown = 0;
        for north in grid(60) {
            let mut last = place(-20.1, north);
            for east in grid(200) {
                let now = place(east, north);
                check(last, now, (east, north));
                shown += usize::from(now.visible);
                last = now;
            }
        }
        for east in grid(200) {
            let mut last = place(east, -6.1);
            for north in grid(60) {
                let now = place(east, north);
                check(last, now, (east, north));
                last = now;
            }
        }
        // Most places leave the tag on show: hiding is for the crossing band only.
        assert!(shown * 10 > 121 * 401 * 8, "{shown}");
        // Level with or above the lower tag, or a little below it, it ends one box above; further below, one box below.
        for (north, y) in [(0.0, 374.0), (1.0, 374.0), (-0.8, 374.0), (-2.0, 426.0), (-2.5, 426.0)] {
            let a = place(0.0, north);
            assert!(a.visible && (a.y - y).abs() < 0.01, "north {north}: {a:?}");
        }
    }

    #[test]
    fn a_tall_stack_never_shows_a_tag_outside_the_free_area() {
        // Twenty-five storeys on one spot of a phone screen with a status bar and a half-height sheet.
        let mut rig = Camera::new(390, 844);
        assert!(rig.set_viewport(crate::camera::Viewport::new(390, 844).with_padding_pt(47.0, 0.0, 380.0, 0.0)));
        rig.fly_to(Some(0.0), Some(0.0), None, Some(84.4), None, None);
        rig.snap();
        let cam = rig.snapshot(1.0);
        let [x0, top, x1, bottom] = cam.free_area();
        let options = LabelOptions::default();
        let half = options.box_pt[1] * 0.5;
        // Anchors from the bottom of the free area to the top of the screen, a storey every 5 pt.
        let sources: Vec<LabelSource> = (0..25).map(|f| tag(f, 0.0, -10.0 + f as f32)).collect();
        let anchors = project_labels(&sources, &cam, |_| Some(0.0), &[], &options);
        let (mut scratch, mut visible) = (LabelScratch::default(), Vec::new());
        project_visible_labels_where(&sources, &[], &ResultSet::default(), &cam, |_| Some(0.0), &[], &options, |_| true, true, &mut scratch, &mut visible);
        assert_eq!(visible.len(), anchors.iter().filter(|a| a.visible).count());
        assert!(!visible.is_empty());
        for a in anchors.iter().filter(|a| a.visible) {
            assert!(a.y - half >= top && a.y + half <= bottom && a.x >= x0 && a.x <= x1, "{a:?} outside {:?}", cam.free_area());
        }
        // The ones that are shown do not overlap.
        let mut shown: Vec<f32> = anchors.iter().filter(|a| a.visible).map(|a| a.y).collect();
        shown.sort_by(f32::total_cmp);
        assert!(shown.windows(2).all(|w| w[1] - w[0] >= options.box_pt[1] - 1e-3), "{shown:?}");
        // A tag whose own anchor is under the sheet is left out before it can push the others.
        // Here the lower storey's anchor is 6 pt under the sheet's edge, 20 pt below the upper storey's.
        let under = [tag(0, 0.0, -4.8), tag(1, 0.0, -2.8)];
        let anchors = project_labels(&under, &cam, |_| Some(0.0), &[], &options);
        assert!(!anchors[0].visible && anchors[1].visible && (anchors[1].y - 450.0).abs() < 0.01, "{anchors:?}");
    }

    #[test]
    fn collisions_resolve_by_tier_then_priority() {
        let cam = camera(80.0);
        let sources = [
            source(0, 0.0, 0.0, 0, 1, 9.0),
            // 2 m east = 20 px: overlaps the 112 px box. Lower tier number wins despite lower priority.
            source(1, 2.0, 0.0, 0, 0, 1.0),
            // Same tier as #0 but lower priority, overlapping #1 too.
            source(2, 4.0, 0.0, 0, 1, 3.0),
            // Far away: no conflict.
            source(3, 30.0, 20.0, 0, 1, 0.5),
        ];
        let options = LabelOptions { tier1_max_mpp: 1.0, ..LabelOptions::default() };
        let anchors = project_labels(&sources, &cam, |_| Some(0.0), &[], &options);
        assert_eq!(anchors.iter().map(|a| a.visible).collect::<Vec<_>>(), vec![false, true, false, true]);
    }

    #[test]
    fn tiers_open_up_with_zoom() {
        let sources = [source(0, 0.0, 0.0, 0, 0, 1.0), source(1, 20.0, 10.0, 0, 1, 1.0), source(2, -20.0, -10.0, 0, 2, 1.0)];
        let visible =
            |span: f32| project_labels(&sources, &camera(span), |_| Some(0.0), &[], &LabelOptions::default()).iter().map(|a| a.visible).collect::<Vec<_>>();
        assert_eq!(visible(600.0), vec![true, false, false]); // 0.75 m/px
        assert_eq!(visible(300.0), vec![true, true, false]); // 0.375 m/px
        assert_eq!(visible(120.0), vec![true, true, true]); // 0.15 m/px
    }

    /// A 40 × 20 m slab centred on the origin with a 6 × 6 m well around `(10, 0)`.
    fn slab_with_a_well() -> SlabMask {
        let mut mask = SlabMask::new(&Aabb { min: vec3(-20.0, 4.0, -10.0), max: vec3(20.0, 5.0, 10.0) });
        let mut quad = |x0: f32, z0: f32, x1: f32, z1: f32| {
            let (a, b, c, d) = (vec3(x0, 5.0, z0), vec3(x1, 5.0, z0), vec3(x1, 5.0, z1), vec3(x0, 5.0, z1));
            mask.add_triangle(a, b, c);
            // The other winding, as an exporter's underside would have it.
            mask.add_triangle(a, d, c);
        };
        quad(-20.0, -10.0, 7.0, 10.0);
        quad(13.0, -10.0, 20.0, 10.0);
        quad(7.0, -10.0, 13.0, -3.0);
        quad(7.0, 3.0, 13.0, 10.0);
        // A wall around the well: upright, so it covers nothing.
        mask.add_triangle(vec3(7.0, 5.0, -3.0), vec3(13.0, 5.0, -3.0), vec3(13.0, 8.0, -3.0));
        mask
    }

    #[test]
    fn a_slab_mask_is_solid_under_the_slab_and_open_in_its_wells() {
        let mask = slab_with_a_well();
        assert!((mask.area_m2() - (800.0 - 36.0)).abs() < 12.0, "{} m²", mask.area_m2());
        for (x, z) in [(0.0, 0.0), (-19.6, -9.6), (19.6, 9.6), (6.4, 0.0), (13.6, 0.0), (10.0, -3.6), (10.0, 3.6)] {
            assert!(mask.covers(x, z), "({x}, {z}) is under the slab");
        }
        for (x, z) in [(10.0, 0.0), (7.6, -2.4), (12.4, 2.4), (-20.6, 0.0), (20.6, 0.0), (0.0, -10.6), (0.0, 10.6), (f32::NAN, 0.0), (1.0e9, 0.0)] {
            assert!(!mask.covers(x, z), "({x}, {z}) is open");
        }
        // No geometry, no extent, or geometry outside the extent: nothing is covered, nothing panics.
        let mut empty = SlabMask::new(&Aabb::EMPTY);
        empty.add_triangle(vec3(0.0, 0.0, 0.0), vec3(9.0, 0.0, 0.0), vec3(0.0, 0.0, 9.0));
        assert!(!empty.covers(1.0, 1.0) && empty.area_m2() == 0.0 && !SlabMask::default().covers(0.0, 0.0));
        let mut far = SlabMask::new(&Aabb { min: vec3(0.0, 0.0, 0.0), max: vec3(4.0, 0.0, 4.0) });
        far.add_triangle(vec3(-900.0, 0.0, -900.0), vec3(-800.0, 0.0, -900.0), vec3(-900.0, 0.0, -800.0));
        far.add_triangle(vec3(f32::NAN, 0.0, 0.0), vec3(1.0, 0.0, 0.0), vec3(0.0, 0.0, 1.0));
        assert_eq!(far.area_m2(), 0.0);
        // A storey the size of a city block still fits the cell budget.
        let mut huge = SlabMask::new(&Aabb { min: vec3(0.0, 0.0, 0.0), max: vec3(900.0, 0.0, 700.0) });
        huge.add_triangle(vec3(0.0, 0.0, 0.0), vec3(900.0, 0.0, 0.0), vec3(0.0, 0.0, 700.0));
        assert!(huge.bits.len() * 64 <= 66_000 && (huge.area_m2() - 315_000.0).abs() < 3_000.0);
        assert!(huge.covers(100.0, 100.0) && !huge.covers(800.0, 600.0));
        // So does a hostile sliver a thousand kilometres long.
        let sliver = SlabMask::new(&Aabb { min: vec3(0.0, 0.0, 0.0), max: vec3(1.0e6, 0.0, 0.001) });
        assert!(sliver.bits.len() * 64 <= 4_160 && sliver.cols * sliver.rows <= 4_096);
    }

    #[test]
    fn labels_under_an_opaque_upper_slab_are_occluded_until_it_is_cut_away() {
        let mask = slab_with_a_well();
        let slab = [Occluder { mask: &mask, y: 5.0 }];
        let options = LabelOptions { tier1_max_mpp: 1.0, tier2_max_mpp: 1.0, box_pt: [20.0, 10.0], ..LabelOptions::default() };
        let sources = [
            // Ground floor, under the middle of the slab.
            source(0, -6.0, 0.0, 0, 0, 1.0),
            // Ground floor, at the bottom of the well.
            source(1, 10.0, 0.0, 0, 0, 1.0),
            // Ground floor, out in the open beside the building.
            source(2, 0.0, -24.0, 0, 0, 1.0),
            // On the slab itself.
            LabelSource { position: vec3(-12.0, 5.0, 6.0), ..source(3, 0.0, 0.0, 1, 0, 1.0) },
        ];
        let floors = |f: usize| Some([0.0, 0.0][f]);
        let flags = |anchors: &[LabelAnchor]| anchors.iter().map(|a| (a.visible, a.occluded)).collect::<Vec<_>>();

        // Straight down, sight lines are vertical: only the label under solid slab is lost.
        let plan = camera(80.0);
        let under = project_labels(&sources, &plan, floors, &slab, &options);
        assert_eq!(flags(&under), [(false, true), (true, false), (true, false), (true, false)]);
        // With the upper storey cut away (it is no longer an occluder) the label is back, at the same pixel.
        let cut = project_labels(&sources, &plan, floors, &[], &options);
        assert_eq!(flags(&cut), [(true, false); 4]);
        assert_eq!((under[0].x, under[0].y), (cut[0].x, cut[0].y));

        // Three-quarter view: sight lines lean towards the viewer, and so does what a slab hides.
        let mut rig = Camera::new(1000, 800);
        rig.set_mode(crate::camera::ViewMode::Oblique3d);
        rig.fly_to(Some(0.0), Some(0.0), None, Some(80.0), None, None);
        rig.snap();
        let oblique = rig.snapshot(1.0);
        let anchors = project_labels(&sources, &oblique, floors, &slab, &options);
        assert!(anchors[0].occluded && !anchors[0].visible, "{:?}", anchors[0]);
        assert_eq!(flags(&anchors[2..]), [(true, false), (true, false)]);
        // Each verdict agrees with walking the sight line by hand.
        for (source, anchor) in sources.iter().zip(&anchors) {
            let world = source.position + vec3(0.0, options.lift_m, 0.0);
            let towards = oblique.screen_ray(anchor.x, anchor.y).origin - world;
            let t = (5.0 - world.y) / towards.y;
            let crosses = world.y < 5.0 && mask.covers(world.x + towards.x * t, world.z + towards.z * t);
            assert_eq!(anchor.occluded, crosses, "{:?}", source.kind);
        }
        // An occluded label claims no room: a lower-priority neighbour beside it survives.
        let crowded = [source(0, -6.0, 0.0, 0, 0, 9.0), LabelSource { position: vec3(-5.9, 5.0, 0.1), ..source(1, 0.0, 0.0, 1, 0, 1.0) }];
        let both = project_labels(&crowded, &plan, floors, &slab, &LabelOptions::default());
        assert_eq!(flags(&both), [(false, true), (true, false)]);
        // A floor tag under the same slab stays up: it is the handle of its storey.
        let tag = [LabelSource { kind: LabelKind::Floor(0), ..sources[0] }];
        assert_eq!(flags(&project_labels(&tag, &plan, floors, &slab, &options)), [(true, false)]);
        // A slab below the anchor, or level with it, hides nothing.
        let low = [Occluder { mask: &mask, y: -3.0 }, Occluder { mask: &mask, y: options.lift_m }];
        assert_eq!(flags(&project_labels(&sources[..1], &plan, floors, &low, &options)), [(true, false)]);
    }

    #[test]
    fn a_marker_under_an_upper_slab_is_left_out_until_it_is_cut_away() {
        let mask = slab_with_a_well();
        let slab = [Occluder { mask: &mask, y: 5.0 }];
        let mut rig = Camera::new(1000, 800);
        rig.set_mode(crate::camera::ViewMode::Oblique3d);
        rig.fly_to(Some(0.0), Some(0.0), None, Some(80.0), None, None);
        rig.snap();
        let oblique = rig.snapshot(1.0);
        let class = MarkerClass::DesignatedPoint;
        let pin = |id: u32, x: f32, z: f32| Marker { id, class, floor: 0, position: vec3(x, 0.0, z), priority: class.default_priority() };
        // On the ground floor: under the middle of the slab, and out in the open beside the building.
        let markers = [pin(1, -6.0, 0.0), pin(2, 0.0, -24.0)];
        let shown = |occluders: &[Occluder<'_>]| {
            let (mut scratch, mut labels) = (LabelScratch::default(), Vec::new());
            project_visible_labels_where(
                &[],
                &markers,
                &ResultSet::default(),
                &oblique,
                |_| Some(0.0),
                occluders,
                &LabelOptions::default(),
                |_| true,
                true,
                &mut scratch,
                &mut labels,
            );
            scratch.visible_markers().iter().map(|m| m.id).collect::<Vec<_>>()
        };
        assert_eq!(shown(&slab), [2], "the pin under the slab is hidden by it");
        // With the upper storey cut away (it is no longer an occluder) the pin is back.
        assert_eq!(shown(&[]), [1, 2]);
    }

    #[test]
    fn off_screen_anchors_are_not_visible() {
        let cam = camera(80.0);
        let anchors = project_labels(&[source(0, 500.0, 0.0, 0, 0, 1.0)], &cam, |_| Some(0.0), &[], &LabelOptions::default());
        assert!(!anchors[0].visible);
    }

    #[test]
    fn the_visible_only_pass_agrees_with_the_full_pass_and_orders_by_priority() {
        let cam = camera(80.0);
        // A 30 × 20 lattice, 4 m apart, tiers and priorities scrambled: most of it collides or is off screen.
        let sources: Vec<LabelSource> =
            (0..600u32).map(|i| source(i, (i % 30) as f32 * 4.0 - 60.0, (i / 30) as f32 * 4.0 - 40.0, 0, (i % 3) as u8, (i * 7 % 13) as f32)).collect();
        let options = LabelOptions { tier1_max_mpp: 1.0, tier2_max_mpp: 1.0, ..LabelOptions::default() };
        let full = project_labels(&sources, &cam, |_| Some(0.0), &[], &options);
        let (mut scratch, mut visible) = (LabelScratch::default(), Vec::new());
        for _ in 0..2 {
            project_visible_labels_where(&sources, &[], &ResultSet::default(), &cam, |_| Some(0.0), &[], &options, |_| true, true, &mut scratch, &mut visible);
            let mut expected: Vec<usize> = (0..sources.len()).filter(|&i| full[i].visible).collect();
            assert!(expected.len() > 20 && expected.len() < sources.len() / 2, "{} visible", expected.len());
            expected.sort_by(|&a, &b| claim_order(&sources, &LabelOptions::default(), a, b));
            assert_eq!(visible.iter().map(|v| v.source as usize).collect::<Vec<_>>(), expected);
            for label in &visible {
                let anchor = full[label.source as usize];
                assert_eq!((label.x, label.y, label.depth, label.tier), (anchor.x, anchor.y, anchor.depth, anchor.tier));
            }
            assert!(visible.windows(2).all(|w| w[0].tier <= w[1].tier), "lowest tier first");
        }
    }

    #[test]
    fn a_crossing_tag_shows_once_the_view_stops_on_the_side_it_waited_on() {
        // 10 pt a metre; the lower storey's tag at y = 400, the upper one's 2 pt past the middle of the
        // crossing band (half a box, 13 pt, below it): nearer to ending below it than above.
        let cam = camera(80.0);
        let options = LabelOptions::default();
        let sources = |north: f32| [tag(0, 0.0, 0.0), tag(1, 0.0, north)];
        let pass = |scratch: &mut LabelScratch, north: f32| {
            let mut visible = Vec::new();
            project_visible_labels_where(
                &sources(north),
                &[],
                &ResultSet::default(),
                &cam,
                |_| Some(0.0),
                &[],
                &options,
                |_| true,
                true,
                scratch,
                &mut visible,
            );
            visible.iter().find(|v| v.source == 1).map(|v| v.y)
        };
        // Arriving there: held back while the view moves, then one box below the lower tag once it stops.
        let mut scratch = LabelScratch::default();
        assert_eq!(pass(&mut scratch, -1.5), None, "held while moving");
        assert_eq!(pass(&mut scratch, -1.5), Some(426.0), "settled on the nearer side");
        // Coming down from above it waits above, and stays there when the view stops past the middle.
        let mut scratch = LabelScratch::default();
        assert_eq!(pass(&mut scratch, -1.0), None);
        assert_eq!(pass(&mut scratch, -1.5), None);
        assert_eq!(pass(&mut scratch, -1.5), Some(374.0), "settled on the side it waited on");
        // Through the band and out the other side, it is shown where it is.
        assert_eq!(pass(&mut scratch, -1.9), None, "past the band (6 pt from its middle, the band is 4) but held: the hysteresis is 3");
        assert_eq!(pass(&mut scratch, -2.5), Some(426.0));
    }

    fn camera_at(east: f32, north: f32, span: f32) -> CameraSnapshot {
        let mut camera = Camera::new(1000, 800);
        camera.fly_to(Some(east), Some(north), None, Some(span), None, None);
        camera.snap();
        camera.snapshot(1.0)
    }

    #[test]
    fn a_crossing_tag_is_shown_while_the_view_only_slides() {
        // The upper storey's tag waits in the crossing band, 15 pt below the lower one's, while the view
        // slides a point and a half a frame, as one following a traveller does, without turning, tilting
        // or zooming. Sliding changes no tag's side of another, so none is held back once the view is
        // known to slide: it sits one box below the lower tag, where a still view puts it.
        let options = LabelOptions::default();
        let sources = [tag(0, 0.0, 0.0), tag(1, 0.0, -1.5)];
        let mut scratch = LabelScratch::default();
        for frame in 0..120 {
            let cam = camera_at(frame as f32 * 0.1, frame as f32 * 0.05, 80.0);
            let mut visible = Vec::new();
            project_visible_labels_where(&sources, &[], &ResultSet::default(), &cam, |_| Some(0.0), &[], &options, |_| true, false, &mut scratch, &mut visible);
            if frame == 0 {
                assert!(visible.iter().all(|v| v.source != 1), "a view new to the pass is taken to move");
                continue;
            }
            let lower = visible.iter().find(|v| v.source == 0).expect("the lower tag is on show");
            let upper = visible.iter().find(|v| v.source == 1).unwrap_or_else(|| panic!("frame {frame}: the upper tag is held back"));
            assert!((upper.y - (lower.y + 26.0)).abs() < 0.01, "frame {frame}: {upper:?} under {lower:?}");
        }
        // A view that zooms, or one that slides while the storeys spread, holds it back while it moves, as before.
        for (zooms, spreading) in [(0.01, false), (0.0, true)] {
            let mut scratch = LabelScratch::default();
            for frame in 0..3 {
                let cam = camera_at(frame as f32 * 0.1, 0.0, 80.0 + frame as f32 * zooms);
                let mut visible = Vec::new();
                project_visible_labels_where(
                    &sources,
                    &[],
                    &ResultSet::default(),
                    &cam,
                    |_| Some(0.0),
                    &[],
                    &options,
                    |_| true,
                    spreading,
                    &mut scratch,
                    &mut visible,
                );
                assert!(visible.iter().all(|v| v.source != 1), "frame {frame}: {visible:?}");
            }
        }
    }

    #[test]
    fn poi_labels_reaching_under_the_chrome_are_left_out_and_keep_their_room() {
        // 10 pt a metre on a 1000 × 800 view, a search bar covering the top 100 pt and a sheet the bottom 200.
        let mut rig = Camera::new(1000, 800);
        assert!(rig.set_viewport(crate::camera::Viewport::new(1000, 800).with_padding_pt(100.0, 0.0, 200.0, 0.0)));
        rig.fly_to(Some(0.0), Some(0.0), None, Some(80.0), None, None);
        rig.snap();
        let cam = rig.snapshot(1.0);
        let sources = [
            // Its box (13 pt either side of y = 105) reaches 8 pt under the search bar.
            source(0, 0.0, 29.5, 0, 0, 9.0),
            // Clear of it, at y = 125, away to the side.
            source(1, 40.0, 27.5, 0, 0, 1.0),
            // Reaching 8 pt under the sheet, at y = 595, and clear of it at y = 575.
            source(2, 0.0, -19.5, 0, 0, 1.0),
            source(3, 20.0, -17.5, 0, 0, 1.0),
            // Below the first, overlapping its box: it gives way to it, shown or under the chrome, so it
            // does not pop in as the first pops out.
            source(4, 2.0, 28.1, 0, 0, 1.0),
        ];
        let options = LabelOptions::default();
        let shown = |options: &LabelOptions| -> Vec<bool> {
            let anchors = project_labels(&sources, &cam, |_| Some(0.0), &[], options);
            let (mut scratch, mut visible) = (LabelScratch::default(), Vec::new());
            project_visible_labels_where(&sources, &[], &ResultSet::default(), &cam, |_| Some(0.0), &[], options, |_| true, false, &mut scratch, &mut visible);
            let flags: Vec<bool> = anchors.iter().map(|a| a.visible).collect();
            assert_eq!(visible.len(), flags.iter().filter(|v| **v).count());
            flags
        };
        assert_eq!(shown(&options), [false, true, false, true, false]);
        // The selected POI's label stays on show wherever it is.
        assert_eq!(shown(&LabelOptions { pinned: Some(LabelKind::Poi(0)), ..options }), [true, true, false, true, false]);
        // Without chrome, a label half off the edge of the screen is drawn as before.
        let edge = [source(0, 0.0, 39.5, 0, 0, 1.0), source(1, 0.0, -39.5, 0, 0, 1.0)];
        assert!(project_labels(&edge, &camera(80.0), |_| Some(0.0), &[], &options).iter().all(|a| a.visible));
    }

    #[test]
    fn the_pinned_set_keeps_eight_distinct_pois_in_order() {
        let set = PinnedSet::from_pois([5, 3, 5, 9, 1, 2, 4, 6, 7, 8, 10]);
        assert_eq!(set.as_slice(), [5, 3, 9, 1, 2, 4, 6, 7]);
        assert_eq!(set.len(), MAX_PINNED);
        assert_eq!((set.rank(LabelKind::Poi(5)), set.rank(LabelKind::Poi(7)), set.rank(LabelKind::Poi(8))), (Some(0), Some(7), None));
        assert_eq!(set.rank(LabelKind::Floor(0)), None);
        let mut set = set;
        assert!(!set.push(11), "a full set takes no more");
        assert!(PinnedSet::EMPTY.is_empty());
    }

    #[test]
    fn navigation_pins_its_landmarks_above_the_clutter_without_adding_slots() {
        // 400 m across 800 pt, 0.5 m a point: only tier 0 is on show.
        let cam = camera(400.0);
        // A crowded spot: a tier-0 landmark of high priority and two tier-2 shops sharing its box, plus a far tier-2 shop.
        let sources = [source(0, 0.0, 0.0, 0, 0, 9.0), source(1, 2.0, 0.0, 0, 2, 1.0), source(2, -2.0, 0.0, 0, 2, 1.0), source(3, 120.0, 60.0, 0, 2, 1.0)];
        let visible = |options: &LabelOptions, results: &ResultSet| -> Vec<u32> {
            let (mut scratch, mut out) = (LabelScratch::default(), Vec::new());
            project_visible_labels_where(&sources, &[], results, &cam, |_| Some(0.0), &[], options, |_| true, false, &mut scratch, &mut out);
            out.iter().map(|l| l.source).collect()
        };
        let options = LabelOptions::default();
        // Zoomed out, the tier-2 shops are held back and the landmark wins its spot.
        assert_eq!(visible(&options, &ResultSet::default()), [0]);
        // Pinned by navigation, a shop shows at any zoom and claims its room before the landmark it collides with.
        let pinned = LabelOptions { nav_pinned: PinnedSet::from_pois([2, 3]), ..options };
        assert_eq!(visible(&pinned, &ResultSet::default()), [2, 3]);
        // Pinning orders, it never adds a slot: two pins sharing one box still show one label.
        let crowded = LabelOptions { nav_pinned: PinnedSet::from_pois([1, 2]), ..options };
        assert_eq!(visible(&crowded, &ResultSet::default()), [1]);
        // A result set quiets every other POI label, but not the trip's landmarks.
        let results = ResultSet::from_pois(&sources, &[0]);
        assert!(!results.is_empty());
        let quiet = visible(&LabelOptions { nav_pinned: PinnedSet::from_pois([3]), ..options }, &results);
        assert_eq!(quiet, [3]);
    }

    #[test]
    fn a_label_at_the_edge_of_the_chrome_does_not_flicker() {
        // 10 pt a metre on a 1000 × 800 view, a search bar covering the top 100 pt. The label's box top
        // goes 2 pt clear of the bar, 1 pt under it, then back out by 1, 3 and 5 pt, as a view sliding
        // and jittering a point at a time puts it: once under, it is drawn again only 4 pt clear.
        let options = LabelOptions::default();
        let sources = [source(0, 0.0, 0.0, 0, 0, 1.0)];
        let mut scratch = LabelScratch::default();
        let mut shown = Vec::new();
        for clear in [2.0, -1.0, 1.0, 3.0, 5.0, 3.0, 1.0] {
            // The label's anchor is 13 pt below its box top: y = 400 + 10 × (camera north).
            let y = 100.0 + clear + 13.0;
            let mut rig = Camera::new(1000, 800);
            assert!(rig.set_viewport(crate::camera::Viewport::new(1000, 800).with_padding_pt(100.0, 0.0, 0.0, 0.0)));
            rig.fly_to(Some(0.0), Some((y - 400.0) / 10.0), None, Some(80.0), None, None);
            rig.snap();
            let mut visible = Vec::new();
            project_visible_labels_where(
                &sources,
                &[],
                &ResultSet::default(),
                &rig.snapshot(1.0),
                |_| Some(0.0),
                &[],
                &options,
                |_| true,
                false,
                &mut scratch,
                &mut visible,
            );
            shown.push(!visible.is_empty());
        }
        assert_eq!(shown, [true, false, false, false, true, true, true]);
    }

    #[test]
    fn labels_land_where_a_shifted_view_draws_their_points() {
        // A 400 pt sheet over a 1000 × 800 view following the origin, 10 pt a metre: the focus shows at the free
        // area's centre, (500, 200), and a label there clears the sheet. Unshifted, it would sit on the sheet's edge.
        let mut rig = Camera::new(1000, 800);
        assert!(rig.set_viewport(crate::camera::Viewport::new(1000, 800).with_padding_pt(0.0, 0.0, 400.0, 0.0)));
        rig.fly_to(Some(0.0), Some(0.0), None, Some(80.0), None, None);
        rig.follow(Some(0.0), Some(0.0), None);
        rig.snap();
        let cam = rig.snapshot(1.0);
        // At the focus, 15 m north of it, and 21 m south of it, under the sheet.
        let sources = [source(0, 0.0, 0.0, 0, 0, 1.0), source(1, 0.0, 15.0, 0, 0, 1.0), source(2, 0.0, -21.0, 0, 0, 1.0)];
        let anchors = project_labels(&sources, &cam, |_| Some(0.0), &[], &LabelOptions::default());
        let at: Vec<(f32, f32, bool)> = anchors.iter().map(|a| (a.x, a.y, a.visible)).collect();
        for (got, want) in at.iter().zip([(500.0, 200.0, true), (500.0, 50.0, true), (500.0, 410.0, false)]) {
            assert!((got.0 - want.0).abs() < 0.1 && (got.1 - want.1).abs() < 0.1 && got.2 == want.2, "{at:?}");
        }
        let (mut scratch, mut visible) = (LabelScratch::default(), Vec::new());
        project_visible_labels_where(
            &sources,
            &[],
            &ResultSet::default(),
            &cam,
            |_| Some(0.0),
            &[],
            &LabelOptions::default(),
            |_| true,
            false,
            &mut scratch,
            &mut visible,
        );
        let mut drawn: Vec<u32> = visible.iter().map(|v| v.source).collect();
        drawn.sort_unstable();
        assert_eq!(drawn, [0, 1]);
    }

    /// 10 pt a metre on a 1000 × 800 view, north up: `(east, north)` lands at `(500 + 10 east, 400 - 10 north)`.
    /// A floor rail floats at x 900 to 960, y 200 to 500.
    fn railed() -> CameraSnapshot {
        let mut rig = Camera::new(1000, 800);
        assert!(rig.set_obstacles(crate::camera::Obstacles::new(&[[900.0, 200.0, 960.0, 500.0]]).unwrap()));
        rig.fly_to(Some(0.0), Some(0.0), None, Some(80.0), None, None);
        rig.snap();
        rig.snapshot(1.0)
    }

    #[test]
    fn labels_under_a_floating_control_are_left_out_and_keep_their_room() {
        let cam = railed();
        let sources = [
            // Its box kept clear of controls (40 pt either side of x = 868) reaches 8 pt under the rail.
            source(0, 36.8, 10.0, 0, 0, 9.0),
            // Away to the left of it.
            source(1, 20.0, 10.0, 0, 0, 1.0),
            // Beside the rail's foot, below it: clear.
            source(2, 43.0, -14.0, 0, 0, 1.0),
            // Overlapping the first's box, clear of the rail: it gives way to the first, shown or not, so it does
            // not pop in as the first pops out.
            source(3, 30.0, 9.0, 0, 0, 1.0),
            // A storey's tag under the rail.
            tag(1, 43.0, 5.0),
            // Beside the rail, its collision box (56 pt either side of x = 854) 10 pt under it, but the name 6 pt
            // clear of it: drawn.
            source(5, 35.4, -6.0, 0, 0, 1.0),
        ];
        let options = LabelOptions::default();
        let shown = |options: &LabelOptions| -> Vec<bool> {
            let anchors = project_labels(&sources, &cam, |_| Some(0.0), &[], options);
            let (mut scratch, mut visible) = (LabelScratch::default(), Vec::new());
            project_visible_labels_where(&sources, &[], &ResultSet::default(), &cam, |_| Some(0.0), &[], options, |_| true, false, &mut scratch, &mut visible);
            let flags: Vec<bool> = anchors.iter().map(|a| a.visible).collect();
            let mut drawn: Vec<usize> = visible.iter().map(|v| v.source as usize).collect();
            drawn.sort_unstable();
            assert_eq!(drawn, (0..flags.len()).filter(|&i| flags[i]).collect::<Vec<_>>());
            flags
        };
        assert_eq!(shown(&options), [false, true, true, false, false, true]);
        // The selected POI's label stays on show over it.
        assert_eq!(shown(&LabelOptions { pinned: Some(LabelKind::Poi(0)), ..options }), [true, true, true, false, false, true]);
        // Without the rail, all but the one giving way are drawn.
        let bare = camera(80.0);
        let anchors = project_labels(&sources, &bare, |_| Some(0.0), &[], &options);
        assert_eq!(anchors.iter().map(|a| a.visible).collect::<Vec<_>>(), [true, true, true, false, true, true]);
    }

    #[test]
    fn a_label_at_the_edge_of_a_floating_control_does_not_flicker() {
        // The right edge of the label's box kept clear of controls goes 2 pt clear of the rail, 1 pt under it, then back out by 1, 3 and 5 pt:
        // once under, it is drawn again only 4 pt clear, as at the edge of the chrome.
        let cam = railed();
        let options = LabelOptions::default();
        let mut scratch = LabelScratch::default();
        let mut shown = Vec::new();
        for clear in [2.0, -1.0, 1.0, 3.0, 5.0, 3.0, 1.0] {
            let x = 900.0 - clear - CONTROL_CLEARANCE_WIDTH_PT * 0.5;
            let sources = [source(0, (x - 500.0) / 10.0, 10.0, 0, 0, 1.0)];
            let mut visible = Vec::new();
            project_visible_labels_where(&sources, &[], &ResultSet::default(), &cam, |_| Some(0.0), &[], &options, |_| true, false, &mut scratch, &mut visible);
            shown.push(!visible.is_empty());
        }
        assert_eq!(shown, [true, false, false, false, true, true, true]);
    }

    #[test]
    fn slab_hull_near_plane_clips_large_slab_when_zoomed_in_close() {
        // 400 m × 400 m station slab viewed closely (span = 16 m, tilt = 50°) near its northern edge (0, 160):
        // most hull vertices lie behind the camera's near plane, so 4D clip-space clipping is required.
        let bounds = Aabb { min: vec3(-200.0, 0.0, -200.0), max: vec3(200.0, 3.0, 200.0) };
        let hull = SlabHull::from_aabb(&bounds);
        let mut rig = Camera::new(1280, 800);
        rig.set_scene_bounds(&bounds);
        rig.set_mode(crate::camera::ViewMode::Oblique3d);
        rig.fly_to(Some(0.0), Some(160.0), Some(0.0), Some(16.0), Some(0.0), Some(50.0_f32.to_radians()));
        rig.snap();
        let cam = rig.snapshot(1.0);
        // Confirm the test exercises the near-plane bug: several hull vertices are indeed behind the near plane.
        let behind_count = hull.points().iter().filter(|&&[x, z]| !cam.project(vec3(x, 0.0, z)).in_depth_range).count();
        assert!(behind_count >= 4, "expected most hull vertices behind near plane, got {behind_count}");

        let preferred = cam.project(vec3(-200.0, 0.0, 200.0));
        let anchor = hull.screen_anchor(0.0, preferred, &cam).expect("400x400 slab anchor must remain visible when zoomed closely");
        let [fx0, fy0, fx1, fy1] = cam.free_area();
        assert!(
            anchor.0 >= fx0 && anchor.0 <= fx1 && anchor.1 >= fy0 && anchor.1 <= fy1 && (0.0..=1.0).contains(&anchor.2),
            "anchor {anchor:?} outside free_area {fx0}..{fx1}, {fy0}..{fy1}"
        );
    }
}
