//! Train-piston-hardened barometer filter (ADR-05 Tier 1).
//!
//! A train entering an underground station pushes a pressure wave ahead of
//! it: `±0.4` to `±2.5 hPa` for one to four seconds. `2.5 hPa` is about
//! 21 m of barometric height — four storeys — so a naive filter turns every
//! arriving train into a floor change.
//!
//! The filter has two stages:
//!
//! 1. **Time-weighted rolling median** over the admitted samples in
//!    `[t - 6 s, t]`. Each sample weighs the time it stands for (the
//!    interval since the sample before it), not one vote: phones sample
//!    irregularly — a 10 Hz burst during motion, 1 Hz when calm — and a
//!    count median would follow whatever the burst happened to read. A slow
//!    ramp (stairs, escalator: under ~0.04 hPa/s) never leaves the gate
//!    below and is followed directly, with the median's ~3 s lag.
//! 2. **Quarantine.** A sample more than `spike_gate_hpa` from the median is
//!    not admitted; it opens a quarantine. The quarantine ends one of two
//!    ways:
//!    - the pressure **returns** within the gate: the excursion was a
//!      transient (a piston wave) and is discarded — `piston_spike_rejected`;
//!    - the excursion **outlasts** the longest piston wave
//!      (`max_spike_ms`) **and** settles on a plateau: it was a genuine
//!      level change (an elevator ride). The median restarts from the
//!      plateau, so the new level is reported without the 6 s window's lag.
//!
//!    A jump faster than a person can change height
//!    (`max_vertical_rate_hpa_s`) leaves the *calm level* — the pressure the
//!    traveller's own gentle motion had reached. Every wave in the spec has
//!    such edges (a 0.4 hPa wave tapering over a second already peaks at
//!    0.6 hPa/s). While the pressure sits away from the calm level it may be
//!    the flat top of a wave, so a plateau there is only believed once no
//!    jump has happened for `max_spike_ms` — longer than any wave lasts;
//!    back-to-back waves keep resetting that clock. Back on the calm level
//!    (and steady there for `calm_return_ms`, so a wave edge sweeping
//!    through it does not count), the usual short plateau suffices: a stair
//!    climb with a train passing mid-flight is confirmed as soon as the wave
//!    has gone. A plateau of `long_plateau_ms` — longer than any wave's flat
//!    top — is believed wherever it is, so frequent trains cannot hold a
//!    genuine change in quarantine indefinitely.
//!
//! Ambient drift (weather, ventilation) moves far slower than the gate and
//! is followed by the median; the engine additionally re-references the
//! height while the traveller stands on a confidently known floor.

use std::collections::VecDeque;
use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BaroConfig {
    /// Rolling median window.
    pub window_ms: i64,
    /// Deviation from the median that opens a quarantine (~1.9 m).
    pub spike_gate_hpa: f32,
    /// Tighter deviation gate for fast fronts (`|dP/dt| > fast_front_rate_hpa_s`),
    /// catching sub-gate `0.15–0.22 hPa` piston noses before they leak into the median.
    pub fast_spike_gate_hpa: f32,
    /// Pressure rate (`hPa/s`) above which [`fast_spike_gate_hpa`](Self::fast_spike_gate_hpa) applies.
    pub fast_front_rate_hpa_s: f32,
    /// Minimum settled pressure step (`hPa`, ~2.1 m) required to emit `transition_confirmed`;
    /// smaller persistent plateaus (e.g. `< 0.25 hPa` HVAC drafts) re-admit without transitioning.
    pub min_transition_hpa: f32,
    /// Window for the fast barometer channel (`fast_hpa`), including quarantined samples.
    pub fast_window_ms: i64,
    /// Fraction of the gate the pressure must come back within to close a
    /// quarantine as a transient.
    pub return_fraction: f32,
    /// Longest train-piston wave to ride out.
    pub max_spike_ms: i64,
    /// A genuine change ends on a plateau at least this long…
    pub plateau_ms: i64,
    /// …whose samples stay within this spread.
    pub plateau_spread_hpa: f32,
    /// Faster than any lift a station uses (~2.5 m/s, 30 Pa/s).
    pub max_vertical_rate_hpa_s: f32,
    /// How long the pressure must hold steady near the calm level to be back on it.
    pub calm_return_ms: i64,
    /// A plateau this long is believed even off the calm level: longer than
    /// the flat top of any wave in the spec (a 4 s wave holds within the
    /// plateau spread for at most ~2.5 s).
    pub long_plateau_ms: i64,
    /// A gap longer than this restarts the filter.
    pub max_gap_ms: i64,
}

impl Default for BaroConfig {
    fn default() -> Self {
        Self {
            window_ms: 6_000,
            spike_gate_hpa: 0.22,
            fast_spike_gate_hpa: 0.14,
            fast_front_rate_hpa_s: 0.12,
            min_transition_hpa: 0.25,
            fast_window_ms: 1_500,
            return_fraction: 0.6,
            max_spike_ms: 7_500,
            plateau_ms: 1_500,
            plateau_spread_hpa: 0.12,
            max_vertical_rate_hpa_s: 0.30,
            calm_return_ms: 500,
            long_plateau_ms: 3_000,
            max_gap_ms: 10_000,
        }
    }
}

/// Pressures a working barometer can report: from far above any station to
/// far below any mine. Outside it — zero, a negative HAL sentinel, `NaN`,
/// overflow — the reading is a sensor fault, never a height.
pub const PLAUSIBLE_HPA: RangeInclusive<f32> = 100.0..=2_000.0;

