//! Can this train be caught? (SPEC §6.1, §6.2)
//!
//! A delay estimate never makes a train easier to catch (invariant 3). The
//! cutoff starts at the printed departure; only a fresh sighting of the
//! train can move it later, through `observed_bound`.

use knz_core::Profile;
use serde::Serialize;

use crate::ids::UnixMs;
use crate::live::{LiveTrain, Sighting, BOUND_MAX_AGE_MS};
use crate::network::{Network, Service};

/// Clock uncertainty without a sample in the last hour.
pub const UNSAMPLED_UNCERTAINTY_MS: i64 = 120_000;
/// A clock sample older than this no longer counts.
pub const CLOCK_SAMPLE_MAX_AGE_MS: i64 = 3_600_000;

/// One reading of the gateway `Date` header (§6.2), in device time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockSample {
    /// `server_date + 500 ms − midpoint(request, response)`.
    pub offset_ms: i64,
    /// Half the round trip + 500 ms.
    pub uncertainty_ms: i64,
    /// Device time of the sample.
    pub sampled_at_device_ms: UnixMs,
}

/// The corrected time every engine computation uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct EngineClock {
    pub now: UnixMs,
    pub uncertainty_ms: i64,
    /// No recent sample: the train list says "check the station clock".
    pub check_station_clock: bool,
}

impl EngineClock {
    pub fn correct(device_now: UnixMs, sample: Option<ClockSample>) -> Self {
        match sample {
            Some(s) if (0..=CLOCK_SAMPLE_MAX_AGE_MS).contains(&(device_now - s.sampled_at_device_ms)) => {
                Self { now: device_now + s.offset_ms, uncertainty_ms: s.uncertainty_ms.max(0), check_station_clock: false }
            }
            stale => Self { now: device_now + stale.map_or(0, |s| s.offset_ms), uncertainty_ms: UNSAMPLED_UNCERTAINTY_MS, check_station_clock: true },
        }
    }

    /// The demo: no offset, no uncertainty.
    pub fn exact(now: UnixMs) -> Self {
        Self { now, uncertainty_ms: 0, check_station_clock: false }
    }
}

fn step_free(profile: Profile) -> bool {
    matches!(profile, Profile::StepFree | Profile::Assisted)
}

/// Expected walk raised to its high estimate: × 1.25 for Fastest and
/// Shortest, × 1.5 for StepFree and Assisted, rounded up.
pub fn walk_hi_ms(profile: Profile, walk_ms: i64) -> i64 {
    let (num, den) = if step_free(profile) { (3, 2) } else { (5, 4) };
    (walk_ms.max(0) * num + den - 1) / den
}

/// Time to be ready at the door before the train leaves: 30 s, or 75 s step-free.
pub fn board_margin_ms(profile: Profile) -> i64 {
    if step_free(profile) {
        75_000
    } else {
        30_000
    }
}

/// The printed departure at second 00 of its minute: the earliest reading
/// of a minute-precision timetable.
pub fn scheduled_departure_ms(network: &Network, departure_s: i32) -> UnixMs {
    network.unix_ms(departure_s.div_euclid(60) * 60)
}

/// `observed_at + max(0, 0.85 × run(next → A) − 60 s)`, or `None` when the
/// sighting is older than 90 s, is stamped in the future, or cannot be
/// placed before A.
///
/// `run` is the scheduled time from `next`'s departure to A's arrival, 0 when
/// `next` is A. It is also 0 when either of those two times is missing: the
/// other time of the stop would count a dwell as running time. Starting from
/// `to` matters: a train seen between stations may be about to arrive there.
/// `0.85 × run` is rounded down to the second.
pub fn observed_bound(service: &Service, a_pos: usize, train: &LiveTrain, sighting: Sighting, now: UnixMs) -> Option<UnixMs> {
    if !(0..=BOUND_MAX_AGE_MS).contains(&train.age_ms(now)) {
        return None;
    }
    let next = sighting.next();
    if next > a_pos {
        return None;
    }
    let run_ms = if next == a_pos {
        0
    } else {
        match (service.stops[next].departure_s, service.stops[a_pos].arrival_s) {
            (Some(leave), Some(reach)) => i64::from(reach - leave).max(0) * 1000,
            _ => 0,
        }
    };
    let credited = (run_ms * 85 / 100) / 1000 * 1000;
    Some(train.observed_at_unix_ms + (credited - 60_000).max(0))
}

/// Inputs of one catch decision. All times are the corrected clock.
#[derive(Debug, Clone, Copy)]
pub struct CatchInput {
    pub now: UnixMs,
    pub profile: Profile,
    /// `walk_A_hi`: the expected walk to the door raised by [`walk_hi_ms`].
    pub walk_a_hi_ms: i64,
    /// Set by the traveller, 0 by default. Not hidden in the margin.
    pub assistance_lead_ms: i64,
    pub clock_uncertainty_ms: i64,
    /// Printed departure at A, at second 00.
    pub scheduled_departure_ms: UnixMs,
    pub observed_bound: Option<UnixMs>,
    /// Departed, cancelled or closed.
    pub closed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Catch {
    pub ready_hi: UnixMs,
    pub cutoff: UnixMs,
    pub slack_ms: i64,
    pub catchable: bool,
}

/// ```text
/// ready_hi  = now + walk_A_hi + assistance_lead
/// earliest  = max(scheduled_departure_A, observed_bound)
/// cutoff    = earliest − board_margin − clock_uncertainty
/// catchable = ready_hi ≤ cutoff and not departed, cancelled or closed
/// ```
pub fn catch(input: &CatchInput) -> Catch {
    let ready_hi = input.now + input.walk_a_hi_ms.max(0) + input.assistance_lead_ms.max(0);
    let earliest = input.observed_bound.map_or(input.scheduled_departure_ms, |b| b.max(input.scheduled_departure_ms));
    let cutoff = earliest - board_margin_ms(input.profile) - input.clock_uncertainty_ms.max(0);
    Catch { ready_hi, cutoff, slack_ms: cutoff - ready_hi, catchable: ready_hi <= cutoff && !input.closed }
}
