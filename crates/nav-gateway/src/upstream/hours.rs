//! Opening hours, normalised.
//!
//! Upstreams describe a schedule as free-text day labels plus clock strings
//! in whatever shape the operator typed. Clients get days as an enum and
//! times as zero-padded `HH:MM`, with the original bilingual label kept for
//! display.

use serde::{Deserialize, Serialize};

use crate::model::L10n;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Day {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
    Holiday,
}

const WEEK: [Day; 7] = [Day::Mon, Day::Tue, Day::Wed, Day::Thu, Day::Fri, Day::Sat, Day::Sun];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoursWindow {
    /// Empty when the label could not be read; `label` still says what it was.
    pub days: Vec<Day>,
    pub label: L10n,
    /// `HH:MM`, 00:00–23:59.
    pub opens: Option<String>,
    pub closes: Option<String>,
    /// The closing time is on the following calendar day.
    pub closes_next_day: bool,
    pub all_day: bool,
}

/// Builds one window from a day label and an open/close pair, each in
/// Japanese and (optionally) English. `None` when the window is blank.
pub fn window(label: L10n, open: &str, close: &str) -> Option<HoursWindow> {
    let (open, close) = (open.trim(), close.trim());
    if label.ja.is_empty() && label.en.is_empty() && open.is_empty() && close.is_empty() {
        return None;
    }
    let mut days = days_ja(&label.ja);
    if days.is_empty() {
        days = days_en(&label.en);
    }
    let (opens, closes) = (clock_minutes(open), clock_minutes(close));
    let says_all_day = |text: &str| {
        let text = text.to_lowercase();
        text.contains("24時間") || text.contains("24 hours") || text.contains("24h") || text.contains("終日")
    };
    let all_day = says_all_day(open) || says_all_day(&label.ja) || says_all_day(&label.en) || (opens == Some(0) && closes == Some(24 * 60));
    if all_day {
        return Some(HoursWindow { days, label, opens: Some("00:00".into()), closes: Some("00:00".into()), closes_next_day: true, all_day });
    }
    // A close at or before the open, or past 24:00, belongs to the next day.
    let closes_next_day = matches!((opens, closes), (Some(o), Some(c)) if c <= o) || closes.is_some_and(|c| c >= 24 * 60);
    let format = |minutes: u32| format!("{:02}:{:02}", minutes / 60 % 24, minutes % 60);
    Some(HoursWindow { days, label, opens: opens.map(format), closes: closes.map(format), closes_next_day, all_day })
}

/// Minutes after midnight for `7:00`, `07:30`, `0730`, `７：３０`, `7時30分`, `25:00`.
/// Hours run to 29 so that late closings can be written as on the door.
fn clock_minutes(text: &str) -> Option<u32> {
    let ascii: String = text
        .trim()
        .chars()
        .map(|c| match c {
            '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
            '：' | '時' => ':',
            other => other,
        })
        .filter(|c| !matches!(c, '分' | ' '))
        .collect();
    let ascii = ascii.strip_suffix(':').unwrap_or(&ascii);
    let (hours, minutes) = match ascii.split_once(':') {
        Some((h, m)) => (h, m),
        None if ascii.len() == 4 => ascii.split_at(2),
        None => (ascii, "0"),
    };
    let all_digits = |part: &str| !part.is_empty() && part.len() <= 2 && part.bytes().all(|b| b.is_ascii_digit());
    if !all_digits(hours) || !all_digits(minutes) {
        return None;
    }
    let (hours, minutes): (u32, u32) = (hours.parse().ok()?, minutes.parse().ok()?);
    (hours < 30 && minutes < 60).then_some(hours * 60 + minutes)
}

fn finish(mut days: Vec<Day>) -> Vec<Day> {
    days.sort_unstable();
    days.dedup();
    days
}