/// Is `hpa` a reading a barometer could physically report?
pub fn plausible_hpa(hpa: f32) -> bool {
    PLAUSIBLE_HPA.contains(&hpa)
}

/// What one sample did to the filter.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct BaroOutput {
    pub timestamp_ms: i64,
    pub raw_hpa: f32,
    pub filtered_hpa: f32,
    pub quarantined: bool,
    pub piston_spike_rejected: bool,
    pub transition_confirmed: bool,
    pub spikes_rejected_total: u32,
    /// The sample was older than one already processed and was ignored.
    pub out_of_order: bool,
    /// The pressure is outside [`PLAUSIBLE_HPA`] and was ignored.
    pub implausible: bool,
}

/// Longest interval one sample stands for: a longer silence is a sensor
/// pause, not a reading that held.
const MAX_SAMPLE_SPAN_MS: i64 = 2_000;
/// Span of a sample with no predecessor: the nominal 10 Hz period.
const FIRST_SAMPLE_SPAN_MS: i64 = 100;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Sample {
    t: i64,
    hpa: f32,
    /// Milliseconds of signal this sample stands for.
    weight: f32,
}

impl Sample {
    fn new(t: i64, hpa: f32, previous_ms: Option<i64>) -> Self {
        let span = previous_ms.map_or(FIRST_SAMPLE_SPAN_MS, |prev| t.saturating_sub(prev).clamp(1, MAX_SAMPLE_SPAN_MS));
        Self { t, hpa, weight: span as f32 }
    }
}

/// Read-only summary of an active barometer quarantine, used by the engine for
/// topology-corroborated fast elevator confirmation (`quarantine_peek`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QuarantinePeek {
    /// Time-weighted mean pressure of the trailing flat plateau.
    pub plateau_hpa: f32,
    /// Difference `plateau_hpa - pre_excursion_median`.
    pub delta_hpa: f32,
    /// Milliseconds elapsed since quarantine opened.
    pub age_ms: i64,
    /// Duration of the trailing flat plateau within `plateau_spread_hpa`.
    pub plateau_ms: i64,
    /// True when the excursion stayed on one side of the pre-excursion median.
    pub monotonic: bool,
    /// True when a violent rate jump (`> max_vertical_rate_hpa_s`) was observed
    /// and has not returned to the calm level.
    pub violent: bool,
}

#[derive(Debug, Clone)]
struct Quarantine {
    start_ms: i64,
    /// Last calm window sample before quarantine opened, so wave fronts split
    /// across the quarantine boundary still expose their full `dP/dt`.
    base_t: i64,
    base_hpa: f32,
    /// Pressure the traveller's own gentle motion last reached.
    calm_hpa: f32,
    /// Sign of the initial excursion from the pre-excursion median (`+1.0` or `-1.0`).
    initial_sign: f32,
    /// True if the quarantined signal crossed to the opposite side of the median.
    sign_reversed: bool,
    /// A violent jump has left the calm level and not come back.
    away: bool,
    last_jump_ms: i64,
    /// Since when the pressure has held steady near the calm level while away.
    returning_since: Option<i64>,
    samples: VecDeque<Sample>,
}

#[derive(Debug, Clone, Default)]
pub struct BarometerFilter {
    config: BaroConfig,
    window: VecDeque<Sample>,
    quarantine: Option<Quarantine>,
    median: Option<f32>,
    last_ms: Option<i64>,
    /// 3-sample ring for noise-immune fast-front derivative estimation.
    last3: [f32; 3],
    last3_len: u8,
    /// Fixed 5-slot ring of recent positive inter-sample intervals (`dt_ms`, zero alloc).
    dt_ring: [i64; 5],
    dt_head: u8,
    dt_len: u8,
    spikes_rejected: u32,
    scratch: Vec<(f32, f32)>,
}

impl BarometerFilter {
    pub fn new(config: BaroConfig) -> Self {
        Self { config, ..Self::default() }
    }

    pub fn config(&self) -> &BaroConfig {
        &self.config
    }

    pub fn reset(&mut self) {
        *self = Self { config: self.config, spikes_rejected: self.spikes_rejected, ..Self::default() };
    }

    /// Current filtered pressure, once a sample has been seen.
    pub fn filtered_hpa(&self) -> Option<f32> {
        self.median
    }

    pub fn quarantined(&self) -> bool {
        self.quarantine.is_some()
    }

    pub fn spikes_rejected(&self) -> u32 {
        self.spikes_rejected
    }

    /// Median positive inter-sample interval (`ms`) over the last 5 samples,
    /// defaulting to `200 ms` when fewer than 2 intervals have been observed.
    #[inline(never)]
    pub fn median_dt_ms(&self) -> i64 {
        let n = self.dt_len as usize;
        if n < 2 {
            return 200;
        }
        let mut buf = [0i64; 5];
        buf[..n].copy_from_slice(&self.dt_ring[..n]);
        median_i64(&mut buf[..n])
    }

