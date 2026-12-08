//! Vertical-motion classifier and compact [`VerticalView`] (Arena 3 PR-P2).
//!
//! Runs on the fast barometer channel (`1.5 s` time-weighted median) plus
//! step cadence and local topology within `8 m` of the HMM beam. Uses fixed
//! power-of-two ring buffers and zero heap allocations.

use knz_core::nav::{VerticalDirection, VerticalMode};
use knz_core::package::levels::{GroupIdx, LevelIdx};
use knz_core::routing::graph::ConnectorKind;
use serde::Serialize;

const RING_CAP: usize = 64;
const RING_MASK: usize = RING_CAP - 1;
const STEP_CAP: usize = 16;
const STEP_MASK: usize = STEP_CAP - 1;

/// Single compact serialized view of active vertical motion on [`PositionEstimate`](crate::PositionEstimate).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct VerticalView {
    pub mode: VerticalMode,
    pub direction: VerticalDirection,
    /// External edge ID of the vertical connector being ridden or climbed.
    pub edge_id: Option<u32>,
    /// Package elevation when vertical motion left `Level`.
    pub board_z_m: f32,
    /// Monotone-clamped fast-channel package elevation while riding or climbing.
    pub z_m: f32,
    /// Estimated vertical speed (`m/s`, positive = up).
    pub vz_mps: f32,
    /// Milliseconds since the last detected step.
    pub still_ms: u32,
    /// Estimated monotone progress along the active vertical connector (`0.0..=1.0`).
    pub progress: f32,
    /// Classifier confidence (`0.0..=1.0`).
    pub confidence: f32,
    /// True while the beam's leading hypothesis is inside an elevator cab.
    pub in_cab: bool,
    /// Storey group index of an elevator stop while `mode == Stopped | Arrived`.
    #[serde(skip)]
    pub stop_group: Option<GroupIdx>,
    /// Level index of an elevator stop while `mode == Stopped | Arrived`.
    #[serde(skip)]
    pub stop_level: Option<LevelIdx>,
}

/// Nearest open vertical connector of one kind within `8 m` of the beam.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NearConnector {
    pub dist_m: f32,
    pub edge_id: u32,
    pub target_z_m: f32,
}

/// Elevator shaft landing matching the current barometric height.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StopMatch {
    pub group: GroupIdx,
    pub level: LevelIdx,
    pub z_m: f32,
    pub is_terminal: bool,
    pub edge_id: u32,
}

/// Lightweight per-tick snapshot of the HMM beam and local connectors (`O(1)`).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct BeamVerticalInfo {
    pub top_connector: Option<ConnectorKind>,
    pub top_edge_id: Option<u32>,
    pub top_z_m: f32,
    pub top_t: f32,
    pub top_edge_up: bool,
    pub in_cab: bool,
    pub on_ramp: bool,
    pub near_elevator: Option<NearConnector>,
    pub near_escalator: Option<NearConnector>,
    pub near_stairs: Option<NearConnector>,
    pub cab_stop: Option<StopMatch>,
}

#[derive(Debug, Clone)]
pub(crate) struct VerticalClassifier {
    ring: [(i64, f32); RING_CAP],
    ring_head: usize,
    ring_len: usize,
    step_times: [i64; STEP_CAP],
    step_head: usize,
    step_len: usize,
    first_ms: Option<i64>,
    last_step_ms: Option<i64>,
    mono_sign: i8,
    mono_since_ms: i64,
    mono_start_z: f32,
    last_sign_flip_ms: Option<i64>,
    piston_suppress_until_ms: i64,
    mode: VerticalMode,
    direction: VerticalDirection,
    mode_since_ms: i64,
    stopped_since_ms: Option<i64>,
    board_z_m: f32,
    target_z_m: Option<f32>,
    active_edge_id: Option<u32>,
    clamped_z_m: f32,
    last_z_ms: Option<i64>,
    progress: f32,
    confidence: f32,
    stop_group: Option<GroupIdx>,
    stop_level: Option<LevelIdx>,
    dismissed_stop_group: Option<GroupIdx>,
    vz_mps: f32,
    in_cab: bool,
    saw_in_cab: bool,
    pressure_events: u32,
}

