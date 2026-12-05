//! Train-piston-hardened barometer filter (ADR-05 Tier 1).
//!
//! A train entering an underground station pushes a pressure wave ahead of
//! it: `±0.4` to `±2.5 hPa` for one to four seconds. `2.5 hPa` is about
//! 21 m of barometric height — four storeys — so a naive filter turns every
//! arriving train into a floor change.
//!
//! The filter has two stages:
//!
//! 1. **Rolling median** over the admitted samples in `[t - 6 s, t]`. A slow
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

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BaroConfig {
    /// Rolling median window.
    pub window_ms: i64,
    /// Deviation from the median that opens a quarantine (~1.9 m).
    pub spike_gate_hpa: f32,
    /// Fraction of the gate the pressure must come back within to close a
    /// quarantine as a transient.
    pub return_fraction: f32,
    /// Longest train-piston wave to ride out.
    pub max_spike_ms: i64,
    /// A genuine change ends on a plateau at least this long…
    pub plateau_ms: i64,
    /// …whose samples stay within this spread.
    pub plateau_spread_hpa: f32,
    /// Faster than any lift a station uses (~3.8 m/s).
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
            return_fraction: 0.6,
            max_spike_ms: 4_500,
            plateau_ms: 1_500,
            plateau_spread_hpa: 0.12,
            max_vertical_rate_hpa_s: 0.45,
            calm_return_ms: 500,
            long_plateau_ms: 3_000,
            max_gap_ms: 10_000,
        }
    }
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
}

#[derive(Debug, Clone)]
struct Quarantine {
    start_ms: i64,
    /// Pressure the traveller's own gentle motion last reached.
    calm_hpa: f32,
    /// A violent jump has left the calm level and not come back.
    away: bool,
    last_jump_ms: i64,
    /// Since when the pressure has held steady near the calm level while away.
    returning_since: Option<i64>,
    samples: VecDeque<(i64, f32)>,
}

#[derive(Debug, Clone, Default)]
pub struct BarometerFilter {
    config: BaroConfig,
    window: VecDeque<(i64, f32)>,
    quarantine: Option<Quarantine>,
    median: Option<f32>,
    last_ms: Option<i64>,
    spikes_rejected: u32,
    scratch: Vec<f32>,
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

    /// Median of the newest admitted samples, quarantined ones included:
    /// the best guess at "the pressure here, now" for calibrating against a
    /// sign the traveller just scanned.
    pub fn recent_hpa(&mut self, span_ms: i64) -> Option<f32> {
        let now = self.last_ms?;
        self.scratch.clear();
        let recent = |&&(t, _): &&(i64, f32)| t >= now - span_ms;
        self.scratch.extend(self.window.iter().filter(recent).map(|&(_, p)| p));
        if let Some(q) = &self.quarantine {
            self.scratch.extend(q.samples.iter().filter(recent).map(|&(_, p)| p));
        }
        median_of(&mut self.scratch)
    }

