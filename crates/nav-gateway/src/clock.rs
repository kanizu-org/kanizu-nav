//! Wall time behind a trait, so TTL expiry and freshness are testable.

use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Milliseconds since the Unix epoch.
pub type UnixMillis = i64;

pub trait Clock: Send + Sync {
    fn now_ms(&self) -> UnixMillis;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> UnixMillis {
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis() as UnixMillis)
    }
}

/// A clock tests move by hand.
#[derive(Debug)]
pub struct ManualClock(AtomicI64);

impl ManualClock {
    pub fn new(now_ms: UnixMillis) -> Self {
        Self(AtomicI64::new(now_ms))
    }

    pub fn advance_ms(&self, delta_ms: i64) {
        self.0.fetch_add(delta_ms, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now_ms(&self) -> UnixMillis {
        self.0.load(Ordering::SeqCst)
    }
}

/// `YYYY-MM-DDTHH:MM:SS.sssZ` for a Unix-millisecond instant. Milliseconds
/// are kept: two overlays published within one second must still order.
pub fn rfc3339(unix_ms: UnixMillis) -> String {
    let (secs, millis) = (unix_ms.div_euclid(1_000), unix_ms.rem_euclid(1_000));
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil-from-days in the proleptic Gregorian calendar.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z", rem / 3_600, rem % 3_600 / 60, rem % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The gateway writes timestamps; `knz-core` reads them. They must agree.
    #[test]
    fn rfc3339_round_trips_through_the_core_parser() {
        for ms in [0, 951_868_800_000, 1_796_372_171_000, 1_796_372_171_999, 1_893_456_000_001, 4_102_444_799_000, -1] {
            assert_eq!(knz_core::time::parse_rfc3339(&rfc3339(ms)), Some(ms), "{ms}");
        }
        assert_eq!(rfc3339(1_796_372_171_999), "2026-12-04T08:16:11.999Z");
        assert_eq!(rfc3339(1_796_372_171_000), "2026-12-04T08:16:11.000Z");
    }
}