impl Default for VerticalClassifier {
    fn default() -> Self {
        Self {
            ring: [(0, 0.0); RING_CAP],
            ring_head: 0,
            ring_len: 0,
            step_times: [0; STEP_CAP],
            step_head: 0,
            step_len: 0,
            first_ms: None,
            last_step_ms: None,
            mono_sign: 0,
            mono_since_ms: 0,
            mono_start_z: 0.0,
            last_sign_flip_ms: None,
            piston_suppress_until_ms: i64::MIN / 2,
            mode: VerticalMode::Level,
            direction: VerticalDirection::None,
            mode_since_ms: 0,
            stopped_since_ms: None,
            board_z_m: 0.0,
            target_z_m: None,
            active_edge_id: None,
            clamped_z_m: 0.0,
            last_z_ms: None,
            progress: 0.0,
            confidence: 0.0,
            stop_group: None,
            stop_level: None,
            dismissed_stop_group: None,
            vz_mps: 0.0,
            in_cab: false,
            saw_in_cab: false,
            pressure_events: 0,
        }
    }
}

#[inline]
fn dir_from_vz(v: f32) -> VerticalDirection {
    if v > 0.05 {
        VerticalDirection::Up
    } else if v < -0.05 {
        VerticalDirection::Down
    } else {
        VerticalDirection::None
    }
}

#[inline]
fn clamp_mono_z(prev: f32, z_now: f32, max_dz: f32, dir: VerticalDirection) -> f32 {
    let step = z_now.clamp(prev - max_dz, prev + max_dz);
    match dir {
        VerticalDirection::Up => step.max(prev),
        VerticalDirection::Down => step.min(prev),
        VerticalDirection::None => step,
    }
}

impl VerticalClassifier {
    #[inline(never)]
    pub fn reset(&mut self) {
        self.ring_head = 0;
        self.ring_len = 0;
        self.step_head = 0;
        self.step_len = 0;
        self.first_ms = None;
        self.last_step_ms = None;
        self.mono_sign = 0;
        self.mono_since_ms = 0;
        self.mono_start_z = 0.0;
        self.last_sign_flip_ms = None;
        self.piston_suppress_until_ms = i64::MIN / 2;
        self.last_z_ms = None;
        self.vz_mps = 0.0;
        self.in_cab = false;
        self.dismissed_stop_group = None;
        self.pressure_events = 0;
        self.enter_level(0, 0.0);
        self.confidence = 0.0;
    }

    /// Clears fast-channel slope history after a rejected piston wave so its
    /// departing tail never triggers a false vertical transition.
    pub fn on_piston_rejected(&mut self, now_ms: i64) {
        self.ring_len = 0;
        self.mono_sign = 0;
        self.piston_suppress_until_ms = now_ms.saturating_add(2_500);
        if !self.in_cab && matches!(self.mode, VerticalMode::Elevator | VerticalMode::Escalator) {
            self.enter_level(now_ms, self.clamped_z_m);
        }
    }

    /// Clears stale intermediate-stop state once the floor lock commits a new storey.
    pub fn on_floor_committed(&mut self, now_ms: i64, group: GroupIdx, z_m: f32) {
        if self.mode == VerticalMode::Stopped && self.stop_group != Some(group) {
            self.stop_group = Some(group);
            self.stop_level = None;
            self.enter_arrived(now_ms, None, z_m);
        }
    }

    pub fn pressure_events(&self) -> u32 {
        self.pressure_events
    }

    pub fn is_elevator_phase(&self) -> bool {
        matches!(self.mode, VerticalMode::Elevator | VerticalMode::Stopped | VerticalMode::Arrived)
    }

    /// True when the classifier sees active, non-violent vertical travel where
    /// the fast barometer channel may advance on-connector states.
    pub fn is_active_motion(&self) -> bool {
        matches!(self.mode, VerticalMode::Elevator | VerticalMode::Escalator | VerticalMode::Stairs)
    }