    /// Time-weighted median of the samples at most `max_age_ms` older than
    /// `now_ms`, quarantined ones included: the best guess at "the pressure
    /// here, now" for calibrating against a sign the traveller just scanned.
    /// `None` when the barometer has been silent for longer than that.
    pub fn recent_hpa(&mut self, now_ms: i64, max_age_ms: i64) -> Option<f32> {
        self.scratch.clear();
        for s in &self.window {
            if s.t <= now_ms && now_ms.saturating_sub(s.t) <= max_age_ms {
                self.scratch.push((s.hpa, s.weight));
            }
        }
        if let Some(q) = &self.quarantine {
            for s in &q.samples {
                if s.t <= now_ms && now_ms.saturating_sub(s.t) <= max_age_ms {
                    self.scratch.push((s.hpa, s.weight));
                }
            }
        }
        weighted_median(&mut self.scratch)
    }

    /// Fast barometer channel: adaptive time-weighted median over all plausible
    /// samples (quarantined ones included), widening to `min(2 * median_dt_ms, 4 s)`
    /// on sparse (~1.3 s) cadences so 2–3 samples are smoothed.
    pub fn fast_hpa(&mut self, now_ms: i64) -> Option<f32> {
        let eff_fast_window_ms = self.config.fast_window_ms.max(self.median_dt_ms().saturating_mul(2).min(4_000));
        self.recent_hpa(now_ms, eff_fast_window_ms)
    }

    /// Inspects an active quarantine without mutating filter state.
    #[inline(never)]
    pub fn quarantine_peek(&self, now_ms: i64) -> Option<QuarantinePeek> {
        let (q, median) = (self.quarantine.as_ref()?, self.median?);
        let last = q.samples.back()?;
        let mut lo = last.hpa;
        let mut hi = last.hpa;
        let mut earliest_t = last.t;
        let mut w_sum = 0.0f32;
        let mut wp_sum = 0.0f32;
        for s in q.samples.iter().rev() {
            let next_lo = lo.min(s.hpa);
            let next_hi = hi.max(s.hpa);
            if next_hi - next_lo > self.config.plateau_spread_hpa {
                break;
            }
            lo = next_lo;
            hi = next_hi;
            earliest_t = s.t;
            w_sum += s.weight;
            wp_sum += s.weight * s.hpa;
        }
        let plateau_hpa = if w_sum > 0.0 { wp_sum / w_sum } else { last.hpa };
        let delta_hpa = plateau_hpa - median;
        Some(QuarantinePeek {
            plateau_hpa,
            delta_hpa,
            age_ms: now_ms.saturating_sub(q.start_ms),
            plateau_ms: now_ms.saturating_sub(earliest_t),
            monotonic: !q.sign_reversed && delta_hpa * q.initial_sign > 0.0,
            violent: q.away,
        })
    }

    /// Commits the current quarantine's trailing plateau as a confirmed level
    /// change (called only after topology corroborates a non-violent ride).
    #[inline(never)]
    pub fn accept_quarantine_plateau(&mut self, now_ms: i64) -> Option<f32> {
        let q = self.quarantine.take()?;
        let cutoff = now_ms.saturating_sub(self.config.plateau_ms);
        self.window.clear();
        for s in q.samples {
            if s.t >= cutoff {
                self.window.push_back(s);
            }
        }
        if self.window.is_empty() {
            return None;
        }
        self.recompute();
        self.median
    }

    /// Forgets the window and starts again from `hpa` (after a Tier 0 fix
    /// told us where the traveller is, an old excursion is irrelevant).
    /// An implausible `hpa` leaves the filter untouched and returns false.
    pub fn restart_at(&mut self, timestamp_ms: i64, hpa: f32) -> bool {
        if !plausible_hpa(hpa) {
            return false;
        }
        self.window.clear();
        self.quarantine = None;
        self.window.push_back(Sample::new(timestamp_ms, hpa, None));
        self.median = Some(hpa);
        self.last_ms = Some(timestamp_ms);
        self.last3 = [hpa; 3];
        self.last3_len = 1;
        true
    }

