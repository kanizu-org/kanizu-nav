//! The active-navigation camera director and the traveller's display position.
//!
//! The shells keep the view on the traveller with follow moves
//! ([`Camera::follow`]); while a trip is under way the director shapes those
//! moves, frame by frame, before the camera ticks:
//!
//! - **Look-ahead lead.** Heading-up, the traveller shows [`LEAD_FRACTION`]
//!   of the free area's height below its centre ([`Camera::set_follow_lead`]),
//!   in the lower third of the map above the nav sheet, leaving the way ahead
//!   open. The orbit pivot stays on the traveller: only the principal point
//!   ([`Rig::shift_y`](crate::camera::Rig::shift_y)) moves.
//! - **Exit-axis-up `Orient`.** Just off a lift, escalator or stair, the
//!   bearing turns to the route's exit axis, so the ribbon bends on screen the
//!   way the banner's arrow does.
//! - **The user's 2D/3D choice stands.** The director never touches the mode,
//!   the tilt or the span, and it turns the bearing only in a heading-up view.
//! - **One axis at a time.** When the storey changes under a followed view the
//!   floor settles first, with the focus and the bearing held; then the focus
//!   pans to the traveller; only then does the bearing turn. No spin, zoom and
//!   floor pop at once.
//!
//! [`DisplayGlide`] decouples the drawn dot from the cadence of position
//! fixes; [`halo_alpha`] fades the accuracy halo as confidence rises.

use crate::camera::{Camera, FLY_DURATION_S};
use crate::math::{spring_step, wrap_angle};

/// How far below the free area's centre a heading-up followed traveller
/// shows, as a fraction of the free area's height: about two thirds of the
/// way down it, in its lower third.
pub const LEAD_FRACTION: f32 = 0.19;
/// How long the storey settles before the focus pans, seconds.
pub const FLOOR_HOLD_S: f32 = FLY_DURATION_S;
/// The shortest the focus pans before the bearing turns, seconds.
pub const PAN_HOLD_S: f32 = FLY_DURATION_S;
/// The pan is done once the focus is this close to the traveller, metres…
pub const PAN_SETTLED_M: f32 = 0.35;
/// …or after this long at most, seconds, so a traveller walking on never holds the bearing.
pub const PAN_MAX_S: f32 = 2.5;

/// What the director needs from the trip in progress: a plain copy of the
/// part of the session's nav view that shapes the camera.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NavCue {
    /// A trip is under way.
    pub active: bool,
    /// The trip has just stepped off a connector and is orienting itself.
    pub orient: bool,
    /// Outward exit axis while orienting, compass degrees clockwise from north.
    pub exit_axis_deg: Option<f32>,
}

/// Where the director is in a storey change.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Sequence {
    /// Following as the shell asks, with the exit axis while orienting.
    Free,
    /// The storey changed `elapsed` seconds ago: the focus and the bearing are
    /// held where they were, `[x, n, azimuth]`, then the bearing alone.
    FloorChange { elapsed: f32, held: [f32; 3] },
}

/// The phase of a storey change, for tests and tracing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    /// Not changing storeys: every axis follows.
    All,
    /// The storey settles; focus and bearing hold.
    Floor,
    /// The focus pans; the bearing holds.
    Pan,
}

/// The active-navigation camera director. See the module documentation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NavCamera {
    floor: Option<usize>,
    sequence: Sequence,
    /// The shell's latest follow target, `[x, n]` and the bearing it asked for.
    target: Option<[f32; 2]>,
    target_azimuth: Option<f32>,
}

impl Default for NavCamera {
    fn default() -> Self {
        Self::new()
    }
}

impl NavCamera {
    pub const fn new() -> Self {
        Self { floor: None, sequence: Sequence::Free, target: None, target_azimuth: None }
    }

