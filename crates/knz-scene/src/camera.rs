//! One camera for both 2D and 3D.
//!
//! There is no separate plan view: "2D" is the same rig straight overhead
//! with an orthographic lens, "3D" tilts it and blends the lens to
//! perspective while the focus plane keeps its on-screen size. Selection,
//! route and floor focus therefore stay live through the transition, exactly
//! like the web workbench's dolly-zoom rig.
//!
//! Programmatic moves ease out over [`FLY_DURATION_S`] with Kanizu's
//! ease-out-quart curve, restarting from wherever the view is whenever the
//! goal changes. Following a moving subject ([`Camera::follow`]) is not a
//! string of such moves: the focus and the bearing chase their goal with a
//! critically damped spring that keeps its speed between updates. A subject
//! far from the view (the first fix after Start, a re-centre, a jump) is
//! reached by one such move of every value together, which hands over to the
//! spring as it lands. Direct
//! manipulation moves the view at once. The lens, the preset angles and the
//! tilt limits are Kanizu's (`crates/kanizu/src/map/view3d/camera.rs` on
//! `dev`).

use knz_core::world::{OriginShift, WorldView};

use crate::math::{spring_step, vec3, wrap_angle, Aabb, Mat4, Ray, Vec3};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ViewMode {
    /// Top-down, north-up, orthographic.
    #[default]
    Plan2d,
    /// Oblique three-quarter perspective.
    Oblique3d,
}

/// Tilt from vertical in the 3D preset, radians (Kanizu's `ISO_POLAR`).
pub const TILT_3D: f32 = 0.98;
/// Bearing of the 3D preset: a three-quarter view. Kanizu's
/// `ISO_AZIMUTH_WIDE` is `0.42` clockwise; this rig turns counter-clockwise.
pub const AZIMUTH_3D: f32 = -0.42;
/// Kanizu's `MAX_POLAR`.
pub const MAX_TILT: f32 = 1.45;
/// Kanizu's `MIN_POLAR`: 3D may look all but straight down.
pub const MIN_TILT_3D: f32 = 0.02;
pub const MIN_SPAN_M: f32 = 14.0;
/// Vertical field of view of the perspective lens: Kanizu's architectural
/// telephoto (`FOV_Y_DEG = 24`).
pub const FOV_Y_RAD: f32 = 24.0 * std::f32::consts::PI / 180.0;
/// How long a programmatic move takes (Kanizu's `POINTER_FLY_DURATION`).
pub const FLY_DURATION_S: f32 = 0.65;
/// Stiffness of the follow spring, rad/s. Low enough that position fixes a
/// second apart blend into a steady glide; it trails a subject walking at a
/// steady pace by `2 / FOLLOW_OMEGA` seconds of its walk.
pub const FOLLOW_OMEGA: f32 = 2.5;
/// A rig value this close to its goal has arrived.
const SETTLED: f32 = 1e-3;
/// A followed subject this close to the edge of the area the padding leaves
/// free, in points, or past it, is out of the spring's reach: it would glide
/// in for seconds, the dot at the edge of the screen or off it.
const FAR_MARGIN_PT: f32 = 24.0;
/// A goal elevation this far from the view's, in metres, is another storey.
const FAR_ELEVATION_M: f32 = 1.0;
/// A pick ray falling less steeply than this (sine of its angle to the
/// focus plane, ~1°) has no usable intersection with it.
const GRAZING_SLOPE: f32 = 0.02;
/// The smallest and the largest pinch factor one [`Camera::gesture`] step
/// may carry. The whole zoom range of a station is a few hundred to one, so
/// a factor outside this is not a pinch, and near the ends of `f32` it has
/// no finite reciprocal.
pub const MIN_ZOOM_STEP: f32 = 1.0e-4;
pub const MAX_ZOOM_STEP: f32 = 1.0e4;

/// The camera's degrees of freedom.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rig {
    /// Focus point east, metres.
    pub x: f32,
    /// Focus point north, metres.
    pub n: f32,
    /// Focus elevation in real metres (before floor explosion).
    pub y_m: f32,
    /// Metres visible across the viewport height at the focus plane.
    pub span: f32,
    /// Bearing, radians; `0` looks north.
    pub azimuth: f32,
    /// Tilt from vertical, radians; `0` looks straight down.
    pub tilt: f32,
    /// `0` = orthographic, `1` = perspective.
    pub lens: f32,
    /// Where the focus shows, as an offset from the viewport's centre in
    /// points: the projection's principal point. A framed or followed view
    /// puts it at the centre of the area the padding leaves free.
    pub shift_x: f32,
    pub shift_y: f32,
}

impl Rig {
    const ZERO: Self = Self { x: 0.0, n: 0.0, y_m: 0.0, span: 0.0, azimuth: 0.0, tilt: 0.0, lens: 0.0, shift_x: 0.0, shift_y: 0.0 };

    pub(crate) fn world_view(self) -> WorldView {
        WorldView {
            focus_enu: [self.x, self.n, self.y_m].map(f64::from),
            span_m: self.span.into(),
            bearing_rad: self.azimuth.into(),
            tilt_rad: self.tilt.into(),
        }
    }

    fn set_world_view(&mut self, view: WorldView) {
        [self.x, self.n, self.y_m] = view.focus_enu.map(|v| v as f32);
        self.azimuth = view.bearing_rad as f32;
        self.span = view.span_m as f32;
        self.tilt = view.tilt_rad as f32;
    }

    fn fields(&mut self) -> [&mut f32; 9] {
        [&mut self.x, &mut self.n, &mut self.y_m, &mut self.span, &mut self.azimuth, &mut self.tilt, &mut self.lens, &mut self.shift_x, &mut self.shift_y]
    }

    fn values(&self) -> [f32; 9] {
        [self.x, self.n, self.y_m, self.span, self.azimuth, self.tilt, self.lens, self.shift_x, self.shift_y]
    }
}

/// Indices into [`Rig::fields`].
const X: usize = 0;
const N: usize = 1;
const SPAN: usize = 3;
const AZIMUTH: usize = 4;
const TILT: usize = 5;
const LENS: usize = 6;
const SHIFT_X: usize = 7;
const SHIFT_Y: usize = 8;

/// Kanizu's camera easing (`CameraTween::sample`): ease-out quart.
pub fn ease_out_quart(u: f32) -> f32 {
    1.0 - (1.0 - u.clamp(0.0, 1.0)).powi(4)
}

/// The move under way: from where the view was when the goal last changed
/// to that goal, with the bearing unwrapped the short way round.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Tween {
    from: Rig,
    to: Rig,
    /// The goal this move was started for; a different goal starts a new one.
    aim: Rig,
    elapsed: f32,
    duration: f32,
}

impl Tween {
    fn at_rest(rig: Rig) -> Self {
        Self { from: rig, to: rig, aim: rig, elapsed: FLY_DURATION_S, duration: FLY_DURATION_S }
    }

    /// How fast the move is carrying one rig value, per second.
    fn velocity(&self, field: usize) -> f32 {
        let u = self.elapsed / self.duration;
        if u >= 1.0 {
            return 0.0;
        }
        (self.to.values()[field] - self.from.values()[field]) * 4.0 * (1.0 - u.max(0.0)).powi(3) / self.duration
    }
}

/// The drawable area a station is shown in.
///
/// A swapchain is sized in physical pixels; everything a person points at or
/// reads — gestures, taps, label boxes, framing margins, zoom tiers — is in
/// logical points (`pt` on iOS, `dp` on Android), so the same station looks
/// and behaves the same at 1×, 2× and 3×. The four paddings are the points
/// covered by chrome on each edge (a status bar, a bottom sheet): framing
/// keeps its subject inside what is left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub width_px: u32,
    pub height_px: u32,
    /// Physical pixels per logical point.
    pub scale_factor: f32,
    pub pad_top_pt: f32,
    pub pad_right_pt: f32,
    pub pad_bottom_pt: f32,
    pub pad_left_pt: f32,
}

impl Viewport {
    /// The coarsest density taken: 20 logical points to the pixel.
    pub const MIN_SCALE_FACTOR: f32 = 0.05;
    /// The finest density taken; phones ship at 1 to 4.
    pub const MAX_SCALE_FACTOR: f32 = 64.0;
    /// The longest side taken, and the widest padding, in logical points.
    /// Everything sized by the view — the label grid, the framing margins —
    /// is bounded by it.
    pub const MAX_SIZE_PT: f32 = 65_536.0;

    /// `width_px` × `height_px` at one pixel per point, with no padding.
    pub fn new(width_px: u32, height_px: u32) -> Self {
        Self { width_px, height_px, scale_factor: 1.0, pad_top_pt: 0.0, pad_right_pt: 0.0, pad_bottom_pt: 0.0, pad_left_pt: 0.0 }
    }

    pub fn with_scale_factor(self, scale_factor: f32) -> Self {
        Self { scale_factor, ..self }
    }

    pub fn with_padding_pt(self, top: f32, right: f32, bottom: f32, left: f32) -> Self {
        Self { pad_top_pt: top, pad_right_pt: right, pad_bottom_pt: bottom, pad_left_pt: left, ..self }
    }

    /// A scale within [`MIN_SCALE_FACTOR`](Self::MIN_SCALE_FACTOR) to
    /// [`MAX_SCALE_FACTOR`](Self::MAX_SCALE_FACTOR), a size of at most
    /// [`MAX_SIZE_PT`](Self::MAX_SIZE_PT) points a side, and paddings from
    /// zero to that many points. A zero width or height is valid (a view
    /// before layout) and counts as one pixel. Anything else — a NaN, a
    /// density of `1e-38`, four thousand million pixels across — would turn
    /// into non-finite view matrices or an allocation sized by the caller.
    pub fn is_valid(&self) -> bool {
        // `contains` is false for a NaN.
        (Self::MIN_SCALE_FACTOR..=Self::MAX_SCALE_FACTOR).contains(&self.scale_factor)
            && self.size_pt().iter().all(|side| side.is_finite() && *side <= Self::MAX_SIZE_PT)
            && self.padding_pt().iter().all(|pad| (0.0..=Self::MAX_SIZE_PT).contains(pad))
    }

    /// Size in logical points.
    pub fn size_pt(&self) -> [f32; 2] {
        [self.width_px.max(1) as f32 / self.scale_factor, self.height_px.max(1) as f32 / self.scale_factor]
    }

    /// `[top, right, bottom, left]`.
    pub fn padding_pt(&self) -> [f32; 4] {
        [self.pad_top_pt, self.pad_right_pt, self.pad_bottom_pt, self.pad_left_pt]
    }
}

/// Controls floating over the map, each `[x0, y0, x1, y1]` in the points of
/// the viewport its padding is given in: a floor rail, a 2D/3D button, a
/// re-centre button. Unlike padding they cover part of an edge, not the
/// whole of it. No label is drawn under one, and framing keeps clear of the
/// ones that stand at an edge of the free area (see [`clear_area`]).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Obstacles {
    rects: [[f32; 4]; Obstacles::MAX],
    len: usize,
}

impl Obstacles {
    /// The most rectangles taken: the shells float three or four controls.
    pub const MAX: usize = 8;

    /// Rectangles `[x0, y0, x1, y1]`. `None` for more than [`MAX`](Self::MAX)
    /// of them, or for one that is not finite, is inside out, or reaches
    /// further than [`Viewport::MAX_SIZE_PT`] from the origin.
    pub fn new(rects: &[[f32; 4]]) -> Option<Self> {
        let limit = Viewport::MAX_SIZE_PT;
        let valid = |r: &[f32; 4]| r.iter().all(|v| (-limit..=limit).contains(v)) && r[0] <= r[2] && r[1] <= r[3];
        if rects.len() > Self::MAX || !rects.iter().all(valid) {
            return None;
        }
        let mut out = Self::default();
        out.rects[..rects.len()].copy_from_slice(rects);
        out.len = rects.len();
        Some(out)
    }

    pub fn rects(&self) -> &[[f32; 4]] {
        &self.rects[..self.len]
    }
}

/// Everything a backend or a picker needs about the view for one frame.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CameraSnapshot {
    pub view: Mat4,
    pub proj: Mat4,
    pub view_proj: Mat4,
    pub inv_view_proj: Mat4,
    pub eye: Vec3,
    pub target: Vec3,
    /// Viewport size in logical points.
    pub viewport: [f32; 2],
    /// Points covered by chrome: `[top, right, bottom, left]`.
    pub padding: [f32; 4],
    /// Controls floating over the view.
    pub obstacles: Obstacles,
    pub near: f32,
    pub far: f32,
    pub rig: Rig,
}

/// A point projected to the viewport.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Projected {
    /// Points from the left edge.
    pub x: f32,
    /// Points from the top edge.
    pub y: f32,
    /// Normalised depth `0..1` (smaller is nearer).
    pub depth: f32,
    /// In front of the near plane and before the far plane.
    pub in_depth_range: bool,
}

impl CameraSnapshot {
    pub fn project(&self, world: Vec3) -> Projected {
        let [x, y, z, w] = self.view_proj.project(world);
        let inv = if w.abs() > 1e-12 { 1.0 / w } else { 0.0 };
        let depth = z * inv;
        Projected {
            x: (x * inv * 0.5 + 0.5) * self.viewport[0],
            y: (0.5 - y * inv * 0.5) * self.viewport[1],
            depth,
            in_depth_range: w > 0.0 && (0.0..=1.0).contains(&depth),
        }
    }

    /// The pick ray through a point of the viewport. `t = 0` is on the near plane, `t = 1` on the far plane.
    pub fn screen_ray(&self, px: f32, py: f32) -> Ray {
        let ndc_x = px / self.viewport[0] * 2.0 - 1.0;
        let ndc_y = 1.0 - py / self.viewport[1] * 2.0;
        let near = self.inv_view_proj.transform_point_divide(vec3(ndc_x, ndc_y, 0.0));
        let far = self.inv_view_proj.transform_point_divide(vec3(ndc_x, ndc_y, 1.0));
        Ray::new(near, far - near)
    }

    /// Metres one logical point covers at the focus plane.
    pub fn metres_per_point(&self) -> f32 {
        self.rig.span / self.viewport[1]
    }

    /// The area the padding leaves free, `[x0, y0, x1, y1]` in points. See [`free_area`].
    pub fn free_area(&self) -> [f32; 4] {
        free_area(self.viewport, self.padding)
    }
}

/// The area `padding` (`[top, right, bottom, left]`) leaves free of a
/// `viewport` (`[width, height]`), `[x0, y0, x1, y1]` in points. Padding that
/// leaves no width, or no height, is taken as none across that axis: the
/// chrome then covers the whole view, and the whole view is all there is to
/// frame into.
pub fn free_area(viewport: [f32; 2], padding: [f32; 4]) -> [f32; 4] {
    let [w, h] = viewport;
    let [top, right, bottom, left] = padding;
    let (x0, x1) = if w - right > left { (left, w - right) } else { (0.0, w) };
    let (y0, y1) = if h - bottom > top { (top, h - bottom) } else { (0.0, h) };
    [x0, y0, x1, y1]
}

/// A control this close to an edge of the free area, in points, stands at
/// that edge: the shells inset theirs 8 to 16 pt from the screen's edge.
pub const EDGE_REACH_PT: f32 = 24.0;

