//! RFC 3339 timestamps without a clock.
//!
//! The core never reads wall time (ADR-02: the platform owns I/O, and
//! `SystemTime` panics on `wasm32-unknown-unknown`). Callers pass
//! `now_unix_ms`; this module only parses timestamps found in packages and
//! overlays.

/// Milliseconds since the Unix epoch.
pub type UnixMillis = i64;

/// Parses `YYYY-MM-DDTHH:MM:SS[.fff](Z|±HH:MM)`.
pub fn parse_rfc3339(s: &str) -> Option<UnixMillis> {
    let b = s.as_bytes();
    if b.len() < 20 {
        return None;
    }
    let num = |range: std::ops::Range<usize>| -> Option<i64> {
        let part = b.get(range)?;
        if part.is_empty() || !part.iter().all(u8::is_ascii_digit) {
            return None;
        }
        Some(part.iter().fold(0i64, |acc, d| acc * 10 + i64::from(d - b'0')))
    };
    let (year, month, day) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (hour, minute, second) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }

    let mut i = 19;
    let mut millis = 0i64;
    if b.get(i) == Some(&b'.') {
        i += 1;
        let start = i;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            // Only the first three fractional digits contribute.
            if i - start < 3 {
                millis += i64::from(b[i] - b'0') * [100, 10, 1][i - start];
            }
            i += 1;
        }
        if i == start {
            return None;
        }
    }

    let offset_min = match *b.get(i)? {
        b'Z' | b'z' if i + 1 == b.len() => 0,
        sign @ (b'+' | b'-') if i + 6 == b.len() && b[i + 3] == b':' => {
            let (h, m) = (num(i + 1..i + 3)?, num(i + 4..i + 6)?);
            if h > 23 || m > 59 {
                return None;
            }
            (h * 60 + m) * if sign == b'-' { -1 } else { 1 }
        }
        _ => return None,
    };

    let days = days_from_civil(year, month, day);
    let secs = days * 86_400 + hour * 3_600 + minute * 60 + second - offset_min * 60;
    Some(secs * 1_000 + millis)
}

/// Days since 1970-01-01 in the proleptic Gregorian calendar.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_utc_and_offsets() {
        assert_eq!(parse_rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_rfc3339("2000-03-01T00:00:00Z"), Some(951_868_800_000));
        assert_eq!(parse_rfc3339("2026-12-04T08:16:11Z"), Some(1_796_372_171_000));
        // Same instant expressed in JST.
        assert_eq!(parse_rfc3339("2026-12-04T17:16:11+09:00"), Some(1_796_372_171_000));
        assert_eq!(parse_rfc3339("2026-12-04T08:16:11.250Z"), Some(1_796_372_171_250));
        assert_eq!(parse_rfc3339("2026-12-04T08:16:11.5Z"), Some(1_796_372_171_500));
    }

    #[test]
    fn rejects_garbage() {
        for bad in ["", "2026-12-04", "2026-12-04T08:16:11", "2026-13-04T08:16:11Z", "2026-12-04T08:16:11+0900", "not-a-date-at-all-ok"] {
            assert_eq!(parse_rfc3339(bad), None, "{bad}");
        }
    }
}