    #[inline(never)]
    pub fn push(&mut self, timestamp_ms: i64, hpa: f32) -> BaroOutput {
        let mut out = BaroOutput {
            timestamp_ms,
            raw_hpa: hpa,
            filtered_hpa: self.median.unwrap_or(hpa),
            quarantined: self.quarantine.is_some(),
            piston_spike_rejected: false,
            transition_confirmed: false,
            spikes_rejected_total: self.spikes_rejected,
            out_of_order: false,
            implausible: false,
        };
        if !plausible_hpa(hpa) {
            out.implausible = true;
            return out;
        }
        if self.last_ms.is_some_and(|last| timestamp_ms < last) {
            out.out_of_order = true;
            return out;
        }
        let prev_ms = self.last_ms;
        let prev_raw_hpa = (self.last3_len > 0).then_some(self.last3[2]);
        let mut gap_reset = false;
        if prev_ms.is_some_and(|last| timestamp_ms.saturating_sub(last) > self.config.max_gap_ms) {
            self.window.clear();
            self.quarantine = None;
            self.median = None;
            gap_reset = true;
        } else if let Some(last) = prev_ms {
            let dt = timestamp_ms.saturating_sub(last);
            if dt > 0 {
                if let Some(slot) = self.dt_ring.get_mut(self.dt_head as usize) {
                    *slot = dt;
                }
                self.dt_head = if self.dt_head >= 4 { 0 } else { self.dt_head + 1 };
                self.dt_len = self.dt_len.saturating_add(1).min(5);
            }
        }
        let sample = Sample::new(timestamp_ms, hpa, self.last_ms);
        self.last_ms = Some(timestamp_ms);
        self.last3[0] = self.last3[1];
        self.last3[1] = self.last3[2];
        self.last3[2] = hpa;
        self.last3_len = self.last3_len.saturating_add(1).min(3);
        let smooth_hpa = if self.last3_len >= 3 { median3(self.last3[0], self.last3[1], self.last3[2]) } else { hpa };

        let Some(median) = self.median else {
            self.restart_at(timestamp_ms, hpa);
            out.filtered_hpa = hpa;
            return out;
        };
        let deviation = hpa - median;
        let cfg = self.config;
        // Single-interval aliased jump detector for sparse (~1.3 s) iOS CMAltimeter
        // callbacks where a piston pulse can alias below `max_vertical_rate_hpa_s`.
        // Bounded tightly to single-callback iOS cadence (0.8–1.6 s) and >= 0.45 hPa
        // so high-speed 2.5 m/s elevators (~0.39 hPa at 1.3 s) and 1.5 m/s elevators
        // across 2.1 s jitter gaps (~0.38 hPa) are never falsely flagged violent.
        let aliased_jump = match (gap_reset, prev_ms, prev_raw_hpa) {
            (false, Some(pt), Some(pp)) => {
                let dt_ms = timestamp_ms.saturating_sub(pt);
                let jump_cap = (cfg.max_vertical_rate_hpa_s * 1.35).max(0.45);
                (800..=1_600).contains(&dt_ms) && (hpa - pp).abs() > jump_cap
            }
            _ => false,
        };
        // Moving faster than a person can change height, since the previous
        // sample, over the last second, or from the pre-quarantine baseline?
        let jump = aliased_jump
            || self.quarantine.as_ref().is_some_and(|q| {
                queue_rate_exceeds(&q.samples, timestamp_ms, hpa, 0.5, cfg.max_vertical_rate_hpa_s, false)
                    || (timestamp_ms.saturating_sub(q.base_t) <= 1_500
                        && rate_exceeds_span(q.base_t, q.base_hpa, timestamp_ms, hpa, 0.5, cfg.max_vertical_rate_hpa_s))
            });

        let open_gate = if self.quarantine.is_none() && queue_rate_exceeds(&self.window, timestamp_ms, smooth_hpa, 0.5, cfg.fast_front_rate_hpa_s, true) {
            cfg.fast_spike_gate_hpa.min(cfg.spike_gate_hpa)
        } else {
            cfg.spike_gate_hpa
        };

        match &mut self.quarantine {
            None if deviation.abs() <= open_gate => self.admit(sample),
            None => {
                let violent = aliased_jump || queue_rate_exceeds(&self.window, timestamp_ms, hpa, 0.5, cfg.max_vertical_rate_hpa_s, false);
                // Opened by a jump, the newest admitted samples may already
                // sit on its edge: the median is the calm level.
                let calm_hpa = if violent { median } else { hpa };
                let mut samples = VecDeque::new();
                samples.push_back(sample);
                let last_jump_ms = if violent { timestamp_ms } else { i64::MIN / 2 };
                let initial_sign = if deviation >= 0.0 { 1.0 } else { -1.0 };
                let (base_t, base_hpa) = self.window.back().map_or((timestamp_ms, median), |s| (s.t, s.hpa));
                self.quarantine = Some(Quarantine {
                    start_ms: timestamp_ms,
                    base_t,
                    base_hpa,
                    calm_hpa,
                    initial_sign,
                    sign_reversed: false,
                    away: violent,
                    last_jump_ms,
                    returning_since: None,
                    samples,
                });
            }
            Some(_) if !jump && deviation.abs() <= cfg.spike_gate_hpa * cfg.return_fraction => {
                // Back where it was, and settled there (a wave's edge
                // sweeping through the old level is not a return): the
                // excursion was a transient.
                self.quarantine = None;
                self.spikes_rejected += 1;
                out.piston_spike_rejected = true;
                self.admit(sample);
            }
            Some(q) => {
                if deviation * q.initial_sign < -0.05 {
                    q.sign_reversed = true;
                }
                let near_calm = (hpa - q.calm_hpa).abs() <= cfg.spike_gate_hpa;
                if jump {
                    if !q.away && !near_calm {
                        // Leaving the calm level from the last gentle sample.
                        q.away = true;
                        if let Some(last) = q.samples.back() {
                            q.calm_hpa = last.hpa;
                        }
                    }
                    q.last_jump_ms = timestamp_ms;
                    q.returning_since = None;
                } else if !q.away {
                    q.calm_hpa = hpa;
                } else if near_calm {
                    let since = *q.returning_since.get_or_insert(timestamp_ms);
                    if timestamp_ms.saturating_sub(since) >= cfg.calm_return_ms {
                        q.away = false;
                        q.returning_since = None;
                        q.calm_hpa = hpa;
                    }
                } else {
                    q.returning_since = None;
                }
                q.samples.push_back(sample);
                // Only the newest `long_plateau_ms` matter for the plateau tests.
                let keep = cfg.plateau_ms.max(cfg.long_plateau_ms);
                while q.samples.len() > 2 && q.samples[1].t <= timestamp_ms.saturating_sub(keep) {
                    q.samples.pop_front();
                }
                let age = timestamp_ms.saturating_sub(q.start_ms);
                let settled = !q.away || timestamp_ms.saturating_sub(q.last_jump_ms) >= cfg.max_spike_ms;
                if age >= cfg.max_spike_ms {
                    let plateau = (settled && queue_flat_for(&q.samples, timestamp_ms, cfg.plateau_ms, cfg.plateau_spread_hpa))
                        || queue_flat_for(&q.samples, timestamp_ms, cfg.long_plateau_ms, cfg.plateau_spread_hpa);
                    if plateau {
                        let cutoff = timestamp_ms.saturating_sub(cfg.plateau_ms);
                        self.scratch.clear();
                        for s in &q.samples {
                            if s.t >= cutoff {
                                self.scratch.push((s.hpa, s.weight));
                            }
                        }
                        let plateau_hpa = weighted_median(&mut self.scratch).unwrap_or(hpa);
                        let q = self.quarantine.take().unwrap();
                        let genuine = (plateau_hpa - median).abs() >= cfg.min_transition_hpa;
                        if genuine {
                            self.window.clear();
                            out.transition_confirmed = true;
                        }
                        for s in q.samples {
                            if s.t >= cutoff {
                                self.window.push_back(s);
                            }
                        }
                        if !genuine {
                            while self.window.front().is_some_and(|s| s.t < timestamp_ms.saturating_sub(cfg.window_ms)) {
                                self.window.pop_front();
                            }
                        }
                        self.recompute();
                    }
                }
            }
        }

        out.filtered_hpa = self.median.unwrap_or(hpa);
        out.quarantined = self.quarantine.is_some();
        out.spikes_rejected_total = self.spikes_rejected;
        out
    }