/// The rectangle of the free area `free` (`[x0, y0, x1, y1]`) to fit
/// `content` (`[width, height]`, in any unit) into, `margin` points inside
/// it, clear of the `obstacles` that stand at an edge of the free area.
///
/// The rule: an obstacle within [`EDGE_REACH_PT`] of an edge is chrome along
/// part of that edge, and the content keeps to one side of it — beside it,
/// or in the band above or below it — whichever lets the content show
/// largest, and of equals the larger rectangle. So a floor rail down the
/// right edge narrows the frame only where the content would reach under
/// it: a wide station goes below the rail at the full width, a tall one
/// beside it. An obstacle out in the free area is left to the labels (they
/// are not drawn under it); framing ignores it.
pub fn clear_area(free: [f32; 4], obstacles: &[[f32; 4]], content: [f32; 2], margin: f32) -> [f32; 4] {
    let [fx0, fy0, fx1, fy1] = free;
    let mut edge = [[0.0f32; 4]; Obstacles::MAX];
    let mut n = 0;
    for o in obstacles.iter().take(Obstacles::MAX) {
        let clipped = [o[0].max(fx0), o[1].max(fy0), o[2].min(fx1), o[3].min(fy1)];
        let inside = clipped[0] < clipped[2] && clipped[1] < clipped[3];
        let at_edge =
            clipped[0] <= fx0 + EDGE_REACH_PT || clipped[2] >= fx1 - EDGE_REACH_PT || clipped[1] <= fy0 + EDGE_REACH_PT || clipped[3] >= fy1 - EDGE_REACH_PT;
        if inside && at_edge {
            edge[n] = clipped;
            n += 1;
        }
    }
    // Points of content per point of rectangle the fit needs (smaller is larger on screen), then the area.
    let score = |r: [f32; 4]| {
        let (w, h) = (r[2] - r[0] - margin * 2.0, r[3] - r[1] - margin * 2.0);
        (w > 0.0 && h > 0.0).then(|| ((content[0] / w).max(content[1] / h), -(r[2] - r[0]) * (r[3] - r[1])))
    };
    let mut best: Option<((f32, f32), [f32; 4])> = None;
    // At most four sides for each of eight obstacles: 65 536 rectangles, a millisecond at worst.
    fn split(rect: [f32; 4], obstacles: &[[f32; 4]], visit: &mut dyn FnMut([f32; 4])) {
        let Some((o, rest)) = obstacles.split_first() else { return visit(rect) };
        if !(o[0] < rect[2] && o[2] > rect[0] && o[1] < rect[3] && o[3] > rect[1]) {
            return split(rect, rest, visit);
        }
        let [x0, y0, x1, y1] = rect;
        for side in [[x0, y0, o[0], y1], [o[2], y0, x1, y1], [x0, y0, x1, o[1]], [x0, o[3], x1, y1]] {
            if side[0] < side[2] && side[1] < side[3] {
                split(side, rest, visit);
            }
        }
    }
    split(free, &edge[..n], &mut |rect| {
        if let Some(s) = score(rect) {
            if best.is_none_or(|(b, _)| s.0 < b.0 || (s.0 == b.0 && s.1 < b.1)) {
                best = Some((s, rect));
            }
        }
    });
    best.map_or(free, |(_, rect)| rect)
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FrameOptions {
    /// Never zoom in further than this many metres across the viewport height.
    pub min_span: Option<f32>,
    /// Points kept free around the framed points, inside the viewport padding.
    pub margin_pt: Option<f32>,
}

#[derive(Debug, Clone)]
pub struct Camera {
    cur: Rig,
    goal: Rig,
    tween: Tween,
    /// Rig values driven by the follow spring instead of the tween, the
    /// spring's own position and its velocity. The view shows the spring
    /// itself, except during a catch-up.
    chase: [bool; 9],
    spring: Rig,
    vel: Rig,
    /// The followed values are easing from where the tween started towards
    /// the spring, on the tween's schedule: one move of the whole view to a
    /// subject that was far away.
    catch_up: bool,
    mode: ViewMode,
    /// Logical points.
    viewport: [f32; 2],
    /// Points covered by chrome: `[top, right, bottom, left]`.
    padding: [f32; 4],
    obstacles: Obstacles,
    /// The view is framed or follows a subject: the focus shows at the
    /// centre of the free area, and a new padding eases it there. Otherwise
    /// the picture stays where it is when the padding changes.
    centred: bool,
    /// Station footprint `[x0, n0, x1, n1]` the focus point is kept near.
    bounds: [f32; 4],
    /// The most metres shown across the viewport's shorter side.
    max_span: f32,
    world: bool,
    /// Direct input also takes over a world flight, which has its own clock.
    pub(crate) interaction: u64,
    /// Centre and half-extent of the station (explode factor 1), for the clip planes.
    scene_center: Vec3,
    scene_half: Vec3,
    /// Look-ahead lead of a followed view, as a fraction of the free area's
    /// height: the focus shows this far below the free area's centre, leaving
    /// the sightline ahead (up the screen) open. Set by the nav camera
    /// director ([`crate::nav_camera`]); `0` elsewhere.
    lead: f32,
    /// Duration for the next programmatic tween, seconds (resets to [`FLY_DURATION_S`] once consumed).
    next_duration: f32,
}

impl Camera {
    /// A camera over `width` × `height` logical points.
    pub fn new(width: u32, height: u32) -> Self {
        let rig = Rig { span: 120.0, ..Rig::ZERO };
        Self {
            cur: rig,
            goal: rig,
            tween: Tween::at_rest(rig),
            chase: [false; 9],
            spring: rig,
            vel: Rig::ZERO,
            catch_up: false,
            mode: ViewMode::Plan2d,
            viewport: [width.max(1) as f32, height.max(1) as f32],
            padding: [0.0; 4],
            obstacles: Obstacles::default(),
            centred: false,
            bounds: [-50.0, -50.0, 50.0, 50.0],
            max_span: 400.0,
            world: false,
            interaction: 0,
            scene_center: Vec3::ZERO,
            scene_half: vec3(140.0, 20.0, 140.0),
            lead: 0.0,
            next_duration: FLY_DURATION_S,
        }
    }

    /// Adopts the size in points and the padding. An invalid viewport
    /// (see [`Viewport::is_valid`]) changes nothing and returns false.
    ///
    /// The zoom-out limit depends on the shape of the view: a view turned
    /// from portrait to landscape while zoomed out past the new limit eases
    /// in to it.
    pub fn set_viewport(&mut self, viewport: Viewport) -> bool {
        if !viewport.is_valid() {
            return false;
        }
        let resized = self.viewport != viewport.size_pt();
        self.viewport = viewport.size_pt();
        self.padding = viewport.padding_pt();
        // A new padding alone leaves a zoom the user took beyond the limit alone.
        if resized {
            self.goal.span = self.clamp_span(self.goal.span);
        }
        if self.centred {
            self.centre_on_free_area();
        }
        true
    }

    /// Aims the projection's principal point at the centre of the free area,
    /// where the focus then shows; see [`Rig::shift_x`].
    pub fn centre_on_free_area(&mut self) {
        self.centred = true;
        let [x, y] = self.free_centre_offset();
        let [_, y0, _, y1] = free_area(self.viewport, self.padding);
        [self.goal.shift_x, self.goal.shift_y] = [x, y + self.lead * (y1 - y0)];
    }

    /// Shows a followed focus `fraction` of the free area's height below its
    /// centre ([`Rig::shift_y`]), so a traveller looking up the screen sees
    /// more of the way ahead. A view that is not centred keeps its shift
    /// until it is framed or follows again. Clamped to `0..=0.3`.
    pub fn set_follow_lead(&mut self, fraction: f32) {
        let fraction = if fraction.is_finite() { fraction.clamp(0.0, 0.3) } else { 0.0 };
        if fraction == self.lead {
            return;
        }
        self.lead = fraction;
        if self.centred {
            self.centre_on_free_area();
        }
    }

    /// The look-ahead lead in force; see [`set_follow_lead`](Self::set_follow_lead).
    pub fn follow_lead(&self) -> f32 {
        self.lead
    }

    /// The focus chases a moving subject ([`follow`](Self::follow)) and is
    /// kept at the free area's centre: no gesture has taken the view over
    /// since the last follow.
    pub fn is_following(&self) -> bool {
        self.centred && (self.chase[X] || self.chase[N])
    }

    /// The bearing chases a moving subject's heading (heading-up).
    pub fn is_following_bearing(&self) -> bool {
        self.chase[AZIMUTH]
    }

    /// Stops chasing a heading: the bearing eases to its last goal and stays
    /// there (north-up or fixed-bearing follow).
    pub fn release_bearing(&mut self) {
        self.release(AZIMUTH);
    }

    /// Size in logical points.
    pub fn viewport(&self) -> [f32; 2] {
        self.viewport
    }

    /// Adopts the controls floating over the view; returns whether they changed.
    pub fn set_obstacles(&mut self, obstacles: Obstacles) -> bool {
        let changed = self.obstacles != obstacles;
        self.obstacles = obstacles;
        changed
    }

    pub fn obstacles(&self) -> &Obstacles {
        &self.obstacles
    }

    /// Leaves the focus where it shows now when the padding changes, rather
    /// than at the centre of the free area: the view is the user's, or a
    /// camera command's, until it is framed or follows a subject again.
    pub fn release_centre(&mut self) {
        self.centred = false;
    }

    /// Direct manipulation takes the view over: the focus is no longer kept
    /// at the free area's centre, and a shift still easing there stops where
    /// it is, so the map stays under the finger.
    fn take_over(&mut self) {
        self.interaction = self.interaction.wrapping_add(1);
        self.centred = false;
        (self.goal.shift_x, self.goal.shift_y) = (self.cur.shift_x, self.cur.shift_y);
        self.hold(SHIFT_X);
        self.hold(SHIFT_Y);
    }

    /// Centre of the area the padding leaves free, as an offset from the
    /// viewport centre in points.
    fn free_centre_offset(&self) -> [f32; 2] {
        let [x0, y0, x1, y1] = free_area(self.viewport, self.padding);
        [(x0 + x1 - self.viewport[0]) * 0.5, (y0 + y1 - self.viewport[1]) * 0.5]
    }

    /// A world map must be able to leave the station even while its package is mounted.
    pub(crate) fn enable_world(&mut self) {
        self.world = true;
        self.set_scene_bounds(&Aabb::EMPTY);
    }

    pub(crate) fn rebase(&mut self, shift: OriginShift) {
        let mut velocity = [self.vel.x as f64, self.vel.n as f64];
        let rigs = [&mut self.cur, &mut self.goal, &mut self.tween.from, &mut self.tween.to, &mut self.tween.aim, &mut self.spring];
        let mut views = rigs.each_ref().map(|rig| rig.world_view());
        shift.rebase_camera(&mut views, &mut velocity);
        for (rig, view) in rigs.into_iter().zip(views) {
            rig.set_world_view(view);
        }
        [self.vel.x, self.vel.n] = velocity.map(|v| v as f32);
    }

    /// A path sample becomes the entire camera state. Direct manipulation can
    /// take over at this exact frame, without a residual tween or spring.
    pub(crate) fn show_world_view(&mut self, view: WorldView) {
        self.chase = [false; 9];
        self.goal = self.cur;
        self.goal.set_world_view(view);
        self.goal.lens = crate::blend::lens(crate::blend::tau_from_tilt(self.goal.tilt));
        self.mode = if self.goal.tilt > 0. { ViewMode::Oblique3d } else { ViewMode::Plan2d };
        self.snap();
    }

    /// Adopts the station's world bounds: pan limits, zoom limit, clip range.
    pub fn set_scene_bounds(&mut self, bounds: &Aabb) {
        if self.world {
            self.bounds = [-100_000., -100_000., 100_000., 100_000.];
        } else if !bounds.is_empty() {
            // World z is -north.
            self.bounds = [bounds.min.x, -bounds.max.z, bounds.max.x, -bounds.min.z];
        }
        if !bounds.is_empty() {
            let e = bounds.extent();
            self.max_span = (e.x.max(e.z) * 2.4).max(400.0);
        }
        self.set_clip_bounds(bounds);
    }

    // Neighbouring tiles affect the clip planes, not the station's framing limit.
    pub(crate) fn set_clip_bounds(&mut self, bounds: &Aabb) {
        if bounds.is_empty() {
            self.scene_center = Vec3::ZERO;
            self.scene_half = vec3(140.0, 20.0, 140.0);
            return;
        }
        self.scene_center = (bounds.min + bounds.max) * 0.5;
        self.scene_half = bounds.extent() * 0.5;
    }

    pub fn mode(&self) -> ViewMode {
        self.mode
    }

    pub fn rig(&self) -> Rig {
        self.cur
    }

    pub fn goal(&self) -> Rig {
        self.goal
    }

    /// Switches between the plan and the oblique preset; the motion is animated.
    pub fn set_mode(&mut self, mode: ViewMode) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.release(AZIMUTH);
        match mode {
            ViewMode::Plan2d => {
                self.goal.tilt = 0.0;
                self.goal.lens = 0.0;
                self.goal.azimuth = 0.0;
            }
            ViewMode::Oblique3d => {
                self.goal.tilt = TILT_3D;
                self.goal.lens = 1.0;
                if self.cur.azimuth.abs() < 0.08 {
                    self.goal.azimuth = AZIMUTH_3D;
                }
            }
        }
    }

    /// The span (metres across the viewport's height) is at most
    /// [`max_span`](Self::max_span) across the shorter side: a portrait phone
    /// may zoom out as far across as a landscape screen, and frame as wide a
    /// station.
    fn clamp_span(&self, span: f32) -> f32 {
        span.clamp(MIN_SPAN_M, self.widest_span())
    }

    fn widest_span(&self) -> f32 {
        let limit = if self.world { 120_000. } else { self.max_span };
        limit * (self.viewport[1] / self.viewport[0]).max(1.0)
    }

    /// Pulls the goal focus back inside the station (plus a margin). Internal
    /// framing may aim past that margin on purpose (to clear a bottom sheet),
    /// so only untrusted callers such as the C ABI apply this after `fly_to`.
    pub fn clamp_target(&mut self) {
        let [x0, n0, x1, n1] = self.bounds;
        let m = ((x1 - x0).max(n1 - n0) * 0.1).max(20.0);
        self.goal.x = self.goal.x.clamp(x0 - m, x1 + m);
        self.goal.n = self.goal.n.clamp(n0 - m, n1 + m);
    }

    /// Overrides the ease duration of the next programmatic move, seconds.
    pub fn set_next_fly_duration_s(&mut self, duration_s: f32) {
        if duration_s.is_finite() {
            self.next_duration = duration_s.clamp(0.05, 5.0);
        }
    }

    /// Animates towards any subset of the rig. A non-finite value is ignored.
    pub fn fly_to(&mut self, x: Option<f32>, n: Option<f32>, y_m: Option<f32>, span: Option<f32>, azimuth: Option<f32>, tilt: Option<f32>) {
        let before = self.goal;
        let finite = |v: Option<f32>| v.filter(|v| v.is_finite());
        let (x, n, y_m, span, azimuth, tilt) = (finite(x), finite(n), finite(y_m), finite(span), finite(azimuth), finite(tilt));
        for (field, value) in [(X, x), (N, n), (AZIMUTH, azimuth)] {
            if value.is_some() {
                self.release(field);
            }
        }
        if let Some(v) = x {
            self.goal.x = v;
        }
        if let Some(v) = n {
            self.goal.n = v;
        }
        if let Some(v) = y_m {
            self.goal.y_m = v;
        }
        if let Some(v) = span {
            self.goal.span = self.clamp_span(v);
        }
        if let Some(v) = azimuth {
            self.goal.azimuth = v;
        }
        if let Some(v) = tilt {
            let next_tilt = v.clamp(0.0, MAX_TILT);
            self.goal.tilt = next_tilt;
            self.goal.lens = crate::blend::lens(crate::blend::tau_from_tilt(next_tilt));
            self.mode = if next_tilt > 0.0 { ViewMode::Oblique3d } else { ViewMode::Plan2d };
        }
        if self.goal == before {
            self.next_duration = FLY_DURATION_S;
        }
    }

    /// Keeps a moving subject in view, such as a traveller whose position
    /// fixes arrive every frame or once a second: the focus `(x, n)` and the
    /// bearing chase their goal with a critically damped spring
    /// ([`FOLLOW_OMEGA`]) that keeps its speed from one update to the next.
    /// Restarting a [`fly_to`](Self::fly_to) move for each fix would instead
    /// surge at the start of every one of them. A value taken over from a
    /// move under way keeps that move's speed. A subject far from the view
    /// (at the edge of the free area or off it, or on another storey) is
    /// not chased: the next [`tick`](Self::tick) starts one eased move of the
    /// whole view, span and tilt included, that lands on it and hands over to
    /// the spring. A later `fly_to` that names one of these values hands it
    /// back to the tween. A non-finite value is ignored.
    pub fn follow(&mut self, x: Option<f32>, n: Option<f32>, azimuth: Option<f32>) {
        if [x, n].iter().flatten().any(|v| v.is_finite()) {
            self.centre_on_free_area();
        }
        for (field, value) in [(X, x), (N, n), (AZIMUTH, azimuth)] {
            let Some(value) = value.filter(|v| v.is_finite()) else { continue };
            if !self.chase[field] {
                *self.vel.fields()[field] = self.tween.velocity(field);
                *self.spring.fields()[field] = self.cur.values()[field];
                self.chase[field] = true;
            }
            *self.goal.fields()[field] = value;
        }
    }

    /// Hands a rig value the follow spring drives back to the tween, still
    /// where it is: the next goal for it starts a move from there.
    fn release(&mut self, field: usize) {
        if !self.chase[field] {
            return;
        }
        self.chase[field] = false;
        *self.vel.fields()[field] = 0.0;
        let cur = self.cur.values()[field];
        for rig in [&mut self.tween.from, &mut self.tween.to, &mut self.tween.aim] {
            *rig.fields()[field] = cur;
        }
        if self.catch_up && !(self.chase[X] || self.chase[N]) {
            // The subject is no longer followed, so no move is catching up with it: a later follow
            // must be measured afresh. A bearing still followed carries on from where it is shown.
            self.catch_up = false;
            for (i, spring) in self.spring.fields().into_iter().enumerate().filter(|(i, _)| self.chase[*i]) {
                *spring = self.cur.values()[i];
            }
        }
    }

    /// Follows a floor switch: the focus glides to the new floor's elevation.
    pub fn set_focus_elevation(&mut self, y_m: f32) {
        self.goal.y_m = y_m;
    }

    /// Frames world-space points (real metres, before explosion) from the
    /// goal bearing and tilt. `explode` is the explosion factor to frame for.
    pub fn frame_points(&mut self, points: &[Vec3], explode: f32, options: FrameOptions) {
        if points.is_empty() {
            return;
        }
        // A framed view is not a followed one: no look-ahead lead shifts the framing off the free area's centre.
        self.lead = 0.0;
        self.centre_on_free_area();
        let (az, tilt) = (self.goal.azimuth, self.goal.tilt);
        let (sin_a, cos_a) = az.sin_cos();
        let (mut u_lo, mut u_hi, mut v_lo, mut v_hi) = (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY);
        let mut bounds = Aabb::EMPTY;
        for p in points {
            let (east, north, up) = (p.x, -p.z, p.y);
            let u = cos_a * east + sin_a * north;
            let f = -sin_a * east + cos_a * north;
            let v = f * tilt.cos() + up * explode * tilt.sin();
            u_lo = u_lo.min(u);
            u_hi = u_hi.max(u);
            v_lo = v_lo.min(v);
            v_hi = v_hi.max(v);
            bounds.grow(vec3(east, north, up));
        }
        // Focus at the mid elevation, placed so the screen-space extent is
        // centred in the clear part of the free area. The focus shows at the
        // centre of the free area (the projection is shifted there), so only
        // the clear part's offset from it moves the focus.
        let up = bounds.center().z;
        let (u_mid, v_mid) = ((u_lo + u_hi) * 0.5, (v_lo + v_hi) * 0.5);
        let margin = options.margin_pt.unwrap_or_else(|| self.default_margin());
        let free = free_area(self.viewport, self.padding);
        let [x0, y0, x1, y1] = clear_area(free, self.obstacles.rects(), [u_hi - u_lo, v_hi - v_lo], margin);
        // Never more than the clear rectangle: content fitted to more would spill over an obstacle or off the view.
        let fit = |len: f32| if len > margin * 2.0 { len - margin * 2.0 } else { len }.max(1.0);
        let (free_w, free_h) = (fit(x1 - x0), fit(y1 - y0));
        let [off_x, off_y] = [(x0 + x1 - free[0] - free[2]) * 0.5, (y0 + y1 - free[1] - free[3]) * 0.5];
        let span_v = (v_hi - v_lo) / free_h * self.viewport[1];
        let span_h = (u_hi - u_lo) / free_w * self.viewport[1];
        let min_span = options.min_span.unwrap_or(34.0);
        // A nearly full sheet can leave a few points after margins. Indoor
        // framing must not trigger the 900 m LOD exit, even in perspective.
        // Gestures and world flights still have the full world range.
        let frame_limit = if self.world { self.max_span.min(850.) } else { self.widest_span() };
        let span = span_v.max(span_h).max(min_span).clamp(MIN_SPAN_M, frame_limit);
        let mpp = span / self.viewport[1];
        let f_mid = (v_mid + off_y * mpp - up * explode * tilt.sin()) / tilt.cos().max(0.2);
        let u_focus = u_mid - off_x * mpp;
        let (east, north) = (cos_a * u_focus - sin_a * f_mid, sin_a * u_focus + cos_a * f_mid);
        self.fly_to(Some(east), Some(north), Some(up), Some(span), None, None);
        if self.mode != ViewMode::Oblique3d {
            return;
        }
        // Perspective enlarges whatever is nearer than the focus, so the
        // orthographic fit above is only a first guess: refine it against the
        // real projection of the goal pose.
        let (centre_x, centre_y) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
        for _ in 0..4 {
            let mut probe = self.clone();
            probe.cur = probe.goal;
            let snap = probe.snapshot(explode);
            let (mut x0, mut x1, mut y0, mut y1) = (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY);
            for p in points {
                let s = snap.project(vec3(p.x, p.y * explode, p.z));
                x0 = x0.min(s.x);
                x1 = x1.max(s.x);
                y0 = y0.min(s.y);
                y1 = y1.max(s.y);
            }
            if !(x0.is_finite() && y0.is_finite()) {
                break;
            }
            let goal = self.goal;
            let mpp = goal.span / self.viewport[1];
            let du = ((x0 + x1) * 0.5 - centre_x) * mpp;
            let df = -((y0 + y1) * 0.5 - centre_y) * mpp / tilt.cos().max(0.2);
            let scale = ((x1 - x0) / free_w).max((y1 - y0) / free_h).clamp(0.25, 4.0);
            self.fly_to(
                Some(goal.x + cos_a * du - sin_a * df),
                Some(goal.n + sin_a * du + cos_a * df),
                None,
                Some((goal.span * scale).max(min_span).min(frame_limit)),
                None,
                None,
            );
        }
    }

    /// Points kept free around framed points by default: 56, less on a
    /// narrow view, where 56 either side would leave a phone a station two
    /// thirds of its width.
    fn default_margin(&self) -> f32 {
        (self.viewport[0] * 0.06).min(56.0)
    }

    /// Direct manipulation: rotate by `d_azimuth`, tilt by `d_tilt`.
    /// Tilting up from 2D smoothly enters 3D tilt; tilting down toward `0°`
    /// keeps the lens coupled to tilt via [`crate::blend::lens`]. Call
    /// [`end_tilt_gesture`](Self::end_tilt_gesture) on release to snap pitch
    /// `< 8°` back to exact `0.0` 2D ortho.
    pub fn orbit(&mut self, d_azimuth: f32, d_tilt: f32) {
        if !d_azimuth.is_finite() || !d_tilt.is_finite() {
            return;
        }
        self.take_over();
        // Only what the gesture moves leaves the move under way.
        if d_azimuth != 0.0 {
            self.cur.azimuth = wrap_angle(self.cur.azimuth + d_azimuth);
            self.goal.azimuth = self.cur.azimuth;
            self.hold(AZIMUTH);
        }
        if d_tilt != 0.0 && (self.mode == ViewMode::Oblique3d || d_tilt > 0.0) {
            let next_tilt = (self.cur.tilt + d_tilt).clamp(0.0, MAX_TILT);
            if next_tilt > 0.0 {
                self.mode = ViewMode::Oblique3d;
            }
            self.cur.tilt = next_tilt;
            self.goal.tilt = next_tilt;
            self.hold(TILT);
            let next_lens = crate::blend::lens(crate::blend::tau_from_tilt(next_tilt));
            self.cur.lens = next_lens;
            self.goal.lens = next_lens;
            self.hold(LENS);
        }
    }

    /// Finalises a tilt gesture. If pitch is below `8°`
    /// ([`crate::blend::SNAP_TO_2D_RAD`]), smoothly eases back to exact `0.0`
    /// 2D ortho (`ViewMode::Plan2d`) while keeping the current bearing.
    /// Returns `true` when the snap to 2D ortho was triggered.
    pub fn end_tilt_gesture(&mut self) -> bool {
        if crate::blend::should_snap_to_2d(self.cur.tilt) && (self.mode == ViewMode::Oblique3d || self.cur.tilt > 0.0 || self.cur.lens > 0.0) {
            self.mode = ViewMode::Plan2d;
            self.goal.tilt = 0.0;
            self.goal.lens = 0.0;
            return true;
        }
        false
    }

    /// Takes one rig value out of the move under way: it stays where direct
    /// manipulation put it, and the rest of the move carries on undisturbed,
    /// on its original schedule. A gesture during a [`fly_to`](Self::fly_to)
    /// therefore cancels the part of the move it touches (a drag the focus,
    /// a twist the bearing, a pinch the zoom) and nothing else.
    fn hold(&mut self, field: usize) {
        let (cur, goal) = (self.cur.values()[field], self.goal.values()[field]);
        *self.tween.from.fields()[field] = cur;
        *self.tween.to.fields()[field] = cur;
        *self.tween.aim.fields()[field] = goal;
        *self.spring.fields()[field] = cur;
        *self.vel.fields()[field] = 0.0;
    }

    /// Runs one step of direct manipulation and keeps what it did only if
    /// every value of the rig came out finite. A finite input can still
    /// overflow on the way (a drag of `3e38` points, times metres per point):
    /// such a step is undone whole, and the view stays where it was.
    fn checked(&mut self, step: impl FnOnce(&mut Self)) {
        let before = (self.cur, self.goal, self.tween, self.spring, self.vel, self.mode);
        step(self);
        let finite = |rig: &Rig| rig.values().iter().all(|v| v.is_finite());
        if ![self.cur, self.goal, self.tween.from, self.tween.to, self.spring, self.vel].iter().all(finite) {
            (self.cur, self.goal, self.tween, self.spring, self.vel, self.mode) = before;
        }
    }

    /// One step of a touch gesture, all of it in logical points and radians:
    /// drag by `(pan_dx, pan_dy)`, pinch by `zoom` about the centroid
    /// `(cx, cy)` (`> 1` zooms in, `1` leaves the zoom alone), twist by
    /// `d_azimuth` and tilt by `d_tilt`. A step is ignored whole when any
    /// value is not finite, when `zoom` is outside
    /// [`MIN_ZOOM_STEP`]`..=`[`MAX_ZOOM_STEP`], or when applying it would
    /// leave the rig with a value that is not finite.
    #[allow(clippy::too_many_arguments)]
    pub fn gesture(&mut self, cx: f32, cy: f32, pan_dx: f32, pan_dy: f32, zoom: f32, d_azimuth: f32, d_tilt: f32) {
        // The range also keeps `1.0 / zoom` finite: a subnormal zoom has no reciprocal.
        if ![cx, cy, pan_dx, pan_dy, zoom, d_azimuth, d_tilt].iter().all(|v| v.is_finite()) || !(MIN_ZOOM_STEP..=MAX_ZOOM_STEP).contains(&zoom) {
            return;
        }
        self.take_over();
        self.checked(|camera| {
            // The unchecked halves: one that goes wrong must take the whole step with it, not only itself.
            if pan_dx != 0.0 || pan_dy != 0.0 {
                camera.pan_unchecked(pan_dx, pan_dy);
            }
            if zoom != 1.0 {
                camera.zoom_unchecked(1.0 / zoom, cx, cy);
            }
            if d_azimuth != 0.0 || d_tilt != 0.0 {
                camera.orbit(d_azimuth, d_tilt);
            }
        });
    }

    /// Direct manipulation: drag the map by a screen-space delta in points.
    /// A delta that is not finite, or too large to place the focus at a
    /// finite point, is ignored.
    pub fn pan_points(&mut self, dx: f32, dy: f32) {
        if !(dx.is_finite() && dy.is_finite()) {
            return;
        }
        self.take_over();
        self.checked(|camera| camera.pan_unchecked(dx, dy));
    }

    /// A drag takes over the focus from where the view is now: a move under
    /// way stops going anywhere else.
    fn pan_unchecked(&mut self, dx: f32, dy: f32) {
        let mpp = self.cur.span / self.viewport[1];
        let (sin_a, cos_a) = self.cur.azimuth.sin_cos();
        let forward = dy * mpp / self.cur.tilt.cos().max(0.35);
        let right = -dx * mpp;
        self.goal.x = self.cur.x + right * cos_a - forward * sin_a;
        self.goal.n = self.cur.n + right * sin_a + forward * cos_a;
        self.clamp_target();
        self.cur.x = self.goal.x;
        self.cur.n = self.goal.n;
        self.hold(X);
        self.hold(N);
    }

    /// Where the pick ray through point `(px, py)` meets the focus plane, as
    /// `(east, north)`. `None` when the ray runs along the plane or away from
    /// it (a cursor at or above the horizon).
    fn focus_plane_point(&self, px: f32, py: f32) -> Option<[f32; 2]> {
        // Zoom and pan slide the rig along the focus plane, so the explosion factor cancels out.
        let ray = self.snapshot(1.0).screen_ray(px, py);
        let fall = -ray.dir.y;
        let hit = ray.at((ray.origin.y - self.cur.y_m) / fall);
        // False for a NaN slope too.
        let steep = fall > GRAZING_SLOPE * ray.dir.length();
        (steep && hit.x.is_finite() && hit.z.is_finite()).then_some([hit.x, -hit.z])
    }

    /// Direct manipulation: zoom by `factor` (`< 1` zooms in) keeping the
    /// focus-plane point under `(px, py)` fixed, whatever the lens. The span
    /// stays within its limits whatever the factor; a factor that is not
    /// positive and finite, or a cursor too far off to keep the focus at a
    /// finite point, is ignored.
    pub fn zoom_about(&mut self, factor: f32, px: f32, py: f32) {
        if !(factor.is_finite() && factor > 0.0 && px.is_finite() && py.is_finite()) {
            return;
        }
        self.take_over();
        self.checked(|camera| camera.zoom_unchecked(factor, px, py));
    }

    fn zoom_unchecked(&mut self, factor: f32, px: f32, py: f32) {
        let before = self.cur.span;
        // A view still beyond the zoom-out limit (one just turned to landscape) zooms in from where it is,
        // never snapping to the limit, and no further out.
        let after = (before * factor).clamp(MIN_SPAN_M, before.max(self.widest_span()));
        if after == before {
            return;
        }
        let pinned = self.focus_plane_point(px, py);
        self.cur.span = after;
        self.goal.span = after;
        self.hold(SPAN);
        match pinned.zip(self.focus_plane_point(px, py)) {
            // Sliding the rig by the drift puts the same point back under the cursor, exactly.
            Some((was, now)) => {
                self.goal.x = self.cur.x + was[0] - now[0];
                self.goal.n = self.cur.n + was[1] - now[1];
                self.clamp_target();
                self.cur.x = self.goal.x;
                self.cur.n = self.goal.n;
                self.hold(X);
                self.hold(N);
            }
            // No point to hold on to: scale about the cursor as a plan would.
            None => {
                // About where the focus shows.
                let (ox, oy) = (px - self.viewport[0] * 0.5 - self.cur.shift_x, py - self.viewport[1] * 0.5 - self.cur.shift_y);
                let k = 1.0 - after / before;
                self.pan_unchecked(-ox * k * (before / after), -oy * k * (before / after));
            }
        }
    }

    /// Animated zoom about the focus point.
    pub fn zoom_by(&mut self, factor: f32) {
        self.interaction = self.interaction.wrapping_add(1);
        self.goal.span = self.clamp_span(self.goal.span * factor);
    }

    pub fn reset_north(&mut self) {
        self.interaction = self.interaction.wrapping_add(1);
        self.release(AZIMUTH);
        self.cur.azimuth = wrap_angle(self.cur.azimuth);
        self.goal.azimuth = if self.mode == ViewMode::Oblique3d { AZIMUTH_3D } else { 0.0 };
    }

    /// Jumps to the goal (reduced motion, first frame).
    pub fn snap(&mut self) {
        self.cur = self.goal;
        self.spring = self.goal;
        self.vel = Rig::ZERO;
        self.catch_up = false;
        self.next_duration = FLY_DURATION_S;
        self.tween = Tween::at_rest(self.goal);
    }

    /// The followed subject is out of the spring's reach: on another storey,
    /// or, seen at the smaller of the current and the goal span, within
    /// [`FAR_MARGIN_PT`] of the edge of the free area or past it. The area
    /// always takes in the focus itself, where a subject the view has caught
    /// up with sits.
    ///
    /// A subject moving at a steady pace leads the spring by `2 / FOLLOW_OMEGA`
    /// seconds of its movement, which is the spring keeping up, not falling
    /// behind: the subject is near when it, or it less that lead (the
    /// spring's velocity times `2 / FOLLOW_OMEGA`), is in the area. A fast
    /// walker under a tall sheet may then lead the dot out of the free area
    /// without setting off a catch-up, whereas a jump, which the spring has
    /// no speed for, does.
    fn subject_is_far(&self) -> bool {
        if !(self.chase[X] || self.chase[N]) {
            return false;
        }
        let (cur, goal) = (&self.cur, &self.goal);
        if (goal.y_m - cur.y_m).abs() > FAR_ELEVATION_M {
            return true;
        }
        let mut probe = self.clone();
        probe.cur.span = cur.span.min(goal.span);
        let snap = probe.snapshot(1.0);
        let [x0, y0, x1, y1] = snap.free_area();
        let (mx, my) = (FAR_MARGIN_PT.min((x1 - x0) * 0.25), FAR_MARGIN_PT.min((y1 - y0) * 0.25));
        // Where the focus shows: the free area's centre once the projection's shift has eased there.
        let [cx, cy] = [self.viewport[0] * 0.5 + cur.shift_x, self.viewport[1] * 0.5 + cur.shift_y];
        let inside = |east: f32, north: f32| {
            let p = snap.project(vec3(east, cur.y_m, -north));
            p.in_depth_range && p.x >= (x0 + mx).min(cx) && p.x <= (x1 - mx).max(cx) && p.y >= (y0 + my).min(cy) && p.y <= (y1 - my).max(cy)
        };
        let lead = 2.0 / FOLLOW_OMEGA;
        !(inside(goal.x, goal.n) || inside(goal.x - self.vel.x * lead, goal.n - self.vel.n * lead))
    }

    /// One eased move of the whole view, from where it is, onto the followed
    /// subject: the spring restarts on the subject itself, at rest, and the
    /// view eases towards it while it tracks later fixes. The move's last
    /// step leaves the view on the spring at the spring's speed.
    fn start_catch_up(&mut self) {
        let goal = self.goal.values();
        for (i, (spring, vel)) in self.spring.fields().into_iter().zip(self.vel.fields()).enumerate().filter(|(i, _)| self.chase[*i]) {
            (*spring, *vel) = (goal[i], 0.0);
        }
        let mut to = self.goal;
        to.azimuth = self.cur.azimuth + wrap_angle(self.goal.azimuth - self.cur.azimuth);
        self.next_duration = FLY_DURATION_S;
        self.tween = Tween { from: self.cur, to, aim: self.goal, elapsed: 0.0, duration: FLY_DURATION_S };
        self.catch_up = true;
    }

    pub fn is_settled(&self) -> bool {
        let (cur, goal) = (self.cur.values(), self.goal.values());
        (0..cur.len()).all(|i| {
            let d = cur[i] - goal[i];
            (if i == AZIMUTH { wrap_angle(d) } else { d }).abs() < SETTLED
        })
    }

    /// True while a non-follow eased tween (pan/zoom/tilt/floor/fly_to) or a
    /// long-distance follow catch-up tween is actively running.
    pub fn has_active_tween(&self) -> bool {
        if self.tween.elapsed < self.tween.duration {
            return true;
        }
        let (chase, goal, aim) = (self.chase, self.goal.values(), self.tween.aim.values());
        self.catch_up || (0..goal.len()).any(|i| !chase[i] && goal[i] != aim[i])
    }

    /// True when the camera is either settled or only smoothly following on
    /// planar position/bearing without any active zoom, tilt, floor-elevation,
    /// or catch-up tween (steady straight-line navigation Cruise).
    pub fn is_cruise_calm(&self) -> bool {
        !self.has_active_tween()
            && !self.subject_is_far()
            && (self.cur.span - self.goal.span).abs() < SETTLED
            && (self.cur.tilt - self.goal.tilt).abs() < SETTLED
            && (self.cur.lens - self.goal.lens).abs() < SETTLED
            && (self.cur.y_m - self.goal.y_m).abs() < SETTLED
    }

    /// Advances the move under way and the follow spring. Returns true while
    /// the view is still moving; the step that ends a move lands exactly on
    /// its goal, and the next one returns false.
    pub fn tick(&mut self, dt: f32) -> bool {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        if self.is_settled() && self.vel.values().iter().all(|v| v.abs() < SETTLED) {
            self.snap();
            return false;
        }
        if !self.catch_up && self.subject_is_far() {
            self.start_catch_up();
        }
        let (chase, goal) = (self.chase, self.goal.values());
        let aim = self.tween.aim.values();
        if (0..goal.len()).any(|i| !chase[i] && goal[i] != aim[i]) {
            // A new goal: ease from wherever the view is now, the short way round.
            let mut to = self.goal;
            to.azimuth = self.cur.azimuth + wrap_angle(self.goal.azimuth - self.cur.azimuth);
            let duration = self.next_duration;
            self.next_duration = FLY_DURATION_S;
            self.tween = Tween { from: self.cur, to, aim: self.goal, elapsed: 0.0, duration };
        }
        let mut moving = false;
        // Where the move under way is: `e` of the way, and whether this step ends it.
        let (mut e, mut done) = (1.0, true);
        let dur = self.tween.duration;
        if self.tween.elapsed < dur {
            self.tween.elapsed += dt;
            done = self.tween.elapsed >= dur;
            e = ease_out_quart(self.tween.elapsed / dur);
            let (from, to) = (self.tween.from.values(), self.tween.to.values());
            for (i, value) in self.cur.fields().into_iter().enumerate().filter(|(i, _)| !chase[*i]) {
                // The goal itself, not `from + (to - from) * 1`: rounding must not leave the view a hair short.
                *value = if done { goal[i] } else { from[i] + (to[i] - from[i]) * e };
            }
            moving = true;
        }
        let catch_up = self.catch_up && !done;
        let from = self.tween.from.values();
        let shown = self.cur.fields();
        for (i, ((value, vel), shown)) in self.spring.fields().into_iter().zip(self.vel.fields()).zip(shown).enumerate().filter(|(i, _)| chase[*i]) {
            // The bearing chases the short way round.
            let target = if i == AZIMUTH { *value + wrap_angle(goal[i] - *value) } else { goal[i] };
            spring_step(value, vel, target, FOLLOW_OMEGA, dt);
            if (target - *value).abs() < SETTLED && vel.abs() < SETTLED {
                (*value, *vel) = (goal[i], 0.0);
            } else {
                moving = true;
                if i == AZIMUTH {
                    // Many turns of following must not wind the bearing up; the spring aims relative to it.
                    *value = wrap_angle(*value);
                }
            }
            *shown = if !catch_up {
                *value
            } else if i == AZIMUTH {
                from[i] + wrap_angle(*value - from[i]) * e
            } else {
                from[i] + (*value - from[i]) * e
            };
        }
        self.catch_up = catch_up;
        moving
    }

    /// The view and projection for the current rig. `explode` lifts the focus
    /// with its floor.
    pub fn snapshot(&self, explode: f32) -> CameraSnapshot {
        let c = &self.cur;
        let aspect = self.viewport[0] / self.viewport[1];
        let distance = c.span * 0.5 / (FOV_Y_RAD * 0.5).tan();
        let focus_y = c.y_m * explode;
        let (sin_t, cos_t) = c.tilt.sin_cos();
        let (sin_a, cos_a) = c.azimuth.sin_cos();
        let target = vec3(c.x, focus_y, -c.n);
        let eye = vec3(c.x + distance * sin_t * sin_a, focus_y + distance * cos_t, -c.n + distance * sin_t * cos_a);
        // "Up" on screen is the bearing direction, which keeps the view defined straight overhead.
        let view = Mat4::look_at_rh(eye, target, vec3(-sin_a, 0.0, -cos_a));
        // Clip planes hug the station's bounding sphere as seen from the eye:
        // a whole-station view of a 700 m interchange keeps centimetre depth
        // resolution, which a fixed 1 m near plane would not.
        let k = explode.max(1.0);
        let centre = vec3(self.scene_center.x, self.scene_center.y * k, self.scene_center.z);
        let radius = vec3(self.scene_half.x, self.scene_half.y * k + 6.0, self.scene_half.z).length() * 1.08 + 4.0;
        let to_scene = (eye - centre).length();
        let near = (to_scene - radius).max(distance * 0.04).max(0.5);
        let far = (to_scene + radius).max(near + 60.0);
        let ortho = Mat4::orthographic_rh(c.span * 0.5 * aspect, c.span * 0.5, near, far);
        let persp = Mat4::perspective_rh(FOV_Y_RAD, aspect, near, far);
        let blend_t = crate::blend::lens_matrix_blend(c.lens.clamp(0.0, 1.0), distance);
        let mut proj = ortho.lerp(persp, blend_t);
        if c.shift_x != 0.0 || c.shift_y != 0.0 {
            // Off-centre, as MapLibre's camera padding: the picture slides on the screen, the focus with it, and
            // every projection, pick ray and frustum taken from these matrices slides alike.
            proj = Mat4::translation(vec3(c.shift_x * 2.0 / self.viewport[0], -c.shift_y * 2.0 / self.viewport[1], 0.0)) * proj;
        }
        let view_proj = proj * view;
        CameraSnapshot {
            view,
            proj,
            view_proj,
            inv_view_proj: view_proj.inverse(),
            eye,
            target,
            viewport: self.viewport,
            padding: self.padding,
            obstacles: self.obstacles,
            near,
            far,
            rig: *c,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settle(camera: &mut Camera) {
        for _ in 0..600 {
            if !camera.tick(1.0 / 60.0) {
                break;
            }
        }
    }

    /// Ticks at 60 Hz until the camera rests; returns the number of ticks that moved it.
    fn frames_to_rest(camera: &mut Camera) -> usize {
        let mut frames = 0;
        while camera.tick(1.0 / 60.0) {
            frames += 1;
            assert!(frames < 2_000, "the camera never comes to rest");
        }
        frames
    }

    #[test]
    fn a_move_arrives_in_fly_duration_and_then_rests() {
        // Far from the origin, where `from + (to - from) * 1` misses `to` by more than the settling tolerance.
        let mut camera = Camera::new(1280, 800);
        camera.fly_to(Some(123_456.7), Some(-20.0), None, Some(60.0), None, None);
        camera.snap();
        let from = camera.rig();
        camera.fly_to(Some(-0.3), Some(15.0), None, Some(200.0), None, None);
        let goal = camera.goal();
        let mut frames = 0;
        while camera.tick(1.0 / 60.0) {
            frames += 1;
            assert!(frames <= 40, "still moving after {frames} frames: {:?}", camera.rig());
            if frames == 20 {
                // A third of a second in: Kanizu's ease-out quart, started from rest.
                let e = ease_out_quart(20.0 / 60.0 / FLY_DURATION_S);
                let n = from.n + (goal.n - from.n) * e;
                assert!((camera.rig().n - n).abs() < 1e-3, "{} against {n}", camera.rig().n);
            }
        }
        // 0.65 s at 60 Hz is 39 frames, give or take the rounding of their sum.
        assert!((39..=40).contains(&frames), "{frames} frames");
        assert_eq!(camera.rig(), goal, "the last step lands on the goal itself");
        assert!(camera.is_settled() && !camera.tick(1.0 / 60.0));
    }

    #[test]
    fn a_turn_from_3_to_minus_3_radians_goes_the_short_way() {
        for follow in [false, true] {
            let mut camera = Camera::new(800, 800);
            camera.fly_to(None, None, None, None, Some(3.0), None);
            camera.snap();
            if follow {
                camera.follow(None, None, Some(-3.0));
            } else {
                camera.fly_to(None, None, None, None, Some(-3.0), None);
            }
            let mut frames = 0;
            while camera.tick(1.0 / 60.0) {
                // The short way is the 0.28 rad through ±π, never the 6 rad through north.
                let bearing = wrap_angle(camera.rig().azimuth);
                assert!(bearing.abs() >= 3.0 - 1e-4, "follow {follow}: through {bearing}");
                frames += 1;
                assert!(frames < 2_000);
            }
            assert!((wrap_angle(camera.rig().azimuth) + 3.0).abs() < 1e-3, "follow {follow}");
        }
    }

    #[test]
    fn a_gesture_during_a_move_cancels_only_what_it_touches() {
        // Decided behaviour: a twist, pinch or drag takes the values it moves out of the move under way,
        // from where they are; every other value finishes the move on its original schedule.
        let start = |camera: &mut Camera| {
            camera.set_mode(ViewMode::Oblique3d);
            camera.snap();
            camera.fly_to(Some(40.0), Some(-25.0), None, Some(60.0), Some(1.0), Some(0.6));
            for _ in 0..10 {
                camera.tick(1.0 / 60.0);
            }
        };
        let (mut control, mut twisted, mut dragged) = (Camera::new(800, 800), Camera::new(800, 800), Camera::new(800, 800));
        start(&mut control);
        start(&mut twisted);
        start(&mut dragged);

        twisted.orbit(0.3, 0.0);
        let bearing = twisted.rig().azimuth;
        let before = dragged.rig();
        dragged.pan_points(-50.0, 0.0);
        let mpp = before.span / 800.0;
        let (sin_a, cos_a) = before.azimuth.sin_cos();
        // A drag 50 pt to the left moves the view 50 pt to the right of where it was, not of where it was going.
        let (x, n) = (before.x + 50.0 * mpp * cos_a, before.n + 50.0 * mpp * sin_a);
        assert!((dragged.rig().x - x).abs() < 1e-3 && (dragged.rig().n - n).abs() < 1e-3, "{before:?} → {:?}", dragged.rig());

        let mut frames = 0;
        while control.tick(1.0 / 60.0) {
            twisted.tick(1.0 / 60.0);
            dragged.tick(1.0 / 60.0);
            let (c, t, d) = (control.rig(), twisted.rig(), dragged.rig());
            assert_eq!((t.x, t.n, t.span, t.tilt), (c.x, c.n, c.span, c.tilt), "the twist left the rest of the move alone");
            assert_eq!(t.azimuth, bearing, "the twist is not undone");
            assert_eq!((d.azimuth, d.span, d.tilt), (c.azimuth, c.span, c.tilt), "the drag left the rest of the move alone");
            assert_eq!((d.x, d.n), (x, n), "the drag is not undone");
            frames += 1;
        }
        assert!(frames > 20 && !twisted.tick(1.0 / 60.0) && !dragged.tick(1.0 / 60.0));
    }

    #[test]
    fn a_second_move_mid_flight_starts_from_where_the_view_is() {
        let mut camera = Camera::new(800, 800);
        camera.snap();
        camera.fly_to(Some(40.0), Some(0.0), None, None, None, None);
        for _ in 0..15 {
            camera.tick(1.0 / 60.0);
        }
        let here = camera.rig();
        camera.fly_to(Some(-30.0), Some(25.0), None, None, None, None);
        camera.tick(1.0 / 60.0);
        // The first step of the new move is the first step of an ease-out from here: no jump back or ahead.
        let e = ease_out_quart(1.0 / 60.0 / FLY_DURATION_S);
        let step = |a: f32, b: f32| a + (b - a) * e;
        let rig = camera.rig();
        assert!((rig.x - step(here.x, -30.0)).abs() < 1e-3 && (rig.n - step(here.n, 25.0)).abs() < 1e-3, "{here:?} → {rig:?}");
        let f = frames_to_rest(&mut camera);
        assert!((34..=39).contains(&f), "{f}");
        assert_eq!((camera.rig().x, camera.rig().n), (-30.0, 25.0));
    }

    #[test]
    fn the_3d_preset_faces_kanizus_bearing() {
        let mut camera = Camera::new(800, 800);
        camera.set_mode(ViewMode::Oblique3d);
        camera.snap();
        let snap = camera.snapshot(1.0);
        // Kanizu looks along (sin a, cos a) in (east, north) with a = ISO_AZIMUTH_WIDE = 0.42.
        let look = snap.target - snap.eye;
        let (east, north) = (look.x, -look.z);
        let length = (east * east + north * north).sqrt();
        let a = 0.42f32;
        assert!((east / length - a.sin()).abs() < 1e-4 && (north / length - a.cos()).abs() < 1e-4, "looking along ({east}, {north})");
    }

    /// Ticks at `hz` for `seconds`, feeding `fix(t)` to `follow` whenever `due(t)` says one arrives;
    /// returns the focus speed of every frame from `from_s` on, in metres per second.
    fn follow_speeds(hz: f32, seconds: f32, from_s: f32, mut due: impl FnMut(f32) -> bool, fix: impl Fn(f32) -> f32) -> (Camera, Vec<f32>) {
        let mut camera = Camera::new(390, 844);
        camera.fly_to(Some(0.0), Some(0.0), None, Some(48.0), Some(0.0), None);
        camera.snap();
        let mut speeds = Vec::new();
        let dt = 1.0 / hz;
        for frame in 0..(seconds * hz) as usize {
            let t = frame as f32 * dt;
            if due(t) {
                camera.follow(Some(fix(t)), Some(0.0), None);
            }
            let x = camera.rig().x;
            camera.tick(dt);
            if t >= from_s {
                speeds.push((camera.rig().x - x) / dt);
            }
        }
        (camera, speeds)
    }

    #[test]
    fn following_fixes_a_second_apart_glides_at_a_steady_pace() {
        // A traveller walking east at 1.3 m/s, one position fix a second.
        let walk = |t: f32| 1.3 * t.floor();
        let mut last = -1.0f32;
        let (mut camera, speeds) = follow_speeds(60.0, 12.0, 4.0, |t| std::mem::replace(&mut last, t.floor()) != t.floor(), walk);
        let (slowest, fastest) = speeds.iter().fold((f32::INFINITY, 0.0f32), |(lo, hi), &v| (lo.min(v), hi.max(v)));
        // Restarting a 0.65 s ease-out per fix would surge to 8 m/s and then stand still for a third of a second.
        assert!(slowest >= 0.8 && fastest <= 1.9, "speed from {slowest} to {fastest} m/s");
        // The traveller stops: the camera still arrives, exactly, and rests.
        let goal = camera.goal();
        let frames = frames_to_rest(&mut camera);
        assert!(frames < 5 * 60, "{frames} frames to catch up");
        assert_eq!((camera.rig().x, camera.rig().n), (goal.x, goal.n));
    }

    #[test]
    fn following_a_fix_every_frame_settles_to_the_walking_pace() {
        let (mut camera, speeds) = follow_speeds(120.0, 8.0, 4.0, |_| true, |t| 1.3 * t);
        assert!(speeds.iter().all(|v| (v - 1.3).abs() < 0.02), "{:?}", speeds.iter().fold((f32::INFINITY, 0.0f32), |(lo, hi), &v| (lo.min(v), hi.max(v))));
        let frames = frames_to_rest(&mut camera);
        assert!(frames < 5 * 60, "{frames} frames to catch up");
    }

    #[test]
    fn following_takes_over_a_move_at_its_speed_and_a_move_takes_it_back() {
        let mut camera = Camera::new(800, 800);
        camera.snap();
        camera.fly_to(Some(40.0), None, None, None, None, None);
        for _ in 0..10 {
            camera.tick(1.0 / 60.0);
        }
        let x0 = camera.rig().x;
        camera.tick(1.0 / 60.0);
        let before = camera.rig().x - x0;
        camera.follow(Some(40.0), None, None);
        let x1 = camera.rig().x;
        camera.tick(1.0 / 60.0);
        let after = camera.rig().x - x1;
        assert!((after - before).abs() < 0.1 * before, "{before} then {after} m a frame");
        // A move names the focus again: the tween has it, and lands on time.
        camera.fly_to(Some(-10.0), None, None, None, None, None);
        let f = frames_to_rest(&mut camera);
        assert!((35..=40).contains(&f), "{f}");
        assert_eq!(camera.rig().x, -10.0);
    }

    #[test]
    fn non_finite_and_huge_angles_never_hang_or_poison_the_rig() {
        let mut camera = Camera::new(1280, 800);
        camera.set_mode(ViewMode::Oblique3d);
        camera.snap();
        let before = camera.goal();
        camera.fly_to(Some(f32::NAN), Some(f32::INFINITY), None, Some(f32::NAN), Some(f32::NEG_INFINITY), Some(f32::NAN));
        camera.orbit(f32::INFINITY, 0.1);
        camera.orbit(0.1, f32::NAN);
        assert_eq!(camera.goal(), before, "non-finite input is a no-op");

        // Large finite bearings used to loop 2^26+ times in `wrap_angle`.
        camera.fly_to(None, None, None, None, Some(1e30), None);
        camera.orbit(-1e30, 0.0);
        settle(&mut camera);
        let rig = camera.rig();
        assert!(rig.azimuth.is_finite() && rig.tilt.is_finite() && rig.span.is_finite(), "{rig:?}");
    }

    #[test]
    fn plan_view_is_north_up_and_orthographic() {
        let mut camera = Camera::new(1280, 800);
        camera.fly_to(Some(10.0), Some(20.0), None, Some(100.0), None, None);
        camera.snap();
        let snap = camera.snapshot(1.0);
        // The focus is the viewport centre.
        let centre = snap.project(vec3(10.0, 0.0, -20.0));
        assert!((centre.x - 640.0).abs() < 0.01 && (centre.y - 400.0).abs() < 0.01, "{centre:?}");
        // North is up, east is right, and 100 m span the height: 8 px per metre.
        let north = snap.project(vec3(10.0, 0.0, -30.0));
        let east = snap.project(vec3(20.0, 0.0, -20.0));
        assert!((north.y - 320.0).abs() < 0.05 && (north.x - 640.0).abs() < 0.05, "{north:?}");
        assert!((east.x - 720.0).abs() < 0.05 && (east.y - 400.0).abs() < 0.05, "{east:?}");
        // Orthographic: elevation does not move a point on screen.
        let raised = snap.project(vec3(20.0, 30.0, -20.0));
        assert!((raised.x - east.x).abs() < 0.01 && (raised.y - east.y).abs() < 0.01);
    }

    #[test]
    fn mode_switch_animates_tilt_and_lens_without_overshoot() {
        let mut camera = Camera::new(1280, 800);
        camera.snap();
        camera.set_mode(ViewMode::Oblique3d);
        let mut last_tilt = 0.0f32;
        let mut frames = 0;
        while camera.tick(1.0 / 60.0) {
            let rig = camera.rig();
            assert!(rig.tilt >= last_tilt - 1e-5 && rig.tilt <= TILT_3D + 1e-4, "tilt overshoots: {}", rig.tilt);
            assert!((0.0..=1.0 + 1e-4).contains(&rig.lens));
            last_tilt = rig.tilt;
            frames += 1;
            assert!(frames < 600, "camera never settles");
        }
        assert!(frames > 10, "the transition must be animated");
        let rig = camera.rig();
        assert!((rig.tilt - TILT_3D).abs() < 1e-3 && (rig.lens - 1.0).abs() < 1e-3 && (rig.azimuth - AZIMUTH_3D).abs() < 1e-3);
        // The focus stays centred throughout a dolly-zoom.
        let snap = camera.snapshot(1.0);
        let centre = snap.project(snap.target);
        assert!((centre.x - 640.0).abs() < 0.05 && (centre.y - 400.0).abs() < 0.05);
    }

    #[test]
    fn screen_ray_round_trips_through_project() {
        let mut camera = Camera::new(1000, 700);
        camera.set_mode(ViewMode::Oblique3d);
        camera.fly_to(Some(5.0), Some(-8.0), Some(4.0), Some(90.0), Some(0.7), Some(1.0));
        settle(&mut camera);
        for lens_mode in [ViewMode::Oblique3d, ViewMode::Plan2d] {
            camera.set_mode(lens_mode);
            settle(&mut camera);
            let snap = camera.snapshot(1.5);
            let world = vec3(12.0, 3.0, 4.0);
            let p = snap.project(world);
            assert!(p.in_depth_range);
            let ray = snap.screen_ray(p.x, p.y);
            // The ray passes through the point.
            let to = world - ray.origin;
            let t = to.dot(ray.dir) / ray.dir.dot(ray.dir);
            assert!((ray.at(t) - world).length() < 0.02, "{lens_mode:?}: miss by {}", (ray.at(t) - world).length());
            assert!((0.0..=1.0).contains(&t));
        }
    }

    #[test]
    fn pan_follows_the_finger_at_any_bearing() {
        let mut camera = Camera::new(800, 800);
        camera.fly_to(None, None, None, Some(80.0), Some(1.2), None);
        camera.snap();
        let before = camera.snapshot(1.0);
        let grabbed = vec3(3.0, 0.0, -4.0);
        let start = before.project(grabbed);
        camera.pan_points(37.0, -22.0);
        let after = camera.snapshot(1.0).project(grabbed);
        assert!((after.x - start.x - 37.0).abs() < 0.05 && (after.y - start.y + 22.0).abs() < 0.05, "{start:?} → {after:?}");
    }

    #[test]
    fn zoom_keeps_the_point_under_the_cursor_and_respects_limits() {
        let mut camera = Camera::new(800, 600);
        camera.fly_to(None, None, None, Some(100.0), None, None);
        camera.snap();
        let (px, py) = (600.0, 150.0);
        let ray = camera.snapshot(1.0).screen_ray(px, py);
        let ground = ray.at(-ray.origin.y / ray.dir.y);
        camera.zoom_about(0.5, px, py);
        let after = camera.snapshot(1.0).project(ground);
        assert!((after.x - px).abs() < 0.1 && (after.y - py).abs() < 0.1, "{after:?}");
        assert!((camera.rig().span - 50.0).abs() < 1e-3);
        camera.zoom_about(1e-6, 400.0, 300.0);
        assert_eq!(camera.rig().span, MIN_SPAN_M);
    }

    #[test]
    fn zoom_pins_the_focus_plane_point_under_an_off_centre_cursor_in_perspective() {
        let mut camera = Camera::new(800, 600);
        camera.set_mode(ViewMode::Oblique3d);
        camera.fly_to(Some(4.0), Some(-6.0), Some(5.0), Some(100.0), None, None);
        camera.snap();
        assert!((camera.rig().lens - 1.0).abs() < 1e-6 && (camera.rig().tilt - TILT_3D).abs() < 1e-6);
        // Up and to the right of the centre, where perspective foreshortens most.
        let (px, py) = (640.0, 130.0);
        let ray = camera.snapshot(1.0).screen_ray(px, py);
        let pinned = ray.at((5.0 - ray.origin.y) / ray.dir.y);
        camera.zoom_about(0.5, px, py);
        assert!((camera.rig().span - 50.0).abs() < 1e-3);
        let after = camera.snapshot(1.0).project(pinned);
        assert!((after.x - px).abs() < 0.25 && (after.y - py).abs() < 0.25, "the cursor point drifted to {after:?}");
        // And back out again, mid-way through the lens blend.
        camera.set_mode(ViewMode::Plan2d);
        for _ in 0..8 {
            camera.tick(1.0 / 60.0);
        }
        let ray = camera.snapshot(1.0).screen_ray(px, py);
        let pinned = ray.at((5.0 - ray.origin.y) / ray.dir.y);
        camera.zoom_about(2.0, px, py);
        let after = camera.snapshot(1.0).project(pinned);
        assert!((after.x - px).abs() < 0.25 && (after.y - py).abs() < 0.25, "the cursor point drifted to {after:?}");
        // A cursor above the horizon has no focus-plane point: the zoom still lands, nothing blows up.
        let mut grazing = Camera::new(800, 600);
        grazing.set_mode(ViewMode::Oblique3d);
        grazing.fly_to(None, None, None, Some(100.0), None, Some(MAX_TILT));
        grazing.snap();
        grazing.zoom_about(0.5, 400.0, -4000.0);
        let rig = grazing.rig();
        assert!((rig.span - 50.0).abs() < 1e-3 && rig.x.is_finite() && rig.n.is_finite());
    }

    #[test]
    fn framing_fits_every_point_inside_the_margin() {
        let mut camera = Camera::new(1280, 800);
        camera.set_mode(ViewMode::Oblique3d);
        let points = [vec3(-60.0, 0.0, 30.0), vec3(80.0, 10.0, -45.0), vec3(10.0, -5.0, 0.0)];
        camera.frame_points(&points, 1.8, FrameOptions::default());
        settle(&mut camera);
        let snap = camera.snapshot(1.8);
        for p in points {
            let s = snap.project(vec3(p.x, p.y * 1.8, p.z));
            assert!(s.x > 20.0 && s.x < 1260.0 && s.y > 20.0 && s.y < 780.0, "{s:?}");
        }
    }

    #[test]
    fn framing_a_route_on_the_station_edge_clears_a_tall_sheet() {
        // A 300 x 200 m station with a 150 m route along its south edge. Clearing a tall
        // sheet aims the focus well south of the station, past the pan margin.
        let bounds = Aabb { min: vec3(-150.0, -10.0, -100.0), max: vec3(150.0, 20.0, 100.0) };
        let points = [vec3(-75.0, 0.0, 98.0), vec3(0.0, 0.0, 99.0), vec3(75.0, 0.0, 98.0)];
        for mode in [ViewMode::Plan2d, ViewMode::Oblique3d] {
            for sheet in [300.0, 422.0, 600.0] {
                let mut camera = Camera::new(390, 844);
                camera.set_scene_bounds(&bounds);
                assert!(camera.set_viewport(Viewport::new(390, 844).with_padding_pt(47.0, 0.0, sheet, 0.0)));
                camera.set_mode(mode);
                camera.frame_points(&points, 1.0, FrameOptions { min_span: None, margin_pt: Some(16.0) });
                settle(&mut camera);
                let snap = camera.snapshot(1.0);
                for p in points {
                    let s = snap.project(p);
                    assert!(
                        s.x > 0.0 && s.x < 390.0 && s.y > 47.0 && s.y < 844.0 - sheet,
                        "{mode:?}, {sheet} pt sheet: {s:?} is off-screen or under the chrome"
                    );
                }
            }
        }
    }

    #[test]
    fn framing_keeps_every_point_above_a_half_height_bottom_sheet() {
        let points = [vec3(-60.0, 0.0, 30.0), vec3(80.0, 10.0, -45.0), vec3(10.0, -5.0, 0.0)];
        for mode in [ViewMode::Plan2d, ViewMode::Oblique3d] {
            let mut camera = Camera::new(390, 844);
            // A status bar on top, a route sheet over the lower half.
            assert!(camera.set_viewport(Viewport::new(390, 844).with_padding_pt(47.0, 0.0, 422.0, 0.0)));
            camera.set_mode(mode);
            camera.frame_points(&points, 1.4, FrameOptions { min_span: None, margin_pt: Some(16.0) });
            settle(&mut camera);
            let snap = camera.snapshot(1.4);
            let (mut top, mut bottom, mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY);
            for p in points {
                let s = snap.project(vec3(p.x, p.y * 1.4, p.z));
                assert!(s.x > 8.0 && s.x < 382.0 && s.y > 47.0 + 8.0 && s.y < 422.0 - 8.0, "{mode:?}: {s:?} is under the chrome");
                (top, bottom, left, right) = (top.min(s.y), bottom.max(s.y), left.min(s.x), right.max(s.x));
            }
            // Centred in the free area, not in the viewport.
            assert!(((top + bottom) * 0.5 - (47.0 + 422.0) * 0.5).abs() < 6.0, "{mode:?}: vertical centre {}", (top + bottom) * 0.5);
            assert!(((left + right) * 0.5 - 195.0).abs() < 6.0, "{mode:?}: horizontal centre {}", (left + right) * 0.5);
        }
    }

    #[test]
    fn a_denser_screen_changes_nothing_measured_in_points() {
        let rig = |viewport: Viewport| {
            let mut camera = Camera::new(1, 1);
            assert!(camera.set_viewport(viewport));
            camera.set_mode(ViewMode::Oblique3d);
            camera.frame_points(&[vec3(-60.0, 0.0, 30.0), vec3(80.0, 10.0, -45.0)], 1.0, FrameOptions::default());
            camera.snap();
            camera.gesture(120.0, 300.0, 14.0, -9.0, 1.25, 0.2, -0.1);
            camera
        };
        let (one, three) = (rig(Viewport::new(393, 852)), rig(Viewport::new(1179, 2556).with_scale_factor(3.0)));
        assert_eq!(one.viewport(), three.viewport());
        assert_eq!(one.rig(), three.rig());
        let (a, b) = (one.snapshot(1.0), three.snapshot(1.0));
        assert_eq!(a.metres_per_point(), b.metres_per_point());
        assert_eq!(a.project(vec3(10.0, 3.0, -4.0)), b.project(vec3(10.0, 3.0, -4.0)));
    }

    #[test]
    fn invalid_viewports_and_non_finite_gestures_are_no_ops() {
        let mut camera = Camera::new(800, 600);
        camera.set_mode(ViewMode::Oblique3d);
        camera.snap();
        for bad in [
            Viewport::new(800, 600).with_scale_factor(f32::NAN),
            Viewport::new(800, 600).with_scale_factor(0.0),
            Viewport::new(800, 600).with_scale_factor(f32::INFINITY),
            Viewport::new(800, 600).with_padding_pt(0.0, f32::NAN, 0.0, 0.0),
            Viewport::new(800, 600).with_padding_pt(-1.0, 0.0, 0.0, 0.0),
        ] {
            assert!(!camera.set_viewport(bad), "{bad:?}");
        }
        assert_eq!(camera.viewport(), [800.0, 600.0]);
        // A zero-sized view (before layout) is a one-point viewport, never a division by zero.
        assert!(camera.set_viewport(Viewport::new(0, 0).with_scale_factor(2.0)));
        assert_eq!(camera.viewport(), [0.5, 0.5]);
        assert!(camera.set_viewport(Viewport::new(800, 600)));

        let before = (camera.rig(), camera.goal());
        for i in 0..7 {
            for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                let mut args = [400.0, 300.0, 5.0, 5.0, 1.1, 0.1, 0.1];
                args[i] = bad;
                camera.gesture(args[0], args[1], args[2], args[3], args[4], args[5], args[6]);
            }
        }
        camera.gesture(400.0, 300.0, 5.0, 5.0, 0.0, 0.1, 0.1);
        camera.gesture(400.0, 300.0, 5.0, 5.0, -2.0, 0.1, 0.1);
        assert_eq!((camera.rig(), camera.goal()), before, "a bad step is ignored whole");
        // The identity step moves nothing either; a real one does.
        camera.gesture(400.0, 300.0, 0.0, 0.0, 1.0, 0.0, 0.0);
        assert_eq!((camera.rig(), camera.goal()), before);
        camera.gesture(400.0, 300.0, 12.0, 0.0, 2.0, 0.3, 0.0);
        let after = camera.rig();
        assert!((after.span - before.0.span * 0.5).abs() < 1e-3 && (after.azimuth - before.0.azimuth - 0.3).abs() < 1e-4, "{after:?}");
    }

    #[test]
    fn extreme_finite_viewports_are_refused_before_they_size_anything() {
        let mut camera = Camera::new(800, 600);
        for bad in [
            // 1e38 points a pixel: the size in points overflows to infinity.
            Viewport::new(800, 600).with_scale_factor(1e-38),
            // Finite, and 800 000 points across.
            Viewport::new(800, 600).with_scale_factor(1e-3),
            Viewport::new(800, 600).with_scale_factor(0.049),
            Viewport::new(800, 600).with_scale_factor(64.5),
            Viewport::new(800, 600).with_scale_factor(-1.0),
            Viewport::new(800, 600).with_scale_factor(f32::MIN_POSITIVE),
            // Four thousand million pixels, at any density on offer.
            Viewport::new(u32::MAX, 600),
            Viewport::new(800, u32::MAX).with_scale_factor(64.0),
            Viewport::new(65_537, 600),
            Viewport::new(800, 600).with_padding_pt(0.0, 0.0, 3e38, 0.0),
            Viewport::new(800, 600).with_padding_pt(0.0, 65_537.0, 0.0, 0.0),
        ] {
            assert!(!bad.is_valid(), "{bad:?}");
            assert!(!camera.set_viewport(bad), "{bad:?}");
            assert_eq!(camera.viewport(), [800.0, 600.0], "{bad:?} changed nothing");
        }
        // The ends of the range are in it, and what they give is finite.
        for good in [
            Viewport::new(3_276, 3_276).with_scale_factor(Viewport::MIN_SCALE_FACTOR),
            Viewport::new(65_536, 65_536),
            Viewport::new(1, 1).with_scale_factor(Viewport::MAX_SCALE_FACTOR),
            Viewport::new(0, 0).with_scale_factor(Viewport::MAX_SCALE_FACTOR),
            Viewport::new(800, 600).with_padding_pt(65_536.0, 65_536.0, 65_536.0, 65_536.0),
        ] {
            assert!(camera.set_viewport(good), "{good:?}");
            assert!(camera.viewport().iter().all(|side| side.is_finite() && *side > 0.0 && *side <= Viewport::MAX_SIZE_PT), "{:?}", camera.viewport());
            camera.frame_points(&[vec3(-60.0, 0.0, 30.0), vec3(80.0, 10.0, -45.0)], 1.0, FrameOptions::default());
            camera.snap();
            let snap = camera.snapshot(1.0);
            assert!(snap.rig.values().iter().all(|v| v.is_finite()), "{good:?}: {:?}", snap.rig);
            assert!(snap.view_proj.project(vec3(1.0, 2.0, 3.0)).iter().all(|v| v.is_finite()), "{good:?}");
        }
    }

    #[test]
    fn extreme_finite_gestures_never_leave_the_rig_non_finite() {
        let finite = |camera: &Camera| {
            let (rig, goal) = (camera.rig(), camera.goal());
            assert!(rig.values().iter().chain(goal.values().iter()).all(|v| v.is_finite()), "{rig:?} → {goal:?}");
            let snap = camera.snapshot(1.5);
            let p = snap.project(vec3(3.0, 1.0, -4.0));
            assert!(p.x.is_finite() && p.y.is_finite() && p.depth.is_finite(), "{p:?}");
        };
        for mode in [ViewMode::Plan2d, ViewMode::Oblique3d] {
            let mut camera = Camera::new(390, 844);
            camera.set_mode(mode);
            camera.snap();
            let before = (camera.rig(), camera.goal());
            // A zoom with no finite reciprocal, and ones far outside any pinch: ignored whole, pan included.
            for zoom in [1e-40, f32::MIN_POSITIVE, 1e-38, 9.9e-5, 1.01e4, 3e38, f32::MAX] {
                camera.gesture(195.0, 422.0, 5.0, 5.0, zoom, 0.1, 0.1);
                assert_eq!((camera.rig(), camera.goal()), before, "{mode:?}: zoom {zoom:e}");
            }
            // A drag across the galaxy: where it is still a number of metres it stops at the edge of the station.
            for (dx, dy) in [(3e38, 0.0), (0.0, -3e38), (3e38, 3e38), (f32::MAX, f32::MIN)] {
                let mut dragged = camera.clone();
                dragged.gesture(195.0, 422.0, dx, dy, 1.0, 0.2, 0.0);
                dragged.pan_points(dx, dy);
                finite(&dragged);
                let (rig, [x0, n0, x1, n1]) = (dragged.rig(), dragged.bounds);
                assert!(rig.x >= x0 - 20.0 && rig.x <= x1 + 20.0 && rig.n >= n0 - 20.0 && rig.n <= n1 + 20.0, "{mode:?}: pan ({dx:e}, {dy:e}) → {rig:?}");
            }
            // On a view of a few points a metre is many of them, and the same drag overflows on the way
            // to metres (∞ east, ∞ north, and their difference): undone whole, the twist it came with too.
            let mut small = camera.clone();
            assert!(small.set_viewport(Viewport::new(40, 40)));
            let held = (small.rig(), small.goal());
            small.gesture(20.0, 20.0, 3e38, 3e38, 1.0, 0.2, 0.0);
            assert_eq!((small.rig(), small.goal()), held, "{mode:?}: an overflowing step is ignored whole");
            small.pan_points(3e38, 3e38);
            small.gesture(20.0, 20.0, f32::MAX, f32::MAX, 2.0, 0.0, 0.1);
            finite(&small);
            assert_eq!((small.rig(), small.goal()), held, "{mode:?}");
            // A centroid light-years off the screen: the zoom may land or not, the rig stays finite.
            for (cx, cy) in [(3e38, 422.0), (195.0, -3e38), (f32::MAX, f32::MAX)] {
                camera.gesture(cx, cy, 0.0, 0.0, 1.5, 0.0, 0.0);
                camera.zoom_about(0.7, cx, cy);
                finite(&camera);
            }
            // Large but representable drags clamp to the station; the ends of the zoom range clamp to the span limits.
            camera.gesture(195.0, 422.0, 1e30, -1e30, 1.0, 0.0, 0.0);
            finite(&camera);
            camera.gesture(195.0, 422.0, 0.0, 0.0, MAX_ZOOM_STEP, 0.0, 0.0);
            assert_eq!(camera.rig().span, MIN_SPAN_M);
            camera.gesture(195.0, 422.0, 0.0, 0.0, MIN_ZOOM_STEP, 0.0, 0.0);
            assert_eq!(camera.rig().span, camera.widest_span());
            finite(&camera);
            for bad in [f32::NAN, f32::INFINITY, 0.0, -1.0] {
                let held = (camera.rig(), camera.goal());
                camera.zoom_about(bad, 195.0, 422.0);
                camera.zoom_about(0.5, bad * 0.0 + f32::NAN, 422.0);
                camera.pan_points(f32::NAN, 1.0);
                camera.pan_points(1.0, f32::INFINITY);
                assert_eq!((camera.rig(), camera.goal()), held);
            }
            settle(&mut camera);
            finite(&camera);
        }
    }

    /// The view a nav start begins from.
    #[derive(Debug, Clone, Copy)]
    enum StartPose {
        /// `map.frame_route` (margin 72 pt, at least 40 m) of a straight route from the start through the
        /// origin and on as far again: the start is in view.
        FrameRoute,
        /// The origin at the centre, this span: the start may be off-screen.
        Centred(f32),
    }

    const FREE_AREA: [f32; 4] = [0.0, 0.0, 390.0, 844.0 - 200.0];

    fn in_free_area(p: (f32, f32)) -> bool {
        p.0 >= FREE_AREA[0] && p.0 <= FREE_AREA[2] && p.1 >= FREE_AREA[1] && p.1 <= FREE_AREA[3]
    }

    /// Nav start on a phone with a 200 pt sheet, in 3D: a traveller sets off north from `start` at
    /// 1.25 m/s, and a heading-up follow fix with span 48 m arrives every 20 to 80 ms, as the shells send
    /// them (`map.fly_to` with `follow: true`), ticked at 120 Hz for 3 s from t = 0. Returns the span of
    /// the starting view and, per frame, the traveller dot's screen point.
    fn nav_start_track(pose: StartPose, start: [f32; 2]) -> (f32, Vec<(f32, f32)>) {
        const HZ: f32 = 120.0;
        let mut camera = Camera::new(390, 844);
        assert!(camera.set_viewport(Viewport::new(390, 844).with_padding_pt(0.0, 0.0, 200.0, 0.0)));
        camera.set_scene_bounds(&Aabb { min: vec3(-200.0, -10.0, -200.0), max: vec3(200.0, 20.0, 200.0) });
        camera.set_mode(ViewMode::Oblique3d);
        match pose {
            StartPose::FrameRoute => {
                let route = [vec3(start[0], 0.0, -start[1]), Vec3::ZERO, vec3(-start[0], 0.0, start[1])];
                camera.frame_points(&route, 1.0, FrameOptions { min_span: Some(40.0), margin_pt: Some(72.0) });
            }
            StartPose::Centred(span) => camera.fly_to(Some(0.0), Some(0.0), None, Some(span), None, None),
        }
        camera.snap();
        let span = camera.rig().span;
        let gaps = [0.035, 0.065, 0.05, 0.08, 0.02, 0.05];
        let (mut next_fix, mut gap, mut at) = (0.0f32, 0, start);
        let mut track = Vec::new();
        for frame in 0..(3.0 * HZ) as usize {
            let t = frame as f32 / HZ;
            if t >= next_fix {
                at = [start[0], start[1] + 1.25 * t];
                camera.follow(Some(at[0]), Some(at[1]), Some(0.0));
                camera.fly_to(None, None, None, Some(48.0), None, None);
                next_fix += gaps[gap % gaps.len()];
                gap += 1;
            }
            let p = camera.snapshot(1.0).project(vec3(at[0], 0.0, -at[1]));
            track.push((p.x, p.y));
            camera.tick(1.0 / HZ);
        }
        (span, track)
    }

    #[test]
    fn at_nav_start_the_dot_comes_straight_in_and_stays_in_view() {
        // Routes whose framing is about 140 m and 200 m tall, starting 40 m east and 30 m south of their
        // centre, and the same starts 50 m and 80 m out of a view of that span (off-screen at first).
        let cases = [
            (StartPose::FrameRoute, [18.0, -13.5], 140.0),
            (StartPose::FrameRoute, [26.0, -19.5], 200.0),
            (StartPose::Centred(140.0), [40.0, -30.0], 140.0),
            (StartPose::Centred(200.0), [64.0, -48.0], 200.0),
        ];
        for (pose, start, expected_span) in cases {
            let (span, track) = nav_start_track(pose, start);
            assert!((span - expected_span).abs() < 0.1 * expected_span, "{pose:?}: the starting view spans {span} m");
            // Where the dot rests once the view has caught up: a little ahead of the free area's centre, (195, 322),
            // as far as the spring trails a walk.
            let steady = *track.last().unwrap();
            assert!((steady.0 - 195.0).abs() < 1.0 && (steady.1 - 322.0).abs() < 15.0, "{pose:?}: rests at {steady:?}");
            let distance = |p: (f32, f32)| (p.0 - steady.0).hypot(p.1 - steady.1);
            let mut closest = f32::INFINITY;
            let mut entered = None;
            // An eased move of the whole way in is at its fastest on its first step, 4 / 0.65 s of the way a second.
            let fastest = distance(track[0]) * 4.0 / FLY_DURATION_S / 120.0;
            for (frame, &p) in track.iter().enumerate() {
                let t = frame as f32 / 120.0;
                if let Some(&next) = track.get(frame + 1) {
                    let step = (next.0 - p.0).hypot(next.1 - p.1);
                    assert!(step <= fastest * 1.1 + 1.0, "{pose:?}: at {t:.3} s the dot jumps {step} pt in a frame");
                }
                // Straight in: never further from where it rests than it has already been, but for the
                // half-point steps of the fixes themselves.
                assert!(distance(p) <= closest + 1.0, "{pose:?}: at {t:.3} s the dot {p:?} heads away, {} pt out after {closest}", distance(p));
                closest = closest.min(distance(p));
                // Once in the free area it stays there; a start in view is in it from the first frame.
                if in_free_area(p) {
                    entered.get_or_insert(t);
                } else {
                    assert!(entered.is_none(), "{pose:?}: at {t:.3} s the dot {p:?} left the free area");
                }
                if t >= 1.0 {
                    assert!(distance(p) < 4.0, "{pose:?}: at {t:.3} s the dot {p:?} is still {} pt from {steady:?}", distance(p));
                }
            }
            let entered = entered.expect("the dot comes into view");
            match pose {
                StartPose::FrameRoute => assert_eq!(entered, 0.0, "{pose:?}"),
                StartPose::Centred(_) => assert!(entered <= FLY_DURATION_S, "{pose:?}: in view only at {entered} s"),
            }
        }
    }

    #[test]
    fn a_jump_of_the_followed_subject_is_one_move_not_a_glide_across_the_station() {
        const HZ: f32 = 120.0;
        let mut camera = Camera::new(390, 844);
        assert!(camera.set_viewport(Viewport::new(390, 844).with_padding_pt(0.0, 0.0, 200.0, 0.0)));
        camera.set_scene_bounds(&Aabb { min: vec3(-200.0, -10.0, -200.0), max: vec3(200.0, 20.0, 200.0) });
        camera.set_mode(ViewMode::Oblique3d);
        camera.fly_to(None, None, None, Some(48.0), Some(3.0), None);
        camera.snap();
        camera.follow(Some(0.0), Some(0.0), Some(3.0));
        settle(&mut camera);
        // A position correction (or the demo's teleport) 60 m east, the heading turning through south.
        let at = [60.0, 0.0];
        camera.follow(Some(at[0]), Some(at[1]), Some(-3.0));
        let (mut out_since, mut longest_out, mut frames) = (None::<usize>, 0usize, 0);
        let mut fastest = 0.0f32;
        loop {
            let p = camera.snapshot(1.0).project(vec3(at[0], 0.0, -at[1]));
            if in_free_area((p.x, p.y)) {
                if let Some(since) = out_since.take() {
                    longest_out = longest_out.max(frames - since);
                }
            } else {
                out_since.get_or_insert(frames);
            }
            let x = camera.rig().x;
            if !camera.tick(1.0 / HZ) {
                break;
            }
            // The short way round, through ±π.
            assert!(wrap_angle(camera.rig().azimuth).abs() >= 3.0 - 1e-4, "through {}", camera.rig().azimuth);
            fastest = fastest.max((camera.rig().x - x).abs() * HZ);
            frames += 1;
            assert!(frames < 10 * HZ as usize, "never comes to rest");
        }
        assert!(out_since.is_none(), "the dot ends off-screen");
        assert!(longest_out as f32 / HZ <= FLY_DURATION_S, "the dot is out of view for {} s", longest_out as f32 / HZ);
        // One eased move: it lands with the move, at Kanizu's speed for 60 m, not after seconds at 55 m/s.
        assert!(frames as f32 / HZ <= FLY_DURATION_S + 0.02, "{} s to settle", frames as f32 / HZ);
        assert!(fastest <= 60.0 * 4.0 / FLY_DURATION_S * 1.01, "{fastest} m/s");
        assert_eq!((camera.rig().x, camera.rig().n), (at[0], at[1]));
    }

    #[test]
    fn following_onto_another_storey_lands_the_focus_and_the_floor_together() {
        let mut camera = Camera::new(390, 844);
        camera.set_mode(ViewMode::Oblique3d);
        camera.fly_to(None, None, None, Some(48.0), None, None);
        camera.snap();
        camera.follow(Some(0.0), Some(0.0), None);
        settle(&mut camera);
        // Off a lift two storeys up, 8 m further on: near enough to chase, but on another floor.
        camera.set_focus_elevation(9.0);
        camera.follow(Some(8.0), Some(0.0), None);
        let mut frames = 0;
        while camera.tick(1.0 / 60.0) {
            frames += 1;
            let rig = camera.rig();
            // The focus moves with the floor, on the same easing: no sideways drift after the storey has landed.
            let floor = rig.y_m / 9.0;
            let along = rig.x / 8.0;
            assert!((floor - along).abs() < 1e-3, "frame {frames}: {floor} of the way up, {along} of the way along");
        }
        assert!(frames <= 40, "{frames} frames");
        assert_eq!((camera.rig().x, camera.rig().y_m), (8.0, 9.0));
    }

    #[test]
    fn releasing_a_followed_value_mid_move_restarts_it_from_where_it_is() {
        // The bearing follows while a move of the span runs; a plain move then names the bearing it
        // already follows towards. The hand-back must ease from where the bearing is, not jump to the
        // stale path the span's move was started with.
        let mut camera = Camera::new(800, 800);
        camera.set_mode(ViewMode::Oblique3d);
        camera.snap();
        camera.follow(None, None, Some(1.0));
        camera.fly_to(None, None, None, Some(60.0), None, None);
        for _ in 0..12 {
            camera.tick(1.0 / 60.0);
        }
        let here = camera.rig().azimuth;
        assert!(here > AZIMUTH_3D + 0.1 && here < 0.9, "{here}");
        camera.fly_to(None, None, None, None, Some(1.0), None);
        camera.tick(1.0 / 60.0);
        let step = camera.rig().azimuth - here;
        let fresh = (1.0 - here) * ease_out_quart(1.0 / 60.0 / FLY_DURATION_S);
        assert!((step - fresh).abs() < 1e-4, "a step of {step} rad, where a move started from here takes {fresh}");
    }

    /// A phone in portrait with a 200 pt sheet, following a subject at the origin with a 48 m span,
    /// north up, at rest.
    fn following_on_a_phone(mode: ViewMode) -> Camera {
        following_on_a_phone_padded(mode, [0.0, 0.0, 200.0, 0.0])
    }

    /// [`following_on_a_phone`] with this padding, `[top, right, bottom, left]`.
    fn following_on_a_phone_padded(mode: ViewMode, [top, right, bottom, left]: [f32; 4]) -> Camera {
        let mut camera = Camera::new(390, 844);
        assert!(camera.set_viewport(Viewport::new(390, 844).with_padding_pt(top, right, bottom, left)));
        camera.set_scene_bounds(&Aabb { min: vec3(-200.0, -10.0, -200.0), max: vec3(200.0, 20.0, 200.0) });
        camera.set_mode(mode);
        camera.fly_to(Some(0.0), Some(0.0), None, Some(48.0), Some(0.0), None);
        camera.snap();
        camera.follow(Some(0.0), Some(0.0), Some(0.0));
        settle(&mut camera);
        assert!(!camera.catch_up);
        camera
    }

    /// Ticks at 120 Hz until the camera rests, the subject at `at` standing still. Returns the seconds it
    /// took and the longest the subject spent off the free area on the way.
    fn time_to_reach(camera: &mut Camera, at: [f32; 2]) -> (f32, f32) {
        const HZ: f32 = 120.0;
        let (mut frames, mut out_since, mut longest_out) = (0usize, None::<usize>, 0usize);
        loop {
            let p = camera.snapshot(1.0).project(vec3(at[0], 0.0, -at[1]));
            if in_free_area((p.x, p.y)) {
                if let Some(since) = out_since.take() {
                    longest_out = longest_out.max(frames - since);
                }
            } else {
                out_since.get_or_insert(frames);
            }
            if !camera.tick(1.0 / HZ) {
                break;
            }
            frames += 1;
            assert!(frames < 10 * HZ as usize, "never comes to rest");
        }
        assert!(out_since.is_none(), "the subject ends off the free area");
        (frames as f32 / HZ, longest_out as f32 / HZ)
    }

    #[test]
    fn a_subject_off_the_side_of_a_portrait_screen_is_caught_up_not_glided_to() {
        // Half the span is 24 m, but a portrait phone shows only about 11 m either side of the centre at
        // span 48: each of these is off the screen, and gliding there would take seconds.
        for mode in [ViewMode::Plan2d, ViewMode::Oblique3d] {
            for east in [12.0, 20.0, 23.9] {
                let mut camera = following_on_a_phone(mode);
                camera.follow(Some(east), Some(0.0), Some(0.0));
                let (arrived, off) = time_to_reach(&mut camera, [east, 0.0]);
                assert!(arrived <= FLY_DURATION_S + 0.02, "{mode:?}, {east} m east: arrives after {arrived} s");
                assert!(off <= FLY_DURATION_S, "{mode:?}, {east} m east: off the free area for {off} s");
                assert_eq!((camera.rig().x, camera.rig().n), (east, 0.0));
            }
        }
    }

    #[test]
    fn a_walker_never_sets_off_a_catch_up() {
        // Heading-up behind a traveller walking north, at a walking pace and at the demo's fastest (8×).
        const HZ: f32 = 120.0;
        for mode in [ViewMode::Plan2d, ViewMode::Oblique3d] {
            for speed in [1.25, 10.0] {
                let mut camera = following_on_a_phone(mode);
                for frame in 0..(10.0 * HZ) as usize {
                    let t = frame as f32 / HZ;
                    camera.follow(Some(0.0), Some(speed * t), Some(0.0));
                    camera.fly_to(None, None, None, Some(48.0), None, None);
                    camera.tick(1.0 / HZ);
                    assert!(!camera.catch_up, "{mode:?} at {speed} m/s: a catch-up at {t:.3} s");
                }
                let p = camera.snapshot(1.0).project(vec3(0.0, 0.0, -speed * 10.0));
                assert!(in_free_area((p.x, p.y)), "{mode:?} at {speed} m/s: the walker is at {p:?}");
            }
        }
    }

    #[test]
    fn an_overview_and_a_follow_straight_after_a_catch_up_catch_up_again() {
        // A far follow starts a catch-up; the overview (`map.frame_route`) takes the focus over before it
        // lands, and following resumes at once: the subject, far from the overview, is one move away again.
        for mode in [ViewMode::Plan2d, ViewMode::Oblique3d] {
            let mut camera = following_on_a_phone(mode);
            camera.follow(Some(60.0), Some(0.0), Some(0.0));
            for _ in 0..12 {
                camera.tick(1.0 / 120.0);
            }
            assert!(camera.catch_up);
            let route = [vec3(-120.0, 0.0, 0.0), vec3(-80.0, 0.0, -20.0)];
            camera.frame_points(&route, 1.0, FrameOptions { min_span: Some(40.0), margin_pt: Some(72.0) });
            for _ in 0..12 {
                camera.tick(1.0 / 120.0);
            }
            camera.follow(Some(60.0), Some(0.0), Some(0.0));
            camera.fly_to(None, None, None, Some(48.0), None, None);
            let (arrived, off) = time_to_reach(&mut camera, [60.0, 0.0]);
            assert!(arrived <= FLY_DURATION_S + 0.02, "{mode:?}: arrives after {arrived} s");
            assert!(off <= FLY_DURATION_S, "{mode:?}: off the free area for {off} s");
        }
    }

    #[test]
    fn a_catch_up_from_a_view_already_moving_lands_without_overshoot() {
        // Behind a traveller at 10 m/s, the view glides north at that pace; the traveller is then put
        // 60 m east and stays there. The move starts from where the view is, at no jump, and lands on the
        // subject with the move, without carrying the glide past it.
        const HZ: f32 = 120.0;
        for mode in [ViewMode::Plan2d, ViewMode::Oblique3d] {
            let mut camera = following_on_a_phone(mode);
            let mut north = 0.0;
            for frame in 0..(3.0 * HZ) as usize {
                north = 10.0 * frame as f32 / HZ;
                camera.follow(Some(0.0), Some(north), Some(0.0));
                camera.tick(1.0 / HZ);
            }
            assert!(camera.vel.n > 9.0, "{mode:?}: gliding at {} m/s", camera.vel.n);
            let at = [60.0, north];
            camera.follow(Some(at[0]), Some(at[1]), Some(0.0));
            let start = camera.rig();
            let (mut last, mut frames) = (start, 0);
            let fastest = (at[0] - start.x).hypot(at[1] - start.n) * 4.0 / FLY_DURATION_S / HZ;
            while camera.tick(1.0 / HZ) {
                let rig = camera.rig();
                let step = (rig.x - last.x).hypot(rig.n - last.n);
                assert!(step <= fastest * 1.05 + 0.1 / HZ * 10.0, "{mode:?}: a step of {step} m at frame {frames}");
                // Straight in: neither value ever goes past the subject.
                assert!(rig.x <= at[0] + 1e-3 && rig.n <= at[1] + 1e-3, "{mode:?}: past the subject at {:?}", (rig.x, rig.n));
                last = rig;
                frames += 1;
                assert!(frames < 10 * HZ as usize, "never comes to rest");
            }
            assert!(frames as f32 / HZ <= FLY_DURATION_S + 0.02, "{mode:?}: {} s to land", frames as f32 / HZ);
            assert_eq!((camera.rig().x, camera.rig().n), (at[0], at[1]));
        }
    }

    #[test]
    fn a_wide_station_fits_a_portrait_phone_beside_its_floor_rail() {
        // A station 160 m east to west on a phone in portrait, a floor rail covering the right 64 pt:
        // the zoom-out limit, 400 m of height, shows only 185 m across, less than the station and its margins.
        let mut camera = Camera::new(390, 844);
        assert!(camera.set_viewport(Viewport::new(390, 844).with_padding_pt(140.0, 64.0, 120.0, 0.0)));
        let bounds = Aabb { min: vec3(-80.0, -7.0, -43.0), max: vec3(80.0, 14.0, 48.0) };
        camera.set_scene_bounds(&bounds);
        let corners = [vec3(-80.0, 0.0, -43.0), vec3(80.0, 0.0, -43.0), vec3(-80.0, 0.0, 48.0), vec3(80.0, 0.0, 48.0)];
        camera.frame_points(&corners, 1.0, FrameOptions::default());
        camera.snap();
        let snap = camera.snapshot(1.0);
        let [x0, y0, x1, y1] = snap.free_area();
        for c in corners {
            let p = snap.project(c);
            assert!(p.x >= x0 && p.x <= x1 && p.y >= y0 && p.y <= y1, "{c:?} at {p:?} outside {:?}", snap.free_area());
        }
        // A pinch can zoom out that far too, and no further than the same limit on a landscape screen.
        camera.gesture(195.0, 422.0, 0.0, 0.0, MIN_ZOOM_STEP, 0.0, 0.0);
        assert!(camera.rig().span * 390.0 / 844.0 >= 400.0 - 1e-3, "{} m across", camera.rig().span * 390.0 / 844.0);
        let mut wide = Camera::new(844, 390);
        wide.set_scene_bounds(&bounds);
        wide.gesture(422.0, 195.0, 0.0, 0.0, MIN_ZOOM_STEP, 0.0, 0.0);
        assert_eq!(wide.rig().span, 400.0);
    }
    #[test]
    fn turning_the_phone_at_the_widest_zoom_eases_in_and_a_pinch_stays_proportional() {
        // Portrait at the widest zoom (866 m of height: 400 m across), then landscape, where 400 m of height is the most.
        let mut camera = Camera::new(390, 844);
        camera.set_scene_bounds(&Aabb { min: vec3(-80.0, -7.0, -43.0), max: vec3(80.0, 14.0, 48.0) });
        camera.gesture(195.0, 422.0, 0.0, 0.0, MIN_ZOOM_STEP, 0.0, 0.0);
        let widest = camera.rig().span;
        assert!(widest > 800.0, "{widest}");
        assert!(camera.set_viewport(Viewport::new(844, 390)));
        let limit = camera.widest_span();
        assert_eq!(limit, 400.0);
        // Easing in: no single step takes a large part of the way, and it lands within the limit.
        let mut last = camera.rig().span;
        let mut steps = 0;
        while camera.tick(1.0 / 60.0) {
            let span = camera.rig().span;
            assert!((last - span).abs() < (widest - limit) * 0.15, "a step from {last} to {span}");
            last = span;
            steps += 1;
            if steps == 6 {
                // A 2% pinch mid-way changes the span by about 2%, wherever the limit is.
                let before = camera.rig().span;
                assert!(before > limit, "{before}");
                camera.gesture(422.0, 195.0, 0.0, 0.0, 1.02, 0.0, 0.0);
                let ratio = before / camera.rig().span;
                assert!((ratio - 1.02).abs() < 1e-3, "{before} to {}", camera.rig().span);
                // Zooming out from beyond the limit goes no further out.
                let held = camera.rig().span;
                camera.gesture(422.0, 195.0, 0.0, 0.0, 0.9, 0.0, 0.0);
                assert_eq!(camera.rig().span, held);
            }
            assert!(steps < 600, "never rests");
        }
        // Without the pinch the view eases all the way in to the limit.
        let mut camera = Camera::new(390, 844);
        camera.gesture(195.0, 422.0, 0.0, 0.0, MIN_ZOOM_STEP, 0.0, 0.0);
        assert!(camera.set_viewport(Viewport::new(844, 390)));
        while camera.tick(1.0 / 60.0) {}
        assert_eq!(camera.rig().span, 400.0);
        // There, a 2% pinch is 2%.
        camera.gesture(422.0, 195.0, 0.0, 0.0, 1.02, 0.0, 0.0);
        assert!((400.0 / camera.rig().span - 1.02).abs() < 1e-3, "{}", camera.rig().span);
    }

    /// Heading-up behind a traveller walking north at `speed` for `seconds`, ticked at 120 Hz with a fix a
    /// frame: how many catch-ups it set off.
    fn catch_ups_behind_a_walker(camera: &mut Camera, speed: f32, seconds: f32) -> usize {
        const HZ: f32 = 120.0;
        let mut started = 0;
        for frame in 0..(seconds * HZ) as usize {
            let t = frame as f32 / HZ;
            camera.follow(Some(0.0), Some(speed * t), Some(0.0));
            camera.fly_to(None, None, None, Some(48.0), None, None);
            let was = camera.catch_up;
            camera.tick(1.0 / HZ);
            started += usize::from(camera.catch_up && !was);
        }
        started
    }

    #[test]
    fn a_walker_under_a_tall_sheet_sets_off_no_catch_up() {
        // A 590 pt sheet leaves the top 254 pt: at 10 m/s the walker leads the spring by 8 m, out of the top of
        // that, which is the spring keeping pace, not a subject out of its reach.
        for mode in [ViewMode::Plan2d, ViewMode::Oblique3d] {
            for speed in [1.25, 10.0] {
                let mut camera = following_on_a_phone_padded(mode, [0.0, 0.0, 590.0, 0.0]);
                assert_eq!(catch_ups_behind_a_walker(&mut camera, speed, 10.0), 0, "{mode:?} at {speed} m/s");
            }
        }
    }

    #[test]
    fn padding_taller_than_the_view_counts_as_none() {
        // 500 pt at the top and 500 at the bottom of an 844 pt view leave no free area: the whole view is taken instead.
        for mode in [ViewMode::Plan2d, ViewMode::Oblique3d] {
            for speed in [0.0, 1.25, 10.0] {
                let mut camera = following_on_a_phone_padded(mode, [500.0, 0.0, 500.0, 0.0]);
                assert_eq!(catch_ups_behind_a_walker(&mut camera, speed, 20.0), 0, "{mode:?} at {speed} m/s");
            }
            let mut camera = following_on_a_phone_padded(mode, [0.0, 300.0, 0.0, 300.0]);
            assert_eq!(catch_ups_behind_a_walker(&mut camera, 1.25, 20.0), 0, "{mode:?}, sides");
        }
        let snapshot = |padding: [f32; 4]| {
            let mut camera = Camera::new(390, 844);
            assert!(camera.set_viewport(Viewport::new(390, 844).with_padding_pt(padding[0], padding[1], padding[2], padding[3])));
            camera.snapshot(1.0).free_area()
        };
        assert_eq!(snapshot([500.0, 0.0, 500.0, 0.0]), [0.0, 0.0, 390.0, 844.0]);
        assert_eq!(snapshot([500.0, 300.0, 500.0, 300.0]), [0.0, 0.0, 390.0, 844.0]);
        assert_eq!(snapshot([100.0, 200.0, 344.0, 190.0]), [0.0, 100.0, 390.0, 844.0 - 344.0]);
        assert_eq!(snapshot([100.0, 64.0, 200.0, 0.0]), [0.0, 100.0, 326.0, 644.0]);
    }

    #[test]
    fn a_subject_within_the_margin_of_the_free_area_is_caught_up() {
        // 2D, north up, 844 / 48 pt a metre: a subject 10 pt inside the right edge, and one 10 pt above the
        // sheet, are too near the edge for the spring, which would glide them in for seconds.
        let pt_per_m = 844.0 / 48.0;
        // The focus shows at the free area's centre, (195, 322).
        for (east, north) in [((195.0 - 10.0) / pt_per_m, 0.0), (0.0, -(644.0 - 10.0 - 322.0) / pt_per_m)] {
            let mut camera = following_on_a_phone(ViewMode::Plan2d);
            camera.follow(Some(east), Some(north), Some(0.0));
            camera.tick(1.0 / 120.0);
            assert!(camera.catch_up, "({east}, {north})");
        }
        // 30 pt inside the edge it is in the spring's reach.
        let mut camera = following_on_a_phone(ViewMode::Plan2d);
        camera.follow(Some((195.0 - 30.0) / pt_per_m), Some(0.0), Some(0.0));
        camera.tick(1.0 / 120.0);
        assert!(!camera.catch_up);
    }

    /// The centre of the area `padding` leaves free on a 390 × 844 view.
    fn free_centre(padding: [f32; 4]) -> (f32, f32) {
        let [x0, y0, x1, y1] = free_area([390.0, 844.0], padding);
        ((x0 + x1) * 0.5, (y0 + y1) * 0.5)
    }

    #[test]
    fn following_puts_the_traveller_at_the_centre_of_the_free_area() {
        for mode in [ViewMode::Plan2d, ViewMode::Oblique3d] {
            for bottom in [200.0, 590.0] {
                let padding = [0.0, 0.0, bottom, 0.0];
                let (cx, cy) = free_centre(padding);
                let camera = following_on_a_phone_padded(mode, padding);
                let p = camera.snapshot(1.0).project(vec3(0.0, 0.0, 0.0));
                assert!(
                    (p.x - cx).abs() < 0.5 && (p.y - cy).abs() < 0.5,
                    "{mode:?}, {bottom} pt sheet: the dot at {p:?}, the free area's centre at ({cx}, {cy})"
                );
                // Walking north, heading-up: the focus stays on the free area's centre and the walker leads it by the
                // spring's lag, 2 / FOLLOW_OMEGA s of the walk, straight up the screen.
                for speed in [1.25, 10.0] {
                    let mut camera = following_on_a_phone_padded(mode, padding);
                    assert_eq!(catch_ups_behind_a_walker(&mut camera, speed, 6.0), 0, "{mode:?}, {bottom} pt sheet, {speed} m/s");
                    let rig = camera.rig();
                    let snap = camera.snapshot(1.0);
                    let focus = snap.project(vec3(rig.x, 0.0, -rig.n));
                    assert!((focus.x - cx).abs() < 0.5 && (focus.y - cy).abs() < 0.5, "{mode:?}, {bottom} pt sheet, {speed} m/s: focus at {focus:?}");
                    let walker = speed * (6.0 - 1.0 / 120.0);
                    let lag = walker - rig.n;
                    assert!((lag - speed * 2.0 / FOLLOW_OMEGA).abs() < 0.05 * speed, "{mode:?}, {bottom} pt sheet, {speed} m/s: lags {lag} m");
                    let dot = snap.project(vec3(0.0, 0.0, -walker));
                    assert!((dot.x - cx).abs() < 0.5 && dot.y < cy, "{mode:?}, {bottom} pt sheet, {speed} m/s: the walker at {dot:?}");
                }
            }
        }
    }

    #[test]
    fn a_new_padding_eases_a_followed_view_to_the_new_centre() {
        const HZ: f32 = 120.0;
        for mode in [ViewMode::Plan2d, ViewMode::Oblique3d] {
            let mut camera = following_on_a_phone_padded(mode, [0.0, 0.0, 200.0, 0.0]);
            let dot = |camera: &Camera| camera.snapshot(1.0).project(Vec3::ZERO);
            let from = dot(&camera);
            let to = free_centre([0.0, 0.0, 590.0, 0.0]);
            assert!(camera.set_viewport(Viewport::new(390, 844).with_padding_pt(0.0, 0.0, 590.0, 0.0)));
            // Nothing jumps when the padding comes: the first step is the first step of an eased move.
            assert_eq!(dot(&camera), from, "{mode:?}");
            let fastest = (to.1 - from.y).abs() * 4.0 / FLY_DURATION_S / HZ;
            let (mut last, mut frames) = (from, 0);
            while camera.tick(1.0 / HZ) {
                let p = dot(&camera);
                assert!((p.y - last.y).abs() <= fastest * 1.01 && (p.x - last.x).abs() < 1e-3, "{mode:?}: a step from {last:?} to {p:?}");
                last = p;
                frames += 1;
                assert!(frames < 10 * HZ as usize);
            }
            assert!(frames as f32 / HZ <= FLY_DURATION_S + 0.02, "{mode:?}: {frames} frames");
            assert!((last.x - to.0).abs() < 0.5 && (last.y - to.1).abs() < 0.5, "{mode:?}: rests at {last:?}, not {to:?}");
        }
    }

    #[test]
    fn a_view_the_user_moved_stays_put_when_the_padding_changes() {
        for mode in [ViewMode::Plan2d, ViewMode::Oblique3d] {
            let mut camera = Camera::new(390, 844);
            assert!(camera.set_viewport(Viewport::new(390, 844).with_padding_pt(140.0, 0.0, 120.0, 0.0)));
            camera.set_mode(mode);
            camera.frame_points(&[vec3(-60.0, 0.0, 30.0), vec3(80.0, 0.0, -45.0)], 1.0, FrameOptions::default());
            camera.snap();
            let probe = vec3(12.0, 0.0, -7.0);
            // Framed: a new padding moves the picture with the free area's centre …
            let framed = camera.snapshot(1.0).project(probe);
            assert!(camera.set_viewport(Viewport::new(390, 844).with_padding_pt(140.0, 0.0, 300.0, 0.0)));
            settle(&mut camera);
            let moved = camera.snapshot(1.0).project(probe);
            assert!((moved.y - framed.y + 90.0).abs() < 0.5, "{mode:?}: {framed:?} → {moved:?}");
            // … but once the user drags it, the picture stays where it is.
            camera.pan_points(10.0, 0.0);
            settle(&mut camera);
            let held = camera.snapshot(1.0).project(probe);
            assert!(camera.set_viewport(Viewport::new(390, 844).with_padding_pt(140.0, 0.0, 120.0, 0.0)));
            settle(&mut camera);
            assert_eq!(camera.snapshot(1.0).project(probe), held, "{mode:?}");
            // So does a view a camera command released.
            camera.frame_points(&[vec3(-60.0, 0.0, 30.0), vec3(80.0, 0.0, -45.0)], 1.0, FrameOptions::default());
            camera.release_centre();
            settle(&mut camera);
            let held = camera.snapshot(1.0).project(probe);
            assert!(camera.set_viewport(Viewport::new(390, 844).with_padding_pt(140.0, 0.0, 300.0, 0.0)));
            settle(&mut camera);
            assert_eq!(camera.snapshot(1.0).project(probe), held, "{mode:?}");
        }
    }

    #[test]
    fn a_gesture_while_the_shift_eases_keeps_the_map_under_the_finger() {
        // Following, the sheet rises from 200 to 590 pt, and three frames into the shift's ease a finger lands.
        let start = |mode| {
            let mut camera = following_on_a_phone_padded(mode, [0.0, 0.0, 200.0, 0.0]);
            assert!(camera.set_viewport(Viewport::new(390, 844).with_padding_pt(0.0, 0.0, 590.0, 0.0)));
            for _ in 0..3 {
                camera.tick(1.0 / 60.0);
            }
            camera
        };
        let held = |camera: &mut Camera, world: Vec3, at: Projected, what: &str| {
            for frame in 0..60 {
                camera.tick(1.0 / 60.0);
                let p = camera.snapshot(1.0).project(world);
                assert!((p.x - at.x).abs() < 0.05 && (p.y - at.y).abs() < 0.05, "{what}: frame {frame}, {at:?} slid to {p:?}");
            }
        };
        for mode in [ViewMode::Plan2d, ViewMode::Oblique3d] {
            // A drag of 1 pt, then the finger holds still.
            let mut camera = start(mode);
            let grabbed = vec3(3.0, 0.0, -4.0);
            camera.pan_points(0.0, 1.0);
            let at = camera.snapshot(1.0).project(grabbed);
            held(&mut camera, grabbed, at, &format!("{mode:?} drag"));
            // A pinch through the touch gesture.
            let mut camera = start(mode);
            let (px, py) = (200.0, 150.0);
            let ray = camera.snapshot(1.0).screen_ray(px, py);
            let pinned = ray.at(-ray.origin.y / ray.dir.y);
            camera.gesture(px, py, 0.0, 0.0, 1.05, 0.0, 0.0);
            let at = camera.snapshot(1.0).project(pinned);
            held(&mut camera, pinned, at, &format!("{mode:?} pinch"));
            // A twist turns about the focus where it shows.
            let mut camera = start(mode);
            camera.orbit(0.2, 0.0);
            let focus = vec3(camera.rig().x, 0.0, -camera.rig().n);
            let at = camera.snapshot(1.0).project(focus);
            held(&mut camera, focus, at, &format!("{mode:?} twist"));
        }
    }

    #[test]
    fn a_pinch_above_the_horizon_scales_about_where_the_focus_shows() {
        // Shifted down by a tall top padding and tilted near level, the view has sky at the top: a pinch there has
        // no ground point to hold, and scales about the focus as a plan would. The same view unshifted shows the
        // same picture moved up by the shift, so a pinch at the same place in the picture moves it the same way.
        let mut shifted = following_on_a_phone_padded(ViewMode::Oblique3d, [500.0, 0.0, 0.0, 0.0]);
        shifted.orbit(0.0, MAX_TILT);
        shifted.snap();
        let mut bare = shifted.clone();
        (bare.goal.shift_x, bare.goal.shift_y) = (0.0, 0.0);
        bare.snap();
        let [sx, sy] = [shifted.rig().shift_x, shifted.rig().shift_y];
        assert!(sy > 200.0, "{:?}", shifted.rig());
        let (px, py) = (100.0, 200.0);
        assert!(shifted.focus_plane_point(px, py).is_none() && bare.focus_plane_point(px - sx, py - sy).is_none());
        shifted.zoom_about(0.5, px, py);
        bare.zoom_about(0.5, px - sx, py - sy);
        let (a, b) = (shifted.rig(), bare.rig());
        assert!(a.span < 40.0, "{a:?}");
        assert!((a.x - b.x).abs() < 1e-3 && (a.n - b.n).abs() < 1e-3 && a.span == b.span, "{a:?} against {b:?}");
    }

    #[test]
    fn taps_and_drags_are_exact_with_a_shifted_projection() {
        for mode in [ViewMode::Plan2d, ViewMode::Oblique3d] {
            let mut camera = following_on_a_phone_padded(mode, [0.0, 0.0, 590.0, 0.0]);
            assert!(camera.rig().shift_y < -200.0, "{:?}", camera.rig());
            let snap = camera.snapshot(1.0);
            // A tap's ray passes through what is drawn under it.
            let world = vec3(3.0, 0.0, -4.0);
            let p = snap.project(world);
            let ray = snap.screen_ray(p.x, p.y);
            let t = (world - ray.origin).dot(ray.dir) / ray.dir.dot(ray.dir);
            assert!((ray.at(t) - world).length() < 0.01, "{mode:?}: misses by {}", (ray.at(t) - world).length());
            // A pinch keeps the point under the fingers where it is.
            let (px, py) = (300.0, 120.0);
            let ray = snap.screen_ray(px, py);
            let pinned = ray.at(-ray.origin.y / ray.dir.y);
            camera.zoom_about(0.6, px, py);
            let after = camera.snapshot(1.0).project(pinned);
            assert!((after.x - px).abs() < 0.25 && (after.y - py).abs() < 0.25, "{mode:?}: the pinched point drifted to {after:?}");
        }
        // A drag in the plan carries the point under the finger exactly.
        let mut camera = following_on_a_phone_padded(ViewMode::Plan2d, [0.0, 0.0, 590.0, 0.0]);
        let grabbed = vec3(3.0, 0.0, -4.0);
        let start = camera.snapshot(1.0).project(grabbed);
        camera.pan_points(37.0, -22.0);
        let after = camera.snapshot(1.0).project(grabbed);
        assert!((after.x - start.x - 37.0).abs() < 0.01 && (after.y - start.y + 22.0).abs() < 0.01, "{start:?} → {after:?}");
    }

    #[test]
    fn no_padding_leaves_the_projection_as_it_was() {
        for mode in [ViewMode::Plan2d, ViewMode::Oblique3d] {
            let mut camera = Camera::new(1280, 800);
            camera.set_mode(mode);
            camera.frame_points(&[vec3(-60.0, 0.0, 30.0), vec3(80.0, 10.0, -45.0)], 1.0, FrameOptions::default());
            camera.follow(Some(3.0), Some(4.0), None);
            settle(&mut camera);
            let snap = camera.snapshot(1.0);
            assert_eq!((snap.rig.shift_x, snap.rig.shift_y), (0.0, 0.0));
            let c = snap.rig;
            let aspect = 1280.0 / 800.0;
            let ortho = Mat4::orthographic_rh(c.span * 0.5 * aspect, c.span * 0.5, snap.near, snap.far);
            let persp = Mat4::perspective_rh(FOV_Y_RAD, aspect, snap.near, snap.far);
            assert_eq!(snap.proj, ortho.lerp(persp, c.lens.clamp(0.0, 1.0)), "{mode:?}");
        }
    }

    #[test]
    fn padding_alone_never_pulls_in_a_zoom_beyond_the_limit() {
        // Turned to landscape at the widest portrait zoom, then pinched: the view is beyond the landscape limit,
        // where the user put it. A sheet changing detent must not pull it in.
        let mut camera = Camera::new(390, 844);
        camera.set_scene_bounds(&Aabb { min: vec3(-80.0, -7.0, -43.0), max: vec3(80.0, 14.0, 48.0) });
        camera.gesture(195.0, 422.0, 0.0, 0.0, MIN_ZOOM_STEP, 0.0, 0.0);
        assert!(camera.set_viewport(Viewport::new(844, 390)));
        for _ in 0..6 {
            camera.tick(1.0 / 60.0);
        }
        camera.gesture(422.0, 195.0, 0.0, 0.0, 1.02, 0.0, 0.0);
        let span = camera.rig().span;
        assert!(span > camera.widest_span(), "{span}");
        assert!(camera.set_viewport(Viewport::new(844, 390).with_padding_pt(0.0, 0.0, 120.0, 0.0)));
        settle(&mut camera);
        assert_eq!(camera.rig().span, span);
        // A new size still eases it in to the limit.
        assert!(camera.set_viewport(Viewport::new(845, 390).with_padding_pt(0.0, 0.0, 120.0, 0.0)));
        settle(&mut camera);
        assert_eq!(camera.rig().span, camera.widest_span());
    }

    /// A 390 × 844 phone with typical chrome: a search bar, the browse sheet at rest (184 pt), and at the right
    /// edge a floor rail with the 2D/3D button under it, standing 12 pt in from the edge.
    const PHONE_PADDING: [f32; 4] = [126.0, 0.0, 184.0, 0.0];
    const PHONE_CONTROLS: [[f32; 4]; 2] = [[322.0, 134.0, 378.0, 318.0], [326.0, 326.0, 378.0, 374.0]];

    fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
        a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
    }

    #[test]
    fn a_station_is_framed_large_and_clear_of_the_controls() {
        // The synthetic station's footprint, about two to one, flat in the plan and stacked in 3D.
        let corners = |top: f32| {
            let mut out = Vec::new();
            for y in [0.0, top] {
                out.extend([vec3(-50.0, y, -25.0), vec3(50.0, y, -25.0), vec3(-50.0, y, 25.0), vec3(50.0, y, 25.0)]);
            }
            out
        };
        for (mode, points) in [(ViewMode::Plan2d, corners(0.0)), (ViewMode::Oblique3d, corners(-12.0))] {
            let mut camera = Camera::new(390, 844);
            let [t, r, b, l] = PHONE_PADDING;
            assert!(camera.set_viewport(Viewport::new(390, 844).with_padding_pt(t, r, b, l)));
            camera.set_scene_bounds(&Aabb { min: vec3(-50.0, -12.0, -25.0), max: vec3(50.0, 10.0, 25.0) });
            assert!(camera.set_obstacles(Obstacles::new(&PHONE_CONTROLS).unwrap()));
            camera.set_mode(mode);
            camera.frame_points(&points, 1.0, FrameOptions::default());
            settle(&mut camera);
            let snap = camera.snapshot(1.0);
            let (mut x0, mut y0, mut x1, mut y1) = (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
            for p in &points {
                let s = snap.project(*p);
                (x0, y0, x1, y1) = (x0.min(s.x), y0.min(s.y), x1.max(s.x), y1.max(s.y));
            }
            let free = snap.free_area();
            let extent = [x0, y0, x1, y1];
            eprintln!("{mode:?}: the station spans {extent:?}, {:.0} pt across", x1 - x0);
            assert!(x0 >= free[0] && y0 >= free[1] && x1 <= free[2] && y1 <= free[3], "{mode:?}: {extent:?} outside {free:?}");
            assert!(PHONE_CONTROLS.iter().all(|&c| !overlaps(extent, c)), "{mode:?}: {extent:?} under a control");
            // It fills the width, less a narrow margin either side: 85% and more of it.
            assert!(x1 - x0 >= 0.85 * (free[2] - free[0]), "{mode:?}: {} pt of {}", x1 - x0, free[2] - free[0]);
        }
    }

    #[test]
    fn the_largest_clear_rectangle_keeps_to_one_side_of_each_control_at_an_edge() {
        // A taller sheet than the browse one: 300 pt.
        let free = [0.0, 126.0, 390.0, 544.0];
        // Nothing at the edges: the free area itself, whatever the content.
        assert_eq!(clear_area(free, &[], [2.0, 1.0], 24.0), free);
        assert_eq!(clear_area(free, &[[150.0, 300.0, 200.0, 350.0]], [2.0, 1.0], 24.0), free, "a control in the middle is left to the labels");
        // A wide station goes below the controls, at the full width; a tall one beside them.
        assert_eq!(clear_area(free, &PHONE_CONTROLS, [2.0, 1.0], 24.0), [0.0, 318.0, 326.0, 544.0], "below the rail, beside the button under it");
        assert_eq!(clear_area(free, &PHONE_CONTROLS, [4.0, 1.0], 24.0), [0.0, 374.0, 390.0, 544.0], "below both");
        assert_eq!(clear_area(free, &PHONE_CONTROLS, [1.0, 3.0], 24.0), [0.0, 126.0, 322.0, 544.0]);
        // A point goes where the room is largest.
        assert_eq!(clear_area(free, &PHONE_CONTROLS, [0.0, 0.0], 24.0), [0.0, 126.0, 322.0, 544.0]);
        // No room clear of the controls fits the margin: the whole free area, the control over part of it.
        assert_eq!(clear_area(free, &[[0.0, 126.0, 390.0, 520.0]], [2.0, 1.0], 24.0), free);
    }

    #[test]
    fn a_clear_band_narrower_than_120_points_still_holds_the_whole_station() {
        // A 200 × 100 m station under a control that leaves only the bottom 100 pt of a 390 × 400 view clear.
        let obstacle = [60.0, 0.0, 390.0, 300.0];
        let points: Vec<Vec3> = [(-100.0, -50.0), (100.0, -50.0), (-100.0, 50.0), (100.0, 50.0)].map(|(x, z)| vec3(x, 0.0, z)).into();
        let mut camera = Camera::new(390, 400);
        camera.set_scene_bounds(&Aabb { min: vec3(-100.0, 0.0, -50.0), max: vec3(100.0, 0.0, 50.0) });
        assert!(camera.set_obstacles(Obstacles::new(&[obstacle]).unwrap()));
        camera.set_mode(ViewMode::Plan2d);
        camera.frame_points(&points, 1.0, FrameOptions::default());
        settle(&mut camera);
        let snap = camera.snapshot(1.0);
        let (mut x0, mut y0, mut x1, mut y1) = (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
        for p in &points {
            let s = snap.project(*p);
            (x0, y0, x1, y1) = (x0.min(s.x), y0.min(s.y), x1.max(s.x), y1.max(s.y));
        }
        let extent = [x0, y0, x1, y1];
        assert!(x0 > 0.0 && x1 < 390.0 && y0 > 300.0 && y1 < 400.0, "the station spans {extent:?}, outside the clear band [0, 300, 390, 400]");
        assert!(!overlaps(extent, obstacle), "{extent:?} under the control");
    }

    #[test]
    fn holding_low_tilt_does_not_prematurely_snap_or_freeze_other_channels() {
        let mut camera = Camera::new(1280, 800);
        camera.set_mode(ViewMode::Oblique3d);
        camera.snap();
        // Start concurrent follow (x, n) and elevation (y_m) channels.
        camera.follow(Some(30.0), Some(15.0), None);
        camera.set_focus_elevation(5.0);
        // Tilt down to 5° (< 8°) and hold fingers still for > 200 ms.
        let five_deg = 5.0_f32.to_radians();
        camera.orbit(0.0, five_deg - camera.rig().tilt);
        assert_eq!(camera.mode(), ViewMode::Oblique3d);
        for _ in 0..15 {
            camera.tick(1.0 / 60.0);
        }
        assert_eq!(camera.mode(), ViewMode::Oblique3d, "holding tilt at 5° for 250 ms must not prematurely snap to 2D");
        assert!((camera.rig().tilt - five_deg).abs() < 1e-4, "tilt stayed held at 5°");
        assert!(camera.rig().y_m > 0.5, "concurrent y_m tween must not freeze during tilt drag: y_m={}", camera.rig().y_m);
        assert!(camera.rig().x > 1.0 && camera.rig().n > 0.5, "concurrent follow spring must not freeze during tilt drag: {:?}", camera.rig());

        // Explicit release snaps cleanly to 0.0 2D ortho.
        assert!(camera.end_tilt_gesture());
        assert_eq!(camera.mode(), ViewMode::Plan2d);
        assert_eq!(camera.goal().tilt, 0.0);
        assert_eq!(camera.goal().lens, 0.0);
        settle(&mut camera);
        assert_eq!(camera.rig().tilt, 0.0);
        assert_eq!(camera.rig().lens, 0.0);
    }

    #[test]
    fn fly_to_couples_lens_and_mode_with_tilt() {
        let mut camera = Camera::new(1280, 800);
        assert_eq!(camera.mode(), ViewMode::Plan2d);
        camera.fly_to(None, None, None, None, None, Some(0.5));
        assert_eq!(camera.mode(), ViewMode::Oblique3d);
        let expected_lens = crate::blend::lens(crate::blend::tau_from_tilt(0.5));
        assert!((camera.goal().lens - expected_lens).abs() < 1e-6);

        camera.fly_to(None, None, None, None, None, Some(0.0));
        assert_eq!(camera.mode(), ViewMode::Plan2d);
        assert_eq!(camera.goal().tilt, 0.0);
        assert_eq!(camera.goal().lens, 0.0);
    }

    #[test]
    fn custom_fly_duration_eases_over_800ms_and_resets_after_one_move() {
        let mut camera = Camera::new(1280, 800);
        camera.fly_to(Some(0.0), Some(0.0), None, Some(40.0), Some(0.75), Some(0.9));
        camera.snap();

        // 800 ms arrival exit: ease span to 64 m while preserving tilt, mode, and azimuth.
        camera.set_next_fly_duration_s(0.8);
        camera.fly_to(Some(5.0), Some(3.0), None, Some(64.0), None, None);
        for _ in 0..42 {
            // 0.70 s: still moving (longer than default 0.65 s FLY_DURATION_S).
            assert!(camera.tick(1.0 / 60.0));
        }
        assert!(camera.rig().span < 64.0, "must still be easing at 0.70 s: {}", camera.rig().span);
        assert_eq!(camera.mode(), ViewMode::Oblique3d);
        assert!((camera.rig().azimuth - 0.75).abs() < 1e-6);
        assert!((camera.rig().tilt - 0.9).abs() < 1e-6);

        for _ in 0..10 {
            camera.tick(1.0 / 60.0);
        }
        assert!((camera.rig().span - 64.0).abs() < 1e-3);

        // Next fly_to reverts to default FLY_DURATION_S (0.65 s).
        camera.fly_to(Some(20.0), Some(0.0), None, None, None, None);
        for _ in 0..40 {
            camera.tick(1.0 / 60.0);
        }
        assert!((camera.rig().x - 20.0).abs() < 1e-3, "default 650 ms move should finish by 0.67 s");

        // A no-op fly_to (goal unchanged) still clears next_duration so it never leaks to a later move.
        camera.set_next_fly_duration_s(2.0);
        camera.fly_to(Some(20.0), Some(0.0), None, None, None, None);
        camera.fly_to(Some(35.0), Some(0.0), None, None, None, None);
        for _ in 0..42 {
            camera.tick(1.0 / 60.0);
        }
        assert!((camera.rig().x - 35.0).abs() < 1e-3, "stale 2.0 s override must not leak past a no-op fly_to");
    }

    #[test]
    fn centre_on_free_area_then_release_updates_shift_once_without_tracking_later_padding() {
        let mut camera = Camera::new(411, 914);
        assert!(camera.set_viewport(Viewport::new(411, 914).with_padding_pt(114.0, 0.0, 236.0, 0.0)));
        camera.centre_on_free_area();
        camera.release_centre();
        settle(&mut camera);
        assert!((camera.rig().shift_y - (-61.0)).abs() < 0.01, "portrait shift_y {}", camera.rig().shift_y);

        // Viewport rotates to landscape while centre is released: shift_y must not auto-update.
        assert!(camera.set_viewport(Viewport::new(914, 411).with_padding_pt(92.0, 0.0, 188.0, 0.0)));
        settle(&mut camera);
        assert!((camera.rig().shift_y - (-61.0)).abs() < 0.01, "rotation must not move shift_y {}", camera.rig().shift_y);

        // Explicit centre_on_free_area + release_centre adopts the new free area once.
        camera.centre_on_free_area();
        camera.release_centre();
        settle(&mut camera);
        assert!((camera.rig().shift_y - (-48.0)).abs() < 0.01, "landscape shift_y {}", camera.rig().shift_y);

        // Later padding changes leave shift_y untouched again.
        assert!(camera.set_viewport(Viewport::new(914, 411).with_padding_pt(92.0, 0.0, 56.0, 0.0)));
        settle(&mut camera);
        assert!((camera.rig().shift_y - (-48.0)).abs() < 0.01, "later padding must not move shift_y {}", camera.rig().shift_y);
    }
}