    /// Remembers what the shell's last follow move asked for (`map.fly_to`
    /// with `follow`), so the director can hand it back after holding it. A
    /// move to a position without a bearing is north-up or fixed-bearing: the
    /// heading it followed before is forgotten.
    pub fn note_follow(&mut self, x: Option<f32>, n: Option<f32>, azimuth: Option<f32>) {
        if let (Some(x), Some(n)) = (x.filter(|v| v.is_finite()), n.filter(|v| v.is_finite())) {
            self.target = Some([x, n]);
        }
        match azimuth.filter(|v| v.is_finite()) {
            Some(azimuth) => self.target_azimuth = Some(azimuth),
            None if x.is_some() || n.is_some() => self.target_azimuth = None,
            None => {}
        }
    }

    /// Forgets the shell's follow target: the view is no longer followed.
    pub fn forget_follow(&mut self) {
        self.target = None;
        self.target_azimuth = None;
    }

    /// The phase of the storey change under way.
    pub fn axis(&self) -> Axis {
        match self.sequence {
            Sequence::Free => Axis::All,
            Sequence::FloorChange { elapsed, .. } if elapsed < FLOOR_HOLD_S => Axis::Floor,
            Sequence::FloorChange { .. } => Axis::Pan,
        }
    }

    /// Shapes the followed view for one frame of `dt` seconds, before the
    /// camera ticks. `active_floor` is the storey on show. Outside a trip, or
    /// once a gesture has taken the view over, the director lets go: no lead,
    /// nothing held. Under `reduced_motion` a storey change is not paced: every
    /// axis goes at once. Returns whether a storey change is still being
    /// paced, so the frame keeps animating even when the camera itself has
    /// nothing left to move (a lift ride shares its position across floors).
    pub fn drive(&mut self, cue: &NavCue, active_floor: usize, camera: &mut Camera, dt: f32, reduced_motion: bool) -> bool {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        if !cue.active || !camera.is_following() {
            camera.set_follow_lead(0.0);
            self.sequence = Sequence::Free;
            self.floor = Some(active_floor);
            return false;
        }
        let heading_up = camera.is_following_bearing();
        camera.set_follow_lead(if heading_up { LEAD_FRACTION } else { 0.0 });

        if reduced_motion {
            self.sequence = Sequence::Free;
        } else if self.floor.is_some_and(|floor| floor != active_floor) {
            // Hold where the view is now, not where it was headed: the storey is the only thing that moves.
            let rig = camera.rig();
            self.sequence = Sequence::FloorChange { elapsed: 0.0, held: [rig.x, rig.n, rig.azimuth] };
        }
        self.floor = Some(active_floor);

        let mut hold_bearing = None;
        if let Sequence::FloorChange { elapsed, held } = &mut self.sequence {
            if *elapsed < FLOOR_HOLD_S {
                camera.follow(Some(held[0]), Some(held[1]), None);
                hold_bearing = Some(held[2]);
            } else {
                let rig = camera.rig();
                let target = self.target.unwrap_or([rig.x, rig.n]);
                camera.follow(Some(target[0]), Some(target[1]), None);
                let panned = (target[0] - rig.x).hypot(target[1] - rig.n) <= PAN_SETTLED_M;
                if (*elapsed >= FLOOR_HOLD_S + PAN_HOLD_S && panned) || *elapsed >= FLOOR_HOLD_S + PAN_MAX_S {
                    self.sequence = Sequence::Free;
                } else {
                    hold_bearing = Some(held[2]);
                }
            }
            if let Sequence::FloorChange { elapsed, .. } = &mut self.sequence {
                *elapsed += dt;
            }
        }

        let pacing = !matches!(self.sequence, Sequence::Free);
        if !heading_up {
            return pacing;
        }
        let bearing = hold_bearing.or_else(|| {
            let exit = cue.exit_axis_deg.filter(|deg| cue.orient && deg.is_finite());
            exit.map(exit_axis_azimuth).or(self.target_azimuth)
        });
        if let Some(azimuth) = bearing {
            camera.follow(None, None, Some(azimuth));
        }
        pacing
    }
}

/// The camera bearing that puts a compass heading straight up the screen.
/// The rig turns counter-clockwise ([`AZIMUTH_3D`](crate::camera::AZIMUTH_3D)),
/// compass bearings clockwise.
pub fn exit_axis_azimuth(compass_deg: f32) -> f32 {
    wrap_angle(-compass_deg.to_radians())
}