    fn admit(&mut self, sample: Sample) {
        self.window.push_back(sample);
        while self.window.front().is_some_and(|s| s.t < sample.t.saturating_sub(self.config.window_ms)) {
            self.window.pop_front();
        }
        self.recompute();
    }

    fn recompute(&mut self) {
        self.scratch.clear();
        for s in &self.window {
            self.scratch.push((s.hpa, s.weight));
        }
        self.median = weighted_median(&mut self.scratch).or(self.median);
    }
}

#[inline(never)]
fn queue_flat_for(samples: &VecDeque<Sample>, now_ms: i64, span: i64, spread: f32) -> bool {
    let cutoff = now_ms.saturating_sub(span);
    if !samples.front().is_some_and(|s| s.t <= cutoff) {
        return false;
    }
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for s in samples {
        if s.t >= cutoff {
            lo = lo.min(s.hpa);
            hi = hi.max(s.hpa);
        }
    }
    hi - lo <= spread
}

#[inline(never)]
fn queue_rate_exceeds(queue: &VecDeque<Sample>, t1: i64, p1: f32, min_dt_s: f32, max_rate: f32, slow_back_only: bool) -> bool {
    let cutoff = t1.saturating_sub(1_000);
    for s in queue {
        if s.t >= cutoff {
            if rate_exceeds_span(s.t, s.hpa, t1, p1, min_dt_s, max_rate) {
                return true;
            }
            break;
        }
    }
    if let Some(last) = queue.back() {
        if (!slow_back_only || t1.saturating_sub(last.t) >= 350) && rate_exceeds_span(last.t, last.hpa, t1, p1, min_dt_s, max_rate) {
            return true;
        }
    }
    false
}

fn rate_exceeds_span(t0: i64, p0: f32, t1: i64, p1: f32, min_dt_s: f32, max_rate: f32) -> bool {
    // Rates over very short spans are dominated by sensor noise.
    let dt = (t1.saturating_sub(t0) as f32 / 1_000.0).max(min_dt_s);
    (p1 - p0).abs() / dt > max_rate
}

#[inline]
fn median3(a: f32, b: f32, c: f32) -> f32 {
    a.max(b).min(a.min(b).max(c))
}

/// Compact in-place median of a small non-empty `i64` slice (zero alloc).
#[inline(never)]
pub(crate) fn median_i64(buf: &mut [i64]) -> i64 {
    let n = buf.len();
    for i in 1..n {
        let v = buf[i];
        let mut j = i;
        while j > 0 && v < buf[j - 1] {
            buf[j] = buf[j - 1];
            j -= 1;
        }
        buf[j] = v;
    }
    let mid = n / 2;
    if n % 2 == 1 {
        buf[mid]
    } else {
        buf[mid - 1] + (buf[mid] - buf[mid - 1]) / 2
    }
}

/// Median of `(value, weight)` pairs: the value at which half the total
/// weight lies on either side. When the halves split exactly between two
/// values, their mean — with equal weights, the ordinary median.
///
/// Uses a compact Shell sort (Ciura gaps) for small barometer windows (`N <= ~60`)
/// instead of `slice::sort_unstable_by` to avoid pulling an 8 KB quicksort into Wasm.
#[inline(never)]
fn weighted_median(samples: &mut [(f32, f32)]) -> Option<f32> {
    const GAPS: [usize; 5] = [57, 23, 10, 4, 1];
    let n = samples.len();
    for gap in GAPS {
        if gap >= n {
            continue;
        }
        for i in gap..n {
            let v = samples[i];
            let mut j = i;
            while j >= gap && v.0.total_cmp(&samples[j - gap].0).is_lt() {
                samples[j] = samples[j - gap];
                j -= gap;
            }
            samples[j] = v;
        }
    }
    let half = 0.5 * samples.iter().map(|&(_, w)| f64::from(w)).sum::<f64>();
    let mut below = 0.0;
    for (i, &(value, weight)) in samples.iter().enumerate() {
        below += f64::from(weight);
        if below > half {
            return Some(value);
        }
        if below == half {
            return Some(samples.get(i + 1).map_or(value, |&(next, _)| 0.5 * (value + next)));
        }
    }
    samples.last().map(|&(value, _)| value)
}