    pub fn on_step(&mut self, timestamp_ms: i64) {
        self.first_ms.get_or_insert(timestamp_ms);
        self.last_step_ms = Some(self.last_step_ms.map_or(timestamp_ms, |prev| prev.max(timestamp_ms)));
        self.step_times[self.step_head] = timestamp_ms;
        self.step_head = (self.step_head + 1) & STEP_MASK;
        if self.step_len < STEP_CAP {
            self.step_len += 1;
        }
    }

    pub fn push_fast_z(&mut self, timestamp_ms: i64, z_fast: f32) {
        self.first_ms.get_or_insert(timestamp_ms);
        if self.ring_len > 0 {
            let prev = self.ring_head.wrapping_sub(1) & RING_MASK;
            if timestamp_ms < self.ring[prev].0 {
                return;
            }
            if timestamp_ms == self.ring[prev].0 {
                self.ring[prev].1 = z_fast;
                return;
            }
        }
        self.ring[self.ring_head] = (timestamp_ms, z_fast);
        self.ring_head = (self.ring_head + 1) & RING_MASK;
        if self.ring_len < RING_CAP {
            self.ring_len += 1;
        }
    }

    /// Least-squares vertical velocity `vz` (`m/s`) over an adaptive trailing
    /// window (`clamp(3 * recent_dt_ms, 2 s, 6 s)`) of `ring` so sparse
    /// `~1.3 s` + jitter barometers retain accurate slope estimates.
    #[inline(never)]
    pub fn estimate_vz(&self, now_ms: i64) -> f32 {
        let mut dts = [0i64; 5];
        let mut dt_n = 0usize;
        if self.ring_len >= 2 {
            let mut t_new = self.ring[self.ring_head.wrapping_sub(1) & RING_MASK].0;
            for k in 1..self.ring_len.min(6) {
                let t_old = self.ring[self.ring_head.wrapping_sub(1 + k) & RING_MASK].0;
                let dt = t_new.saturating_sub(t_old);
                if dt > 0 {
                    dts[dt_n] = dt;
                    dt_n += 1;
                }
                t_new = t_old;
            }
        }
        let recent_dt_ms = if dt_n == 0 { 200 } else { crate::baro::median_i64(&mut dts[..dt_n]) };
        let window_ms = recent_dt_ms.saturating_mul(3).clamp(2_000, 6_000);
        let cutoff = now_ms.saturating_sub(window_ms);
        let (mut n, mut t_min, mut t_max) = (0u32, i64::MAX, i64::MIN);
        let (mut st, mut sz, mut stt, mut stz) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for k in 0..self.ring_len {
            let (t, z) = self.ring[self.ring_head.wrapping_sub(1 + k) & RING_MASK];
            if t < cutoff {
                break;
            }
            let dt = (t - now_ms) as f32 * 1e-3;
            st += dt;
            sz += z;
            stt += dt * dt;
            stz += dt * z;
            t_min = t_min.min(t);
            t_max = t_max.max(t);
            n += 1;
        }
        if n < 2 || t_max.saturating_sub(t_min) < 500 {
            return 0.0;
        }
        let nf = n as f32;
        let den = nf * stt - st * st;
        if den > 1e-4 {
            (nf * stz - st * sz) / den
        } else {
            0.0
        }
    }

    #[inline(never)]
    fn cadence_hz(&self, now_ms: i64) -> f32 {
        let cutoff = now_ms.saturating_sub(2_000);
        let mut count = 0u32;
        for k in 0..self.step_len {
            let t = self.step_times[self.step_head.wrapping_sub(1 + k) & STEP_MASK];
            if t >= cutoff && t <= now_ms {
                count += 1;
            }
        }
        count as f32 * 0.5
    }