    /// Forgets the window and starts again from `hpa` (after a Tier 0 fix
    /// told us where the traveller is, an old excursion is irrelevant).
    pub fn restart_at(&mut self, timestamp_ms: i64, hpa: f32) {
        self.window.clear();
        self.quarantine = None;
        self.window.push_back((timestamp_ms, hpa));
        self.median = Some(hpa);
        self.last_ms = Some(timestamp_ms);
    }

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
        };
        if !hpa.is_finite() || self.last_ms.is_some_and(|last| timestamp_ms < last) {
            out.out_of_order = true;
            return out;
        }
        if self.last_ms.is_some_and(|last| timestamp_ms - last > self.config.max_gap_ms) {
            self.window.clear();
            self.quarantine = None;
            self.median = None;
        }
        self.last_ms = Some(timestamp_ms);

        let Some(median) = self.median else {
            self.restart_at(timestamp_ms, hpa);
            out.filtered_hpa = hpa;
            return out;
        };
        let deviation = hpa - median;
        let cfg = self.config;
        // Moving faster than a person can change height, since the previous
        // sample or over the last second (a wave edge spans both scales)?
        let jump = self.quarantine.as_ref().is_some_and(|q| {
            let second = q.samples.iter().find(|&&(t, _)| t >= timestamp_ms - 1_000).copied();
            [second, q.samples.back().copied()].into_iter().flatten().any(|(t, p)| rate_exceeds(t, p, timestamp_ms, hpa, cfg.max_vertical_rate_hpa_s))
        });

        match &mut self.quarantine {
            None if deviation.abs() <= cfg.spike_gate_hpa => self.admit(timestamp_ms, hpa),
            None => {
                let last = self.window.back().copied();
                let violent = last.is_some_and(|(t, p)| rate_exceeds(t, p, timestamp_ms, hpa, cfg.max_vertical_rate_hpa_s));
                // Opened by a jump, the newest admitted samples may already
                // sit on its edge: the median is the calm level.
                let calm_hpa = if violent { median } else { hpa };
                let mut samples = VecDeque::new();
                samples.push_back((timestamp_ms, hpa));
                let last_jump_ms = if violent { timestamp_ms } else { i64::MIN / 2 };
                self.quarantine = Some(Quarantine { start_ms: timestamp_ms, calm_hpa, away: violent, last_jump_ms, returning_since: None, samples });
            }
            Some(_) if !jump && deviation.abs() <= cfg.spike_gate_hpa * cfg.return_fraction => {
                // Back where it was, and settled there (a wave's edge
                // sweeping through the old level is not a return): the
                // excursion was a transient.
                self.quarantine = None;
                self.spikes_rejected += 1;
                out.piston_spike_rejected = true;
                self.admit(timestamp_ms, hpa);
            }
            Some(q) => {
                let near_calm = (hpa - q.calm_hpa).abs() <= cfg.spike_gate_hpa;
                if jump {
                    if !q.away && !near_calm {
                        // Leaving the calm level from the last gentle sample.
                        q.away = true;
                        if let Some(&(_, p)) = q.samples.back() {
                            q.calm_hpa = p;
                        }
                    }
                    q.last_jump_ms = timestamp_ms;
                    q.returning_since = None;
                } else if !q.away {
                    q.calm_hpa = hpa;
                } else if near_calm {
                    let since = *q.returning_since.get_or_insert(timestamp_ms);
                    if timestamp_ms - since >= cfg.calm_return_ms {
                        q.away = false;
                        q.returning_since = None;
                        q.calm_hpa = hpa;
                    }
                } else {
                    q.returning_since = None;
                }
                q.samples.push_back((timestamp_ms, hpa));
                // Only the newest `long_plateau_ms` matter for the plateau tests.
                let keep = cfg.plateau_ms.max(cfg.long_plateau_ms);
                while q.samples.len() > 2 && q.samples[1].0 <= timestamp_ms - keep {
                    q.samples.pop_front();
                }
                let flat_for = |span: i64| {
                    let covers = q.samples.front().is_some_and(|&(t, _)| t <= timestamp_ms - span);
                    let (lo, hi) = q
                        .samples
                        .iter()
                        .filter(|&&(t, _)| t >= timestamp_ms - span)
                        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &(_, p)| (lo.min(p), hi.max(p)));
                    covers && hi - lo <= cfg.plateau_spread_hpa
                };
                let age = timestamp_ms - q.start_ms;
                let settled = !q.away || timestamp_ms - q.last_jump_ms >= cfg.max_spike_ms;
                if age >= cfg.max_spike_ms {
                    let plateau = (settled && flat_for(cfg.plateau_ms)) || flat_for(cfg.long_plateau_ms);
                    if plateau {
                        // A genuine level change: restart the window on the plateau.
                        let plateau: Vec<(i64, f32)> = q.samples.iter().copied().filter(|&(t, _)| t >= timestamp_ms - cfg.plateau_ms).collect();
                        self.quarantine = None;
                        self.window.clear();
                        self.window.extend(plateau);
                        self.recompute();
                        out.transition_confirmed = true;
                    }
                }
            }
        }

        out.filtered_hpa = self.median.unwrap_or(hpa);
        out.quarantined = self.quarantine.is_some();
        out.spikes_rejected_total = self.spikes_rejected;
        out
    }

    fn admit(&mut self, timestamp_ms: i64, hpa: f32) {
        self.window.push_back((timestamp_ms, hpa));
        while self.window.front().is_some_and(|&(t, _)| t < timestamp_ms - self.config.window_ms) {
            self.window.pop_front();
        }
        self.recompute();
    }

    fn recompute(&mut self) {
        self.scratch.clear();
        self.scratch.extend(self.window.iter().map(|&(_, p)| p));
        self.median = median_of(&mut self.scratch).or(self.median);
    }
}

fn rate_exceeds(t0: i64, p0: f32, t1: i64, p1: f32, max_rate: f32) -> bool {
    // Rates over very short spans are dominated by sensor noise.
    let dt = ((t1 - t0) as f32 / 1_000.0).max(0.5);
    (p1 - p0).abs() / dt > max_rate
}

fn median_of(values: &mut [f32]) -> Option<f32> {
    if values.is_empty() {
        return None;
    }
    let mid = values.len() / 2;
    let (_, &mut upper, _) = values.select_nth_unstable_by(mid, f32::total_cmp);
    if values.len() % 2 == 1 {
        return Some(upper);
    }
    let lower = values[..mid].iter().copied().fold(f32::NEG_INFINITY, f32::max);
    Some(0.5 * (lower + upper))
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
    fn median_handles_even_and_odd() {
        assert_eq!(median_of(&mut [3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median_of(&mut [4.0, 1.0, 3.0, 2.0]), Some(2.5));
        assert_eq!(median_of(&mut []), None);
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
        assert!((15_000..19_000).contains(&at), "confirmed at {at} ms");
        assert!((outs.last().unwrap().filtered_hpa - target).abs() < 0.02);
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
}