/// Hypsometric height of `hpa` above the level where `reference_hpa` was read.
pub fn height_above_m(hpa: f32, reference_hpa: f32) -> f32 {
    44_330.0 * (1.0 - (hpa / reference_hpa).powf(0.190_263))
}

/// Pressure `height_m` above a level reading `reference_hpa` (inverse of [`height_above_m`]).
pub fn pressure_at_height(reference_hpa: f32, height_m: f32) -> f32 {
    reference_hpa * (1.0 - height_m / 44_330.0).powf(5.255_88)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(filter: &mut BarometerFilter, from_ms: i64, to_ms: i64, signal: impl Fn(i64) -> f32) -> Vec<BaroOutput> {
        (from_ms..to_ms).step_by(100).map(|t| filter.push(t, signal(t))).collect()
    }

    #[test]
    fn weighted_median_with_equal_weights_is_the_median() {
        assert_eq!(weighted_median(&mut [(3.0, 1.0), (1.0, 1.0), (2.0, 1.0)]), Some(2.0));
        assert_eq!(weighted_median(&mut [(4.0, 1.0), (1.0, 1.0), (3.0, 1.0), (2.0, 1.0)]), Some(2.5));
        assert_eq!(weighted_median(&mut []), None);
    }

    #[test]
    fn weighted_median_follows_time_not_sample_count() {
        // Three seconds at 1 Hz outweigh twenty samples taken in two seconds.
        let mut samples: Vec<(f32, f32)> = vec![(1_010.0, 1_000.0); 3];
        samples.extend([(1_010.2, 100.0); 20]);
        assert_eq!(weighted_median(&mut samples), Some(1_010.0));
    }

    /// `(t, hPa)` at 1 Hz outside `burst` and 10 Hz inside it, as a phone
    /// that wakes its sensor hub when it feels motion delivers them.
    fn irregular(from_ms: i64, to_ms: i64, burst: std::ops::Range<i64>, signal: impl Fn(i64) -> f32) -> Vec<(i64, f32)> {
        (from_ms..to_ms).step_by(100).filter(|t| t % 1_000 == 0 || burst.contains(t)).map(|t| (t, signal(t))).collect()
    }

    /// A storey is ~4 m; reporting a height half a storey off the truth would flip the floor.
    fn floor_jumps(outs: &[BaroOutput], truth_hpa: f32) -> usize {
        outs.iter().filter(|o| height_above_m(o.filtered_hpa, truth_hpa).abs() > 2.0).count()
    }

    #[test]
    fn irregular_burst_during_a_piston_spike_causes_no_floor_jump() {
        let base = 1_010.0;
        // 2.5 s wave: +2.0 hPa as the train pushes in, -2.0 hPa as it pulls out,
        // sampled at 10 Hz while the 1 Hz calm baseline is all that surrounds it.
        let lobe = |t: i64, start: i64, amplitude: f32| {
            // Flat top with 250 ms edges.
            let into = (t - start).min(start + 1_250 - t);
            amplitude * (into as f32 / 250.0).clamp(0.0, 1.0)
        };
        let samples = irregular(0, 60_000, 29_500..33_000, |t| base + lobe(t, 30_000, 2.0) + lobe(t, 31_250, -2.0));
        let mut f = BarometerFilter::new(BaroConfig::default());
        let outs: Vec<BaroOutput> = samples.iter().map(|&(t, p)| f.push(t, p)).collect();
        assert_eq!(floor_jumps(&outs, base), 0);
        assert!(outs.iter().all(|o| !o.transition_confirmed), "a wave was taken for a level change");
        assert!(outs.iter().all(|o| (o.filtered_hpa - base).abs() < 0.03), "the wave leaked into the median");
        assert!(f.spikes_rejected() >= 1);
    }

    #[test]
    fn a_fast_burst_cannot_outvote_the_calm_baseline() {
        // A sub-gate offset read only during a 10 Hz burst: by count it is 25
        // samples against the window's 8 calm ones; by time it is 2.5 s of the
        // 6 s window, so the median stays on the baseline.
        let base = 1_010.0;
        let samples = irregular(0, 40_000, 19_500..22_500, |t| if (20_000..22_500).contains(&t) { base + 0.12 } else { base });
        let mut f = BarometerFilter::new(BaroConfig::default());
        let outs: Vec<BaroOutput> = samples.iter().map(|&(t, p)| f.push(t, p)).collect();
        assert!(outs.iter().all(|o| !o.quarantined));
        let worst = outs.iter().map(|o| (o.filtered_hpa - base).abs()).fold(0.0, f32::max);
        assert!(worst < 0.01, "median pulled {worst} hPa toward the burst");
        assert_eq!(floor_jumps(&outs, base), 0);
    }

    #[test]
    fn height_round_trips() {
        let p = pressure_at_height(1_013.25, 5.0);
        assert!((height_above_m(p, 1_013.25) - 5.0).abs() < 0.01);
        // About 8.3 m per hPa near sea level.
        assert!((height_above_m(1_012.25, 1_013.25) - 8.3).abs() < 0.2);
    }

    #[test]
    fn rejects_a_four_second_flat_topped_wave() {
        let mut f = BarometerFilter::new(BaroConfig::default());
        run(&mut f, 0, 10_000, |_| 1_010.0);
        let outs = run(&mut f, 10_000, 20_000, |t| if (11_000..15_000).contains(&t) { 1_012.5 } else { 1_010.0 });
        assert!(outs.iter().all(|o| (o.filtered_hpa - 1_010.0).abs() < 0.01), "piston wave leaked into the median");
        assert_eq!(outs.iter().filter(|o| o.piston_spike_rejected).count(), 1);
    }

    #[test]
    fn follows_an_elevator_ride_once_it_settles() {
        let mut f = BarometerFilter::new(BaroConfig::default());
        run(&mut f, 0, 10_000, |_| 1_010.0);
        // 5 m up at 1 m/s: -0.6 hPa over 5 s, then hold.
        let target = pressure_at_height(1_010.0, 5.0);
        let outs = run(&mut f, 10_000, 25_000, |t| if t < 15_000 { 1_010.0 + (target - 1_010.0) * (t - 10_000) as f32 / 5_000.0 } else { target });
        let confirmed = outs.iter().position(|o| o.transition_confirmed).expect("ride confirmed");
        let at = outs[confirmed].timestamp_ms;
        assert!((15_000..21_000).contains(&at), "confirmed at {at} ms");
        assert!((outs.last().unwrap().filtered_hpa - target).abs() < 0.02);
    }

    #[test]
    fn sparse_cadence_aliased_jump_marks_violent_and_widens_fast_window() {
        let mut f = BarometerFilter::new(BaroConfig::default());
        assert_eq!(f.median_dt_ms(), 200, "defaults to 200 ms with < 2 intervals");
        // Establish 1.3 s cadence (~iOS CMAltimeter).
        for k in 0..5i64 {
            f.push(k * 1_300, 1_010.0);
        }
        assert_eq!(f.median_dt_ms(), 1_300);
        // Single-callback +0.50 hPa aliased piston pulse over 1.3 s (> 0.45 hPa cap) flags violent.
        let out = f.push(5 * 1_300, 1_010.50);
        assert!(out.quarantined);
        let peek = f.quarantine_peek(5 * 1_300).expect("active quarantine");
        assert!(peek.violent, "aliased 1.3 s single-interval jump > 0.45 hPa must be flagged violent: {peek:?}");
        // Adaptive fast_window_ms (`2 * 1300 = 2600 ms`) still includes the calm samples before the jump,
        // so `fast_hpa` is smoothed across multiple samples rather than tracking a single noisy sample.
        let fast = f.fast_hpa(5 * 1_300).expect("fast_hpa available");
        assert!((fast - 1_010.0).abs() < 0.25, "fast_hpa should smooth across 2-3 samples at 1.3 s cadence: {fast}");
    }

    #[test]
    fn fast_elevator_at_1_3s_and_jitter_gap_at_2_1s_stay_non_violent() {
        // 1) Genuine 2.5 m/s high-speed elevator at 1.3 s iOS cadence (~0.388 hPa/interval <= 0.45 hPa).
        let mut f_fast = BarometerFilter::new(BaroConfig::default());
        for k in 0..5i64 {
            f_fast.push(k * 1_300, 1_010.0);
        }
        let mut t = 4 * 1_300;
        let mut z = 0.0f32;
        for _ in 0..3 {
            t += 1_300;
            z += 2.5 * 1.3; // 3.25 m per 1.3 s interval (~0.388 hPa)
            f_fast.push(t, pressure_at_height(1_010.0, z));
        }
        let peek_fast = f_fast.quarantine_peek(t).expect("2.5 m/s elevator enters quarantine");
        assert!(!peek_fast.violent, "genuine 2.5 m/s elevator at 1.3 s cadence must stay non-violent: {peek_fast:?}");

        // 2) Genuine 1.5 m/s elevator across a 2.1 s callback jitter gap (~0.376 hPa, dt=2100 ms > 1600 ms).
        let mut f_jit = BarometerFilter::new(BaroConfig::default());
        for k in 0..5i64 {
            f_jit.push(k * 1_300, 1_010.0);
        }
        let t0 = 4 * 1_300;
        let t1 = t0 + 2_100;
        let p1 = pressure_at_height(1_010.0, 1.5 * 2.1); // 3.15 m (~0.376 hPa)
        f_jit.push(t1, p1);
        let peek_jit = f_jit.quarantine_peek(t1).expect("1.5 m/s elevator across 2.1 s gap enters quarantine");
        assert!(!peek_jit.violent, "genuine 1.5 m/s elevator across 2.1 s jitter gap must stay non-violent: {peek_jit:?}");
    }

    #[test]
    fn implausible_pressures_are_ignored() {
        let mut f = BarometerFilter::new(BaroConfig::default());
        run(&mut f, 0, 2_000, |_| 1_010.0);
        for (t, bad) in [(2_000, 0.0), (2_100, -1.0), (2_200, f32::NAN), (2_300, f32::INFINITY), (2_400, f32::NEG_INFINITY), (2_500, 1e9), (2_600, 99.0)] {
            let out = f.push(t, bad);
            assert!(out.implausible && !out.quarantined, "{bad}: {out:?}");
            assert_eq!(f.filtered_hpa(), Some(1_010.0));
        }
        assert!(!f.restart_at(3_000, f32::NAN) && !f.restart_at(3_000, -1.0) && !f.restart_at(3_000, 0.0));
        assert_eq!(f.filtered_hpa(), Some(1_010.0));
        assert_eq!(f.recent_hpa(3_000, 2_000), Some(1_010.0));
        let out = f.push(3_000, 1_010.0);
        assert!(!out.implausible && !out.out_of_order && out.filtered_hpa == 1_010.0);
    }

    #[test]
    fn extreme_timestamps_do_not_overflow() {
        for start in [i64::MIN, i64::MIN + 100, i64::MAX - 10_000] {
            let mut f = BarometerFilter::new(BaroConfig::default());
            let outs: Vec<BaroOutput> = (0..50i64).map(|k| f.push(start.saturating_add(k * 100), 1_010.0 + if k > 20 { 2.0 } else { 0.0 })).collect();
            assert!(outs.iter().all(|o| o.filtered_hpa.is_finite()), "{start}");
            assert!(f.recent_hpa(start.saturating_add(4_900), 2_000).is_some());
        }
        let mut f = BarometerFilter::new(BaroConfig::default());
        for t in [i64::MIN, i64::MIN + 100, 0, i64::MAX - 10, i64::MAX] {
            let out = f.push(t, 1_010.0);
            assert!(!out.out_of_order && out.filtered_hpa == 1_010.0, "{t}: {out:?}");
        }
        // Going back from the end of time is out of order, not a wrap.
        assert!(f.push(i64::MIN, 1_010.0).out_of_order);
        assert_eq!(f.recent_hpa(i64::MAX, 2_000), Some(1_010.0));
        assert_eq!(f.recent_hpa(i64::MIN, i64::MAX), None, "samples after `now` are not recent");
    }

    #[test]
    fn recent_pressure_is_measured_from_the_caller_s_clock() {
        let mut f = BarometerFilter::new(BaroConfig::default());
        run(&mut f, 0, 2_000, |_| 1_010.0);
        assert_eq!(f.recent_hpa(2_000, 2_000), Some(1_010.0));
        // A minute of silence: the last reading is no longer "here, now".
        assert_eq!(f.recent_hpa(62_000, 2_000), None);
    }

    #[test]
    fn follows_a_slow_stair_climb_without_quarantine() {
        let mut f = BarometerFilter::new(BaroConfig::default());
        run(&mut f, 0, 10_000, |_| 1_010.0);
        let target = pressure_at_height(1_010.0, 5.0);
        let outs = run(&mut f, 10_000, 40_000, |t| 1_010.0 + (target - 1_010.0) * ((t - 10_000) as f32 / 20_000.0).min(1.0));
        assert!(outs.iter().all(|o| !o.quarantined));
        assert!((outs.last().unwrap().filtered_hpa - target).abs() < 0.02);
    }

    #[test]
    fn fast_front_trap_catches_sub_gate_piston_wave_and_hvac_guard_blocks_sub_025_transition() {
        // 0.18 hPa fast piston wave (< 0.22 normal gate, > 0.14 fast-front trap) quarantines & rejects.
        let mut f = BarometerFilter::new(BaroConfig::default());
        run(&mut f, 0, 10_000, |_| 1_010.0);
        let outs = run(&mut f, 10_000, 18_000, |t| if (11_000..13_000).contains(&t) { 1_010.18 } else { 1_010.0 });
        assert!(outs.iter().any(|o| o.quarantined), "0.18 hPa fast front must enter quarantine");
        assert!(outs.iter().any(|o| o.piston_spike_rejected), "returning sub-gate wave must be rejected");
        assert!(outs.iter().all(|o| !o.transition_confirmed));
        assert!(outs.iter().all(|o| (o.filtered_hpa - 1_010.0).abs() < 0.02));

        // Persistent 0.20 hPa HVAC step (< 0.25 hPa min_transition_hpa) must never fire transition_confirmed.
        let mut f = BarometerFilter::new(BaroConfig::default());
        run(&mut f, 0, 10_000, |_| 1_010.0);
        let outs = run(&mut f, 10_000, 25_000, |t| if t >= 11_000 { 1_010.20 } else { 1_010.0 });
        assert!(outs.iter().all(|o| !o.transition_confirmed), "< 0.25 hPa HVAC plateau must not confirm a transition");
        assert!(!f.quarantined(), "HVAC plateau should eventually close quarantine smoothly");
    }

    #[test]
    fn quarantine_peek_and_fast_hpa_track_calm_elevator_and_reject_violent_spike() {
        let mut f = BarometerFilter::new(BaroConfig::default());
        run(&mut f, 0, 10_000, |_| 1_010.0);
        let target = pressure_at_height(1_010.0, 5.5);
        // Smooth 2.0 m/s elevator climb (~2.75 s), then hold 1.5 s.
        for t in (10_000..14_500).step_by(100) {
            let p = if t < 12_750 { 1_010.0 + (target - 1_010.0) * (t - 10_000) as f32 / 2_750.0 } else { target };
            f.push(t, p);
        }
        let fast = f.fast_hpa(14_400).expect("fast channel available");
        assert!((fast - target).abs() < 0.05, "fast channel should already track arrival: {fast} vs {target}");
        let peek = f.quarantine_peek(14_400).expect("elevator still in quarantine before max_spike_ms");
        assert!(!peek.violent && peek.monotonic && peek.plateau_ms >= 1_000 && peek.delta_hpa.abs() >= 0.25, "{peek:?}");
        let accepted = f.accept_quarantine_plateau(14_400).expect("accept plateau");
        assert!((accepted - target).abs() < 0.05);
        assert!(!f.quarantined());
    }
}