/// Stiffness of the display glide, rad/s: a fix a second apart is reached in
/// about half a second without a surge, and a stream of fixes is trailed by
/// `2 / DISPLAY_OMEGA` seconds.
pub const DISPLAY_OMEGA: f32 = 9.0;
/// A fix this far from the dot, metres, is a jump: the dot moves there at once.
pub const DISPLAY_SNAP_M: f32 = 12.0;

/// The traveller's dot as drawn, gliding between discrete position fixes.
///
/// Fixes from sensors or radio arrive once a second or so; drawing each one
/// as it comes would step the dot. The glide chases the latest fix with a
/// critically damped spring that keeps its speed between fixes. A fix that is
/// exact — a manual pin, a scrub of the demo walk, a sign anchor — or a jump,
/// a change of storey or a first fix, puts the dot there at once: the glide
/// never adds latency where the position is known.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DisplayGlide {
    /// `(east, north, up)` as drawn; `None` before the first fix.
    shown: Option<[f32; 3]>,
    vel: [f32; 2],
    target: [f32; 3],
}

impl DisplayGlide {
    pub const fn new() -> Self {
        Self { shown: None, vel: [0.0; 2], target: [0.0; 3] }
    }

    /// The dot as drawn now.
    pub fn shown(&self) -> Option<[f32; 3]> {
        self.shown
    }

    /// No fix to draw.
    pub fn clear(&mut self) {
        *self = Self::new();
    }

    /// A new fix at `enu`. `exact` puts the dot there at once.
    pub fn set_target(&mut self, enu: [f32; 3], exact: bool) {
        if !enu.iter().all(|v| v.is_finite()) {
            return;
        }
        self.target = enu;
        let jump = self.shown.is_none_or(|s| (enu[0] - s[0]).hypot(enu[1] - s[1]) > DISPLAY_SNAP_M || (enu[2] - s[2]).abs() > 1.0);
        if exact || jump {
            self.shown = Some(enu);
            self.vel = [0.0; 2];
        }
    }

    /// Puts the dot on the latest fix at once (reduced motion).
    pub fn snap(&mut self) {
        if self.shown.is_some() {
            self.shown = Some(self.target);
            self.vel = [0.0; 2];
        }
    }

    /// Advances the glide; true while the dot is still moving.
    pub fn tick(&mut self, dt: f32) -> bool {
        let Some(shown) = &mut self.shown else { return false };
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        let mut moving = false;
        for ((value, vel), &target) in shown.iter_mut().zip(&mut self.vel).zip(&self.target) {
            spring_step(value, vel, target, DISPLAY_OMEGA, dt);
            if (target - *value).abs() < 1e-3 && vel.abs() < 1e-3 {
                (*value, *vel) = (target, 0.0);
            } else {
                moving = true;
            }
        }
        shown[2] = self.target[2];
        moving
    }
}

/// Peak opacity of the accuracy halo.
pub const HALO_MAX_ALPHA: f32 = 0.22;
/// Below this 1-sigma radius, metres, the halo is gone: the dot says it all.
pub const HALO_FADE_FROM_M: f32 = 1.5;
/// From this radius up the halo is at full strength.
pub const HALO_FULL_AT_M: f32 = 4.5;