fn span(from: Day, to: Day) -> Vec<Day> {
    let index = |day: Day| WEEK.iter().position(|d| *d == day).unwrap_or(0);
    let (from, to) = (index(from), index(to));
    // `金〜月` wraps around the weekend.
    (0..7).map(|offset| (from + offset) % 7).take((to + 7 - from) % 7 + 1).map(|i| WEEK[i]).collect()
}

fn days_ja(label: &str) -> Vec<Day> {
    let mut days = Vec::new();
    let mut rest = label.replace("曜日", "").replace('曜', "");
    for (word, adds) in [
        ("年中無休", &[Day::Mon, Day::Tue, Day::Wed, Day::Thu, Day::Fri, Day::Sat, Day::Sun, Day::Holiday][..]),
        ("毎日", &[Day::Mon, Day::Tue, Day::Wed, Day::Thu, Day::Fri, Day::Sat, Day::Sun, Day::Holiday]),
        ("全日", &[Day::Mon, Day::Tue, Day::Wed, Day::Thu, Day::Fri, Day::Sat, Day::Sun, Day::Holiday]),
        ("平日", &[Day::Mon, Day::Tue, Day::Wed, Day::Thu, Day::Fri]),
        ("土休日", &[Day::Sat, Day::Sun, Day::Holiday]),
        ("休日", &[Day::Sun, Day::Holiday]),
        ("祝日", &[Day::Holiday]),
    ] {
        if rest.contains(word) {
            days.extend_from_slice(adds);
            rest = rest.replace(word, " ");
        }
    }
    let day_of = |c: char| match c {
        '月' => Some(Day::Mon),
        '火' => Some(Day::Tue),
        '水' => Some(Day::Wed),
        '木' => Some(Day::Thu),
        '金' => Some(Day::Fri),
        '土' => Some(Day::Sat),
        '日' => Some(Day::Sun),
        '祝' => Some(Day::Holiday),
        _ => None,
    };
    let chars: Vec<char> = rest.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if let Some(day) = day_of(chars[i]) {
            let range_end = (matches!(chars.get(i + 1), Some('〜' | '～' | '~' | '-' | '－' | '–' | 'ー')) && day != Day::Holiday)
                .then(|| chars.get(i + 2).copied().and_then(day_of))
                .flatten()
                .filter(|end| *end != Day::Holiday);
            match range_end {
                Some(end) => {
                    days.extend(span(day, end));
                    i += 2;
                }
                None => days.push(day),
            }
        }
        i += 1;
    }
    finish(days)
}