    fn still_ms(&self, now_ms: i64) -> u32 {
        let base = self.last_step_ms.or(self.first_ms).unwrap_or(now_ms);
        now_ms.saturating_sub(base).clamp(0, u32::MAX as i64) as u32
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn enter_ride(&mut self, mode: VerticalMode, dir: VerticalDirection, now_ms: i64, board_z: f32, z_now: f32, near: Option<NearConnector>, conf: f32) {
        self.mode = mode;
        self.direction = dir;
        self.mode_since_ms = now_ms;
        self.stopped_since_ms = None;
        self.stop_group = None;
        self.stop_level = None;
        self.dismissed_stop_group = None;
        self.board_z_m = board_z;
        self.clamped_z_m = z_now;
        self.active_edge_id = near.map(|n| n.edge_id);
        self.target_z_m = near.map(|n| n.target_z_m);
        self.progress = 0.0;
        self.confidence = conf;
    }

    /// Updates classifier state for `now_ms` using optional fast elevation `z_fast`.
    #[inline(never)]
    pub fn update(&mut self, now_ms: i64, z_fast: Option<f32>, baro_violent: bool, baro_confirmed: bool, info: &BeamVerticalInfo) {
        self.first_ms.get_or_insert(now_ms);
        self.in_cab = info.in_cab;
        let z_now = z_fast.unwrap_or(info.top_z_m);
        let vz = if z_fast.is_some() { self.estimate_vz(now_ms) } else { 0.0 };
        self.vz_mps = vz;

        let abs_vz = vz.abs();
        if abs_vz > 0.12 {
            let sign = if vz > 0.0 { 1i8 } else { -1i8 };
            if sign != self.mono_sign {
                if self.mono_sign != 0 && abs_vz >= 0.25 && now_ms.saturating_sub(self.mono_since_ms) < 4_000 {
                    self.last_sign_flip_ms = Some(now_ms);
                }
                self.mono_sign = sign;
                self.mono_since_ms = now_ms;
                self.mono_start_z = z_now;
            }
        } else {
            self.mono_sign = 0;
        }
        let mono_s = if self.mono_sign != 0 { now_ms.saturating_sub(self.mono_since_ms) as f32 * 1e-3 } else { 0.0 };
        let mono_dz = if self.mono_sign != 0 { (z_now - self.mono_start_z).abs() } else { 0.0 };
        let cadence = self.cadence_hz(now_ms);
        let still = self.still_ms(now_ms);
        let recent_flip = self.last_sign_flip_ms.is_some_and(|t| now_ms.saturating_sub(t) < 2_500);
        let suppressed = now_ms < self.piston_suppress_until_ms;
        let pressure_event = baro_violent || abs_vz > 3.5 || suppressed || (recent_flip && !info.in_cab);
        if pressure_event && abs_vz > 0.40 && !info.in_cab {
            self.pressure_events = self.pressure_events.saturating_add(1);
        }

        let dt_s = self.last_z_ms.map_or(0.0, |prev| (now_ms.saturating_sub(prev) as f32 * 1e-3).clamp(0.0, 2.0));
        self.last_z_ms = Some(self.last_z_ms.map_or(now_ms, |prev| prev.max(now_ms)));

        if matches!(self.mode, VerticalMode::Elevator | VerticalMode::Stopped) {
            if info.in_cab {
                self.saw_in_cab = true;
            }
            if self.saw_in_cab && !info.in_cab && info.top_connector != Some(ConnectorKind::Elevator) {
                self.enter_arrived(now_ms, info.cab_stop, info.top_z_m);
                self.progress = 1.0;
                return;
            }
        }

        match self.mode {
            VerticalMode::Elevator => {
                self.clamped_z_m = clamp_mono_z(self.clamped_z_m, z_now, (3.0 * dt_s).max(0.15), self.direction);
                if abs_vz < 0.14 {
                    let since = *self.stopped_since_ms.get_or_insert(now_ms);
                    if now_ms.saturating_sub(since) >= 800 || baro_confirmed {
                        if let Some(stop) = info.cab_stop {
                            self.apply_stop(now_ms, stop, self.saw_in_cab && !info.in_cab);
                        } else if now_ms.saturating_sub(since) >= 2_500 {
                            self.enter_level(now_ms, z_now);
                        }
                    }
                } else {
                    self.stopped_since_ms = None;
                    self.confidence = 0.9;
                }
            }
            VerticalMode::Stopped => {
                let age = now_ms.saturating_sub(self.mode_since_ms);
                if !baro_violent && !suppressed && (0.35..=3.2).contains(&abs_vz) && mono_s >= 0.5 && mono_dz >= 0.7 {
                    let new_dir = dir_from_vz(vz);
                    self.enter_ride(VerticalMode::Elevator, new_dir, now_ms, self.clamped_z_m, self.clamped_z_m, info.near_elevator, 0.9);
                } else if !info.in_cab && ((info.top_connector.is_none() && cadence >= 0.4 && age >= 1_000) || age >= 2_500) {
                    self.enter_level(now_ms, z_now);
                } else if !baro_violent && !suppressed {
                    if let Some(stop) = info.cab_stop {
                        if self.stop_group.is_none() || self.stop_group == Some(stop.group) {
                            self.apply_stop(now_ms, stop, false);
                        }
                    }
                }
            }
            VerticalMode::Arrived => {
                self.progress = 1.0;
                let age = now_ms.saturating_sub(self.mode_since_ms);
                if (!info.in_cab && info.top_connector.is_none() && cadence >= 0.4 && age >= 1_000) || age >= 2_500 {
                    let done_stop = self.stop_group;
                    self.enter_level(now_ms, z_now);
                    self.dismissed_stop_group = done_stop;
                }
            }
            VerticalMode::Escalator | VerticalMode::Stairs | VerticalMode::Ramp => {
                let cap = if self.mode == VerticalMode::Escalator { 0.9 } else { 0.8 };
                self.clamped_z_m = clamp_mono_z(self.clamped_z_m, z_now, (cap * dt_s).max(0.10), self.direction);
                if info.top_connector.is_none() && !info.on_ramp && (abs_vz < 0.12 || baro_confirmed) {
                    self.enter_arrived(now_ms, None, z_now);
                } else if abs_vz < 0.08 && !info.on_ramp {
                    let since = *self.stopped_since_ms.get_or_insert(now_ms);
                    if now_ms.saturating_sub(since) >= 1_500 {
                        self.enter_level(now_ms, z_now);
                    }
                } else {
                    self.stopped_since_ms = None;
                }
            }
            VerticalMode::Level | VerticalMode::Waiting => {
                self.clamped_z_m = z_now;
                self.stop_group = None;
                self.stop_level = None;
                self.stopped_since_ms = None;

                let fallback_dir = if info.top_edge_up { VerticalDirection::Up } else { VerticalDirection::Down };
                let on_stairs_walking = !baro_violent
                    && !suppressed
                    && info.top_connector == Some(ConnectorKind::Stairs)
                    && info.top_t > 0.12
                    && info.top_t < 0.88
                    && cadence >= 0.5;
                if info.in_cab {
                    if abs_vz < 0.14 {
                        if let Some(stop) = info.cab_stop {
                            if self.dismissed_stop_group != Some(stop.group) {
                                self.saw_in_cab = true;
                                self.apply_stop(now_ms, stop, false);
                            }
                        } else if self.dismissed_stop_group.is_none() {
                            self.saw_in_cab = true;
                            let dir = if abs_vz >= 0.15 { dir_from_vz(vz) } else { fallback_dir };
                            self.enter_ride(VerticalMode::Elevator, dir, now_ms, z_now, z_now, info.near_elevator, 0.85);
                        }
                    } else {
                        self.dismissed_stop_group = None;
                        self.saw_in_cab = true;
                        let dir = dir_from_vz(vz);
                        let board_z = if self.mono_sign != 0 { self.mono_start_z } else { z_now };
                        self.enter_ride(VerticalMode::Elevator, dir, now_ms, board_z, z_now, info.near_elevator, 0.85);
                    }
                    if self.mode != VerticalMode::Level && self.active_edge_id.is_none() {
                        self.active_edge_id = info.top_edge_id;
                    }
                } else {
                    self.dismissed_stop_group = None;
                    if on_stairs_walking {
                        let dir = if abs_vz >= 0.10 { dir_from_vz(vz) } else { fallback_dir };
                        let bz = if self.mono_sign != 0 { self.mono_start_z } else { info.top_z_m };
                        self.enter_ride(VerticalMode::Stairs, dir, now_ms, bz, z_now, info.near_stairs, 0.85);
                        if self.active_edge_id.is_none() {
                            self.active_edge_id = info.top_edge_id;
                        }
                    } else if !pressure_event {
                        let elev = cadence < 0.3 && (0.40..=3.0).contains(&abs_vz) && mono_s >= 1.5 && mono_dz >= 2.6 && info.near_elevator.is_some();
                        let esc = info.near_escalator.is_some()
                            && ((cadence < 0.4 && (0.15..=0.50).contains(&abs_vz) && mono_s >= 1.8 && mono_dz >= 1.3)
                                || (cadence >= 0.7 && (0.30..=1.0).contains(&abs_vz) && mono_s >= 1.2 && mono_dz >= 1.0));
                        let stairs = cadence >= 0.8 && (0.12..=0.75).contains(&abs_vz) && mono_s >= 1.2 && mono_dz >= 0.7 && info.near_stairs.is_some();
                        let board_z = if self.mono_sign != 0 { self.mono_start_z } else { z_now };

                        if elev {
                            self.enter_ride(VerticalMode::Elevator, dir_from_vz(vz), now_ms, board_z, z_now, info.near_elevator, 0.85);
                        } else if esc {
                            self.enter_ride(VerticalMode::Escalator, dir_from_vz(vz), now_ms, self.mono_start_z, z_now, info.near_escalator, 0.85);
                        } else if stairs {
                            self.enter_ride(VerticalMode::Stairs, dir_from_vz(vz), now_ms, self.mono_start_z, z_now, info.near_stairs, 0.8);
                        } else if info.on_ramp && cadence >= 0.5 {
                            self.enter_ride(VerticalMode::Ramp, fallback_dir, now_ms, info.top_z_m, z_now, None, 0.75);
                            self.active_edge_id = info.top_edge_id;
                        } else if info.near_elevator.is_some_and(|n| n.dist_m <= 5.0) && abs_vz < 0.15 && still >= 2_000 {
                            self.mode = VerticalMode::Waiting;
                            self.direction = VerticalDirection::None;
                            self.active_edge_id = info.near_elevator.map(|n| n.edge_id);
                            self.confidence = 0.8;
                        } else {
                            self.enter_level(now_ms, z_now);
                        }
                    } else if self.mode == VerticalMode::Waiting && info.near_elevator.is_none_or(|n| n.dist_m > 5.0) {
                        self.enter_level(now_ms, z_now);
                    }
                }
            }
        }

        self.progress = match self.mode {
            VerticalMode::Level | VerticalMode::Waiting => 0.0,
            VerticalMode::Arrived => 1.0,
            VerticalMode::Stopped => self.progress.clamp(0.0, 1.0),
            _ => {
                let raw = match self.target_z_m {
                    Some(tz) if (tz - self.board_z_m).abs() > 0.5 => ((self.clamped_z_m - self.board_z_m) / (tz - self.board_z_m)).clamp(0.0, 1.0),
                    _ if info.top_connector.is_some() => info.top_t,
                    _ => self.progress,
                };
                raw.max(self.progress)
            }
        };
    }

    #[inline(never)]
    fn apply_stop(&mut self, now_ms: i64, stop: StopMatch, force_arrived: bool) {
        if stop.is_terminal || force_arrived {
            self.enter_arrived(now_ms, Some(stop), stop.z_m);
        } else {
            if self.mode != VerticalMode::Stopped || self.stop_group != Some(stop.group) {
                self.mode_since_ms = now_ms;
            }
            self.mode = VerticalMode::Stopped;
            self.stop_group = Some(stop.group);
            self.stop_level = Some(stop.level);
            self.active_edge_id = Some(stop.edge_id);
            self.clamped_z_m = stop.z_m;
            self.confidence = 0.9;
        }
    }

    #[inline(never)]
    fn enter_arrived(&mut self, now_ms: i64, stop: Option<StopMatch>, z: f32) {
        self.mode = VerticalMode::Arrived;
        self.mode_since_ms = now_ms;
        self.stopped_since_ms = None;
        self.clamped_z_m = z;
        self.progress = 1.0;
        self.confidence = 0.95;
        if let Some(s) = stop {
            self.stop_group = Some(s.group);
            self.stop_level = Some(s.level);
            self.active_edge_id = Some(s.edge_id);
        }
    }

    #[inline(never)]
    fn enter_level(&mut self, now_ms: i64, z: f32) {
        self.mode = VerticalMode::Level;
        self.direction = VerticalDirection::None;
        self.mode_since_ms = now_ms;
        self.stopped_since_ms = None;
        self.board_z_m = z;
        self.clamped_z_m = z;
        self.target_z_m = None;
        self.active_edge_id = None;
        self.stop_group = None;
        self.stop_level = None;
        self.progress = 0.0;
        self.confidence = 1.0;
        self.saw_in_cab = false;
    }

    pub fn view(&self, now_ms: i64) -> VerticalView {
        VerticalView {
            mode: self.mode,
            direction: self.direction,
            edge_id: self.active_edge_id,
            board_z_m: self.board_z_m,
            z_m: self.clamped_z_m,
            vz_mps: self.vz_mps,
            still_ms: self.still_ms(now_ms),
            progress: self.progress,
            confidence: self.confidence,
            in_cab: self.in_cab,
            stop_group: self.stop_group,
            stop_level: self.stop_level,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_line(vc: &mut VerticalClassifier, t0: i64, dt: i64, n: usize, z0: f32, dz_per_step: f32) {
        for k in 0..n {
            vc.push_fast_z(t0 + dt * k as i64, z0 + dz_per_step * k as f32);
        }
    }

    #[test]
    fn baro_only_stopped_exits_to_level_on_cadence_and_age() {
        let mut vc = VerticalClassifier::default();
        let near = Some(NearConnector { dist_m: 3.0, edge_id: 7, target_z_m: 5.5 });
        let inter_stop = Some(StopMatch { group: 1, level: 1, z_m: 5.5, is_terminal: false, edge_id: 7 });
        let info_ride = BeamVerticalInfo { near_elevator: near, ..BeamVerticalInfo::default() };
        // Climb 0 -> 5.5 m over 3 s via baro-only path (`in_cab = false`).
        for k in 0..=30 {
            let t = k * 100;
            let z = 5.5 * (k as f32 / 30.0);
            vc.push_fast_z(t, z);
            vc.update(t, Some(z), false, false, &info_ride);
        }
        assert_eq!(vc.view(3_000).mode, VerticalMode::Elevator);
        // Plateau at intermediate stop (`in_cab = false`) so classifier enters `Stopped`.
        let info_stop = BeamVerticalInfo { near_elevator: near, cab_stop: inter_stop, ..BeamVerticalInfo::default() };
        for k in 1..=25 {
            let t = 3_000 + k * 100;
            vc.push_fast_z(t, 5.5);
            vc.update(t, Some(5.5), false, false, &info_stop);
        }
        assert_eq!(vc.view(5_500).mode, VerticalMode::Stopped);
        // Walking away (cadence >= 0.4 Hz, age >= 1 s) must exit `Stopped` back to `Level`.
        let mut t = 5_500;
        for _ in 0..6 {
            t += 500;
            vc.on_step(t);
            vc.push_fast_z(t, 5.5);
            vc.update(t, Some(5.5), false, false, &info_stop);
        }
        assert_eq!(vc.view(t).mode, VerticalMode::Level, "baro-only Stopped must exit to Level while walking");
    }

    #[test]
    fn terminal_arrived_does_not_flap_back_after_timeout() {
        let mut vc = VerticalClassifier::default();
        let term = Some(StopMatch { group: 2, level: 2, z_m: 11.0, is_terminal: true, edge_id: 9 });
        let info_term = BeamVerticalInfo { in_cab: true, top_z_m: 11.0, cab_stop: term, ..BeamVerticalInfo::default() };
        push_line(&mut vc, 0, 100, 10, 11.0, 0.0);
        vc.update(1_000, Some(11.0), false, false, &info_term);
        assert_eq!(vc.view(1_000).mode, VerticalMode::Arrived);
        let mut entries = 1u32;
        let mut prev = VerticalMode::Arrived;
        for k in 1..=80 {
            let t = 1_000 + k * 100;
            vc.push_fast_z(t, 11.0);
            vc.update(t, Some(11.0), false, false, &info_term);
            let m = vc.view(t).mode;
            if m == VerticalMode::Arrived && prev != VerticalMode::Arrived {
                entries += 1;
            }
            prev = m;
        }
        assert_eq!(prev, VerticalMode::Level, "Arrived must settle to Level after 2.5 s");
        assert_eq!(entries, 1, "Arrived must not flap back while standing at the same terminal stop");
    }

    #[test]
    fn multistop_departure_resets_progress_from_one() {
        let mut vc = VerticalClassifier::default();
        let leg1 = Some(NearConnector { dist_m: 0.0, edge_id: 1, target_z_m: 5.5 });
        let stop1 = Some(StopMatch { group: 1, level: 1, z_m: 5.5, is_terminal: false, edge_id: 1 });
        let info1 = BeamVerticalInfo { in_cab: true, top_edge_up: true, near_elevator: leg1, top_z_m: 0.0, ..BeamVerticalInfo::default() };
        for k in 0..=25 {
            let t = k * 100;
            let z = 5.5 * (k as f32 / 25.0);
            vc.push_fast_z(t, z);
            vc.update(t, Some(z), false, false, &info1);
        }
        let info_s1 = BeamVerticalInfo { in_cab: true, cab_stop: stop1, top_z_m: 5.5, ..BeamVerticalInfo::default() };
        for k in 1..=30 {
            let t = 2_500 + k * 100;
            vc.push_fast_z(t, 5.5);
            vc.update(t, Some(5.5), false, false, &info_s1);
        }
        assert_eq!(vc.view(5_500).mode, VerticalMode::Stopped);
        assert!(vc.view(5_500).progress >= 0.99);

        // Depart on leg 2 toward 11.0 m: progress must reset below 1.0 instead of sticking at 1.0.
        let leg2 = Some(NearConnector { dist_m: 0.0, edge_id: 2, target_z_m: 11.0 });
        let info2 = BeamVerticalInfo { in_cab: true, near_elevator: leg2, top_z_m: 5.5, ..BeamVerticalInfo::default() };
        let mut saw_reset = false;
        for k in 1..=25 {
            let t = 5_500 + k * 100;
            let z = 5.5 + 5.5 * (k as f32 / 25.0);
            vc.push_fast_z(t, z);
            vc.update(t, Some(z), false, false, &info2);
            let v = vc.view(t);
            if v.mode == VerticalMode::Elevator && v.progress < 0.85 {
                saw_reset = true;
            }
        }
        assert!(saw_reset, "subsequent elevator leg must reset progress below 1.0");
    }

    #[test]
    fn estimate_vz_stays_accurate_on_sparse_jittery_cadence_with_2_2s_gap() {
        let mut vc = VerticalClassifier::default();
        // Simulated 1.3 s + jitter iOS CMAltimeter cadence during a 1.2 m/s climb,
        // including a 2.2 s callback jitter gap that used to zero out the 2.0 s window.
        let timestamps = [0i64, 1_300, 2_550, 3_900, 6_100, 7_450];
        let true_vz = 1.2f32;
        for &t in &timestamps {
            let z = true_vz * (t as f32 * 1e-3);
            vc.push_fast_z(t, z);
            if t >= 1_300 {
                let est = vc.estimate_vz(t);
                assert!((est - true_vz).abs() < 0.05, "t={t}: expected vz≈{true_vz}, got {est}");
            }
        }
        // Single sample or span < 500 ms still returns 0.0.
        let mut short = VerticalClassifier::default();
        short.push_fast_z(1_000, 0.0);
        assert_eq!(short.estimate_vz(1_000), 0.0);
        short.push_fast_z(1_400, 0.5);
        assert_eq!(short.estimate_vz(1_400), 0.0);
    }
}