/// Opacity of the accuracy halo for a 1-sigma horizontal radius: none for a
/// confident fix, rising smoothly to [`HALO_MAX_ALPHA`] as it grows. A trip
/// in high confidence (`confidence == 3`) halves it again.
pub fn halo_alpha(accuracy_m: f32, confidence: u8) -> f32 {
    if !accuracy_m.is_finite() {
        return 0.0;
    }
    let u = ((accuracy_m - HALO_FADE_FROM_M) / (HALO_FULL_AT_M - HALO_FADE_FROM_M)).clamp(0.0, 1.0);
    let smooth = u * u * (3.0 - 2.0 * u);
    HALO_MAX_ALPHA * smooth * if confidence >= 3 { 0.5 } else { 1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::{free_area, ViewMode, Viewport};

    const SHEET_PT: f32 = 132.0;

    /// A phone in portrait with the 132 pt collapsed nav sheet, heading-up and
    /// following a traveller at the origin with a 48 m span.
    fn phone(mode: ViewMode, heading_up: bool) -> Camera {
        let mut camera = Camera::new(390, 844);
        camera.set_viewport(Viewport::new(390, 844).with_padding_pt(0.0, 0.0, SHEET_PT, 0.0));
        camera.set_mode(mode);
        camera.fly_to(Some(0.0), Some(0.0), None, Some(48.0), None, None);
        camera.snap();
        camera.follow(Some(0.0), Some(0.0), heading_up.then_some(0.0));
        camera.snap();
        camera
    }

    fn run(director: &mut NavCamera, cue: &NavCue, floor: usize, camera: &mut Camera, seconds: f32) {
        for _ in 0..(seconds * 60.0) as usize {
            director.drive(cue, floor, camera, 1.0 / 60.0, false);
            camera.tick(1.0 / 60.0);
        }
    }

    const TRIP: NavCue = NavCue { active: true, orient: false, exit_axis_deg: None };

    #[test]
    fn heading_up_the_traveller_rides_in_the_lower_third_above_the_sheet() {
        for mode in [ViewMode::Plan2d, ViewMode::Oblique3d] {
            let mut camera = phone(mode, true);
            let mut director = NavCamera::new();
            run(&mut director, &TRIP, 0, &mut camera, 1.5);
            let snap = camera.snapshot(1.0);
            let dot = snap.project(snap.target);
            let [_, y0, _, y1] = free_area([390.0, 844.0], [0.0, 0.0, SHEET_PT, 0.0]);
            let at = (dot.y - y0) / (y1 - y0);
            assert!(at > 2.0 / 3.0 && at < 0.75, "{mode:?}: the traveller at {at} of the free height");
            assert!(dot.y < 844.0 - SHEET_PT - 120.0, "{mode:?}: too close to the sheet at {}", dot.y);
            // The pivot stays on the traveller: only the principal point moved.
            assert_eq!((camera.rig().x, camera.rig().n), (0.0, 0.0));
            let centre = (y0 + y1) * 0.5 - 422.0;
            assert!((camera.rig().shift_y - centre - LEAD_FRACTION * (y1 - y0)).abs() < 0.5, "{mode:?}: shift_y {}", camera.rig().shift_y);
        }
    }

    #[test]
    fn north_up_and_after_the_trip_the_traveller_is_centred_again() {
        let mut camera = phone(ViewMode::Plan2d, false);
        let mut director = NavCamera::new();
        run(&mut director, &TRIP, 0, &mut camera, 1.0);
        assert_eq!(camera.follow_lead(), 0.0, "north-up: ahead is not up the screen");
        let mut camera = phone(ViewMode::Oblique3d, true);
        run(&mut director, &TRIP, 0, &mut camera, 1.0);
        assert_eq!(camera.follow_lead(), LEAD_FRACTION);
        run(&mut director, &NavCue::default(), 0, &mut camera, 1.5);
        assert_eq!(camera.follow_lead(), 0.0);
        let [_, y0, _, y1] = free_area([390.0, 844.0], [0.0, 0.0, SHEET_PT, 0.0]);
        assert!((camera.rig().shift_y - ((y0 + y1) * 0.5 - 422.0)).abs() < 0.5, "shift_y {}", camera.rig().shift_y);
    }

    #[test]
    fn orienting_off_a_connector_turns_the_exit_axis_up() {
        let mut camera = phone(ViewMode::Oblique3d, true);
        let mut director = NavCamera::new();
        director.note_follow(Some(0.0), Some(0.0), Some(0.0));
        // Stepped off a lift facing east: the exit axis is 90° and turns up the screen.
        let orient = NavCue { active: true, orient: true, exit_axis_deg: Some(90.0) };
        run(&mut director, &orient, 0, &mut camera, 3.0);
        let want = exit_axis_azimuth(90.0);
        assert!(wrap_angle(camera.rig().azimuth - want).abs() < 0.01, "bearing {} for {want}", camera.rig().azimuth);
        // East is straight up on screen.
        let snap = camera.snapshot(1.0);
        let (here, east) = (snap.project(snap.target), snap.project(snap.target + crate::math::vec3(10.0, 0.0, 0.0)));
        assert!((east.x - here.x).abs() < 2.0 && east.y < here.y - 50.0, "east goes to ({}, {}) from ({}, {})", east.x, east.y, here.x, here.y);
        // Orient over: the bearing the shell asked for comes back.
        run(&mut director, &TRIP, 0, &mut camera, 3.0);
        assert!(wrap_angle(camera.rig().azimuth).abs() < 0.01, "bearing {}", camera.rig().azimuth);
    }

    #[test]
    fn north_up_orienting_leaves_the_bearing_alone() {
        let mut camera = phone(ViewMode::Plan2d, false);
        let mut director = NavCamera::new();
        let orient = NavCue { active: true, orient: true, exit_axis_deg: Some(90.0) };
        run(&mut director, &orient, 0, &mut camera, 2.0);
        assert_eq!(camera.rig().azimuth, 0.0);
    }

    #[test]
    fn the_users_mode_tilt_and_span_are_never_overridden() {
        for (mode, tilt) in [(ViewMode::Plan2d, 0.0), (ViewMode::Oblique3d, 0.6)] {
            let mut camera = phone(mode, true);
            camera.fly_to(None, None, None, Some(30.0), None, Some(tilt));
            camera.snap();
            let mut director = NavCamera::new();
            director.note_follow(Some(0.0), Some(0.0), Some(0.0));
            let orient = NavCue { active: true, orient: true, exit_axis_deg: Some(200.0) };
            run(&mut director, &orient, 0, &mut camera, 1.0);
            run(&mut director, &orient, 1, &mut camera, 3.0);
            let rig = camera.rig();
            assert_eq!((camera.mode(), rig.tilt, rig.span), (mode, tilt, 30.0), "{mode:?}");
        }
    }

    #[test]
    fn a_floor_change_moves_one_axis_at_a_time() {
        let mut camera = phone(ViewMode::Oblique3d, true);
        let mut director = NavCamera::new();
        director.note_follow(Some(0.0), Some(0.0), Some(0.0));
        run(&mut director, &TRIP, 0, &mut camera, 0.5);
        // Off the lift on the floor above, 6 m east, facing east: storey, focus and bearing all change.
        camera.set_focus_elevation(5.0);
        camera.follow(Some(6.0), Some(0.0), Some(exit_axis_azimuth(90.0)));
        director.note_follow(Some(6.0), Some(0.0), Some(exit_axis_azimuth(90.0)));
        let cue = NavCue { active: true, orient: true, exit_axis_deg: Some(90.0) };
        let (mut floor_end, mut pan_end, mut prev) = (None, None, camera.rig());
        let mut t = 0.0;
        for frame in 0..(6.0 * 60.0) as usize {
            let axis = director.axis();
            director.drive(&cue, 1, &mut camera, 1.0 / 60.0, false);
            camera.tick(1.0 / 60.0);
            t = (frame + 1) as f32 / 60.0;
            let rig = camera.rig();
            let (panned, turned) = ((rig.x - prev.x).abs() > 1e-4, wrap_angle(rig.azimuth - prev.azimuth).abs() > 1e-5);
            match director.axis() {
                Axis::Floor => assert!(!panned && !turned, "{t:.3} s: the focus pans or the bearing turns while the floor settles"),
                Axis::Pan => assert!(!turned, "{t:.3} s: the bearing turns while the focus pans"),
                Axis::All => {}
            }
            if axis == Axis::Floor && director.axis() != Axis::Floor {
                floor_end = Some(t);
                assert!((rig.y_m - 5.0).abs() < 1e-3, "the floor has settled before the pan: {}", rig.y_m);
            }
            if axis == Axis::Pan && director.axis() == Axis::All {
                pan_end = Some(t);
                assert!((rig.x - 6.0).abs() <= PAN_SETTLED_M + 1e-3, "the pan is done before the turn: {}", rig.x);
            }
            prev = rig;
        }
        let rig = camera.rig();
        assert!((rig.y_m - 5.0).abs() < 1e-3 && (rig.x - 6.0).abs() < 0.05, "lands on the traveller: {rig:?} after {t} s");
        assert!(wrap_angle(rig.azimuth - exit_axis_azimuth(90.0)).abs() < 0.02, "then turns exit-axis-up: {}", rig.azimuth);
        let (floor_end, pan_end) = (floor_end.expect("the floor phase ends"), pan_end.expect("the pan phase ends"));
        assert!(
            floor_end >= FLOOR_HOLD_S - 0.02 && pan_end >= floor_end + PAN_HOLD_S - 0.02 && pan_end <= floor_end + PAN_MAX_S + 0.05,
            "{floor_end} {pan_end}"
        );
    }

    #[test]
    fn a_framing_never_inherits_the_follow_lead() {
        let points = [crate::math::vec3(-30.0, 0.0, -12.0), crate::math::vec3(25.0, 5.0, 18.0)];
        for mode in [ViewMode::Plan2d, ViewMode::Oblique3d] {
            let mut led = phone(mode, true);
            led.set_follow_lead(LEAD_FRACTION);
            let mut plain = phone(mode, true);
            led.frame_points(&points, 1.0, crate::camera::FrameOptions::default());
            plain.frame_points(&points, 1.0, crate::camera::FrameOptions::default());
            assert_eq!(led.follow_lead(), 0.0, "{mode:?}");
            assert_eq!(led.goal(), plain.goal(), "{mode:?}: the lead shifted the framing");
        }
    }

    #[test]
    fn reduced_motion_changes_storey_in_one_go() {
        let mut camera = phone(ViewMode::Oblique3d, true);
        let mut director = NavCamera::new();
        director.note_follow(Some(0.0), Some(0.0), Some(0.0));
        assert!(!director.drive(&TRIP, 0, &mut camera, 1.0 / 60.0, true));
        camera.set_focus_elevation(5.0);
        camera.follow(Some(6.0), Some(0.0), Some(exit_axis_azimuth(90.0)));
        director.note_follow(Some(6.0), Some(0.0), Some(exit_axis_azimuth(90.0)));
        assert!(!director.drive(&TRIP, 1, &mut camera, 1.0 / 60.0, true), "a storey change is not paced under reduced motion");
        assert_eq!(director.axis(), Axis::All);
        camera.snap();
        let rig = camera.rig();
        assert!((rig.y_m - 5.0).abs() < 1e-3 && (rig.x - 6.0).abs() < 1e-3, "every axis at once: {rig:?}");
        assert!(wrap_angle(rig.azimuth - exit_axis_azimuth(90.0)).abs() < 1e-3, "bearing {}", rig.azimuth);
    }

    #[test]
    fn a_lift_ride_keeps_the_frame_animating_until_the_storey_change_is_over() {
        let mut camera = phone(ViewMode::Oblique3d, true);
        let mut director = NavCamera::new();
        director.note_follow(Some(0.0), Some(0.0), Some(0.0));
        run(&mut director, &TRIP, 0, &mut camera, 0.5);
        // Straight up a lift: the same (x, n) on the floor above, so the focus has nowhere to pan.
        camera.set_focus_elevation(5.0);
        let mut paced = 0;
        let mut t = 0.0;
        loop {
            let pacing = director.drive(&TRIP, 1, &mut camera, 1.0 / 60.0, false);
            camera.tick(1.0 / 60.0);
            t += 1.0 / 60.0;
            if !pacing {
                break;
            }
            assert_ne!(director.axis(), Axis::All, "{t:.3} s: paced while free");
            paced += 1;
            assert!(t < FLOOR_HOLD_S + PAN_MAX_S + 0.1, "the storey change never ends");
        }
        assert_eq!(director.axis(), Axis::All);
        assert!(t >= FLOOR_HOLD_S + PAN_HOLD_S - 0.02, "the frame stopped animating at {t} s, before the pan hold was over");
        assert!(paced > 0);
        // The camera itself had nothing left to move well before the director let go.
        assert!(!director.drive(&TRIP, 1, &mut camera, 1.0 / 60.0, false));
    }

    #[test]
    fn a_north_up_follow_forgets_the_heading() {
        let mut director = NavCamera::new();
        director.note_follow(Some(0.0), Some(0.0), Some(1.0));
        director.note_follow(None, None, None);
        assert_eq!(director.target_azimuth, Some(1.0), "a call without a position keeps the heading");
        director.note_follow(Some(1.0), Some(0.0), None);
        assert_eq!(director.target_azimuth, None);
    }

    #[test]
    fn a_gesture_lets_the_director_go() {
        let mut camera = phone(ViewMode::Oblique3d, true);
        let mut director = NavCamera::new();
        run(&mut director, &TRIP, 0, &mut camera, 0.5);
        camera.pan_points(0.0, 40.0);
        let shift = camera.rig().shift_y;
        let orient = NavCue { active: true, orient: true, exit_axis_deg: Some(90.0) };
        run(&mut director, &orient, 0, &mut camera, 1.0);
        assert_eq!(camera.rig().azimuth, 0.0, "the director turned a view the user had taken over");
        assert_eq!(camera.rig().shift_y, shift);
    }

    #[test]
    fn the_display_glides_between_fixes_and_snaps_when_exact() {
        let mut glide = DisplayGlide::new();
        assert!(!glide.tick(1.0 / 60.0));
        glide.set_target([0.0, 0.0, 0.0], false);
        assert_eq!(glide.shown(), Some([0.0, 0.0, 0.0]), "a first fix is drawn where it is");
        // A sensor fix 1.3 m on, a second later: the dot glides, monotonically, without overshoot.
        glide.set_target([1.3, 0.0, 0.0], false);
        let mut last = 0.0;
        let mut frames = 0;
        while glide.tick(1.0 / 60.0) {
            let x = glide.shown().unwrap()[0];
            assert!(x >= last - 1e-6 && x <= 1.3 + 1e-4, "frame {frames}: {x}");
            last = x;
            frames += 1;
            assert!(frames < 120, "never arrives");
        }
        assert!(frames > 10, "a glide, not a step: {frames} frames");
        assert_eq!(glide.shown(), Some([1.3, 0.0, 0.0]));
        // Half-way after a fifth of a second: smooth but prompt.
        glide.set_target([2.6, 0.0, 0.0], false);
        for _ in 0..12 {
            glide.tick(1.0 / 60.0);
        }
        let x = glide.shown().unwrap()[0];
        assert!(x > 1.3 + 0.65 && x < 2.6, "{x}");
        // A scrub is exact: no latency.
        glide.set_target([3.0, 1.0, 0.0], true);
        assert_eq!(glide.shown(), Some([3.0, 1.0, 0.0]));
        // A jump or a new storey is not glided across.
        glide.set_target([40.0, 1.0, 0.0], false);
        assert_eq!(glide.shown(), Some([40.0, 1.0, 0.0]));
        glide.set_target([40.5, 1.0, 5.0], false);
        assert_eq!(glide.shown(), Some([40.5, 1.0, 5.0]));
        glide.set_target([f32::NAN, 0.0, 0.0], true);
        assert_eq!(glide.shown(), Some([40.5, 1.0, 5.0]));
    }

    #[test]
    fn the_halo_fades_as_confidence_rises() {
        assert_eq!(halo_alpha(0.5, 2), 0.0);
        assert_eq!(halo_alpha(HALO_FADE_FROM_M, 2), 0.0);
        assert_eq!(halo_alpha(HALO_FULL_AT_M, 2), HALO_MAX_ALPHA);
        assert_eq!(halo_alpha(20.0, 2), HALO_MAX_ALPHA);
        assert_eq!(halo_alpha(20.0, 3), HALO_MAX_ALPHA * 0.5);
        assert_eq!(halo_alpha(f32::NAN, 1), 0.0);
        let mut last = 0.0;
        for i in 0..=60 {
            let a = halo_alpha(i as f32 * 0.1, 1);
            assert!(a >= last, "{a} after {last}");
            last = a;
        }
    }
}