fn days_en(label: &str) -> Vec<Day> {
    let text = label.to_lowercase();
    let mut days = Vec::new();
    if ["daily", "every day", "everyday", "all week", "7 days"].iter().any(|w| text.contains(w)) {
        days.extend(WEEK);
        days.push(Day::Holiday);
    }
    if text.contains("weekday") {
        days.extend(&WEEK[..5]);
    }
    if text.contains("weekend") {
        days.extend([Day::Sat, Day::Sun]);
    }
    if text.contains("holiday") {
        days.push(Day::Holiday);
    }
    // Day names in order of appearance, with what lies between neighbours.
    let names = [("mon", Day::Mon), ("tue", Day::Tue), ("wed", Day::Wed), ("thu", Day::Thu), ("fri", Day::Fri), ("sat", Day::Sat), ("sun", Day::Sun)];
    let mut found: Vec<(usize, Day)> = names.iter().flat_map(|(name, day)| text.match_indices(name).map(|(at, _)| (at, *day)).collect::<Vec<_>>()).collect();
    found.sort_unstable_by_key(|(at, _)| *at);
    let mut i = 0;
    while i < found.len() {
        let (at, day) = found[i];
        let range_to = found.get(i + 1).filter(|(next, _)| {
            let between = &text[at..*next];
            between.contains('-') || between.contains('–') || between.contains('~') || between.contains(" to ") || between.contains(" through ")
        });
        match range_to {
            Some((_, end)) => {
                days.extend(span(day, *end));
                i += 1;
            }
            None => days.push(day),
        }
        i += 1;
    }
    finish(days)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Day::*;

    fn w(ja: &str, en: &str, open: &str, close: &str) -> HoursWindow {
        window(L10n::new(ja, en), open, close).expect("window")
    }

    #[test]
    fn reads_japanese_day_labels() {
        assert_eq!(days_ja("平日"), [Mon, Tue, Wed, Thu, Fri]);
        assert_eq!(days_ja("土曜"), [Sat]);
        assert_eq!(days_ja("日曜・祝日"), [Sun, Holiday]);
        assert_eq!(days_ja("土日祝"), [Sat, Sun, Holiday]);
        assert_eq!(days_ja("土休日"), [Sat, Sun, Holiday]);
        assert_eq!(days_ja("月〜金"), [Mon, Tue, Wed, Thu, Fri]);
        assert_eq!(days_ja("月曜日～木曜日・土"), [Mon, Tue, Wed, Thu, Sat]);
        assert_eq!(days_ja("金〜月"), [Mon, Fri, Sat, Sun]);
        assert_eq!(days_ja("毎日").len(), 8);
        assert_eq!(days_ja("年中無休").len(), 8);
        assert_eq!(days_ja("不定休"), [], "an unreadable label yields no days rather than a guess");
    }

    #[test]
    fn reads_english_day_labels() {
        assert_eq!(days_en("Weekdays"), [Mon, Tue, Wed, Thu, Fri]);
        assert_eq!(days_en("Sat"), [Sat]);
        assert_eq!(days_en("Sun & Holidays"), [Sun, Holiday]);
        assert_eq!(days_en("Mon-Fri"), [Mon, Tue, Wed, Thu, Fri]);
        assert_eq!(days_en("Monday to Thursday, Saturday"), [Mon, Tue, Wed, Thu, Sat]);
        assert_eq!(days_en("Daily").len(), 8);
        assert_eq!(days_en("Weekends and holidays"), [Sat, Sun, Holiday]);
    }

    #[test]
    fn normalises_clock_strings() {
        for (text, minutes) in
            [("7:00", 420), ("07:30", 450), ("0730", 450), ("７：３０", 450), ("7時30分", 450), ("7時", 420), ("23:59", 1439), ("24:00", 1440), ("25:30", 1530)]
        {
            assert_eq!(clock_minutes(text), Some(minutes), "{text}");
        }
        for bad in ["", "soon", "7:60", "30:00", "12:3:4", "1:234"] {
            assert_eq!(clock_minutes(bad), None, "{bad}");
        }
    }

    #[test]
    fn builds_windows() {
        let weekday = w("平日", "Weekdays", "7:00", "22:00");
        assert_eq!(
            (weekday.opens.as_deref(), weekday.closes.as_deref(), weekday.closes_next_day, weekday.all_day),
            (Some("07:00"), Some("22:00"), false, false)
        );
        assert_eq!(weekday.days, [Mon, Tue, Wed, Thu, Fri]);

        let late = w("金・土", "Fri, Sat", "17:00", "25:30");
        assert_eq!((late.closes.as_deref(), late.closes_next_day), (Some("01:30"), true));
        assert_eq!(late.days, [Fri, Sat]);

        let overnight = w("毎日", "Daily", "22:00", "5:00");
        assert!(overnight.closes_next_day);

        let always = w("毎日", "Daily", "24時間", "");
        assert!(always.all_day && always.closes_next_day);
        assert!(w("毎日", "Daily", "0:00", "24:00").all_day);

        // English fills in when the Japanese label is unreadable.
        assert_eq!(w("", "Sat", "10:00", "18:00").days, [Sat]);
        // Unreadable times keep the window and its label, without inventing hours.
        let vague = w("平日", "Weekdays", "朝", "夜");
        assert_eq!((vague.opens, vague.closes), (None, None));
        assert_eq!(vague.label.ja, "平日");

        assert_eq!(window(L10n::default(), " ", ""), None);
    }
}
