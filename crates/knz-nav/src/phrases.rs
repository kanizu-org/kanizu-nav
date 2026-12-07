//! Every word the trip shows or speaks, in one table.
//!
//! Each row holds one template per locale, in [`LOCALES`] order. Templates
//! take up to two arguments, `{0}` and `{1}`. Adding a language means adding
//! a column to every row and a slot to [`slot`]; no call site changes.
//!
//! Banner text is landmark first and never carries metres: the countdown is
//! [`crate::Banner::countdown_m`]. Every banner line fits [`BANNER_CAP`]
//! display units, a wide (CJK, kana, full-width) character counting two: at
//! most 14 Japanese or 28 Latin characters.

use knz_core::package::manifest::Locale;

use crate::types::BannerText;

/// Locales the table carries, in column order.
pub const LOCALES: usize = 2;
/// Display units a banner line may use; a wide character counts two.
pub const BANNER_CAP: usize = 28;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Phrase {
    BlackoutStepThrough = 0,
    LiveResumed,
    OffRouteSpoken,
    OffRouteBanner,
    OffRouteMinBanner,
    StepFreeBlocked,
    RouteUpdated,
    WrongWaySpoken,
    WrongWayBanner,
    StayOnElevator,
    WaitingElevator,
    Paused,
    Ended,
    TurnLeft,
    TurnRight,
    SlightLeft,
    SlightRight,
    UTurn,
    Straight,
    ApproachElevator,
    ApproachEscalatorMultiUp,
    ApproachEscalatorUp,
    ApproachEscalatorDown,
    ApproachStairsUp,
    ApproachStairsDown,
    ApproachGenericUp,
    ApproachGenericDown,
    BoardElevator,
    RidingElevator,
    RidingGeneric,
    DoorsBehind,
    AlightLeft,
    AlightRight,
    AlightTurnAround,
    AlightStraight,
    AlightPlain,
    WrongStop,
    WrongFloor,
    ArrivedFallback,
    /// `{0}` landmark, `{1}` [`Act`]: the landmark stands at the turn.
    ActAt,
    /// `{0}` landmark, `{1}` [`Act`]: pass the landmark, then turn.
    ActAfter,
    /// `{1}` [`Act`]: a second maneuver close behind the first.
    ThenAct,
    /// `{1}` [`Act`]: the first move out of a lift or off an escalator.
    ExitAct,
    /// `{0}` gate name.
    Gate,
    GateDefault,
    /// `{0}` [`Side`], `{1}` floor.
    BankEscalatorUp,
    BankEscalatorDown,
    StandLeft,
    StandRight,
    /// `{0}` destination.
    Arrive,
}

const PHRASES: &[[&str; LOCALES]] = &[
    ["位置情報が途切れました。手動案内に切り替えます", "Position signal lost. Switching to step-through"],
    ["位置情報が復帰しました", "Live positioning resumed"],
    ["ルートから外れました。新しいルートを確認してください", "Off route. Review the new route"],
    ["ルートから外れました", "Off route"],
    ["ルート外・新ルート +{0}分", "Off route · +{0} min"],
    ["バリアフリールートが通行止めです。駅係員にお尋ねください", "Step-free route is blocked. Ask station staff for assistance"],
    ["ルートを更新しました", "Route updated"],
    ["反対方向です。戻ってください", "Wrong way. Turn around"],
    ["反対方向です・戻ってください", "Wrong way · turn around"],
    ["エレベーターに乗ったまま", "Stay on the elevator"],
    ["エレベーター待ち（{0}へ）", "Waiting for elevator to {0}"],
    ["案内を一時停止中", "Navigation paused"],
    ["案内を終了しました", "Navigation ended"],
    ["左に曲がる", "Turn left"],
    ["右に曲がる", "Turn right"],
    ["斜め左へ", "Bear left"],
    ["斜め右へ", "Bear right"],
    ["Uターン", "Make a U-turn"],
    ["まっすぐ進む", "Continue straight"],
    ["エレベーターで{0}へ", "Elevator to {0}"],
    ["エスカレーター{1}本で{0}へ", "{1} escalators up to {0}"],
    ["エスカレーターで{0}へ上がる", "Escalator up to {0}"],
    ["エスカレーターで{0}へ下りる", "Escalator down to {0}"],
    ["階段で{0}へ上がる", "Stairs up to {0}"],
    ["階段で{0}へ下りる", "Stairs down to {0}"],
    ["{0}へ上がる", "Go up to {0}"],
    ["{0}へ下りる", "Go down to {0}"],
    ["乗って{0}へ", "Board for {0}"],
    ["{0}で降ります", "Get off at {0}"],
    ["{0}へ移動中", "Heading to {0}"],
    ["後ろのドアが開きます", "Doors open behind you"],
    ["{0}です・降りて左へ", "{0} · turn left"],
    ["{0}です・降りて右へ", "{0} · turn right"],
    ["{0}です・降りて反対へ", "{0} · turn around"],
    ["{0}です・まっすぐ進む", "{0} · continue straight"],
    ["{0}です", "Now on {0}"],
    ["ここは{0} · {1}まで乗ったまま", "This is {0} · stay on for {1}"],
    ["{0}にいます・ルートは{1}", "On {0} · route is on {1}"],
    ["目的地に到着", "Arrived"],
    ["{0}で{1}", "{1} at {0}"],
    ["{0}を過ぎて{1}", "{1} after {0}"],
    ["すぐ{1}", "Then {1}"],
    ["降りて{1}", "{1} as you exit"],
    ["{0}を通る", "Through {0}"],
    ["改札を通る", "Through the ticket gate"],
    ["{0}のエスカレーター（上り）", "{0} escalator, up"],
    ["{0}のエスカレーター（下り）", "{0} escalator, down"],
    ["左側に立つ", "Stand on the left"],
    ["右側に立つ", "Stand on the right"],
    ["{0}に到着", "Arrive at {0}"],
];

/// The verb of a maneuver, slotted into [`Phrase::ActAt`] and friends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Act {
    Left = 0,
    Right,
    BearLeft,
    BearRight,
    UTurn,
    Straight,
}

const ACTS: &[[&str; LOCALES]] = &[
    ["左へ", "turn left"],
    ["右へ", "turn right"],
    ["斜め左へ", "bear left"],
    ["斜め右へ", "bear right"],
    ["Uターン", "make a U-turn"],
    ["直進", "go straight"],
];

/// Where an escalator stands in its bank, seen on approach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Side {
    Left = 0,
    Center,
    Right,
}

const SIDES: &[[&str; LOCALES]] = &[["左", "Left"], ["中央", "Center"], ["右", "Right"]];

#[inline]
fn slot(locale: Locale) -> usize {
    match locale {
        Locale::Ja => 0,
        Locale::En => 1,
    }
}

pub fn act_word(act: Act, locale: Locale) -> &'static str {
    ACTS[act as usize][slot(locale)]
}

pub fn side_word(side: Side, locale: Locale) -> &'static str {
    SIDES[side as usize][slot(locale)]
}

/// Fills `phrase` for `locale`. A sentence that starts lower-case (an
/// [`Act`] in first position) is capitalised.
#[inline(never)]
pub fn render(phrase: Phrase, locale: Locale, a0: &str, a1: &str) -> BannerText {
    let tpl = PHRASES[phrase as usize][slot(locale)];
    let mut out = String::with_capacity(tpl.len() + a0.len() + a1.len());
    let mut rest = tpl;
    while let Some(pos) = rest.find('{') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        if let Some(tail) = after.strip_prefix("0}") {
            out.push_str(a0);
            rest = tail;
        } else if let Some(tail) = after.strip_prefix("1}") {
            out.push_str(a1);
            rest = tail;
        } else {
            out.push('{');
            rest = after;
        }
    }
    out.push_str(rest);
    if out.as_bytes().first().is_some_and(u8::is_ascii_lowercase) {
        out[..1].make_ascii_uppercase();
    }
    BannerText::owned(out, locale)
}

/// Like [`render`], shortening `name` (argument `{0}`) just enough for the
/// line to fit [`BANNER_CAP`]. A short sign code stands in for a long name.
#[inline(never)]
pub fn render_fit(phrase: Phrase, locale: Locale, name: &str, code: Option<&str>, a1: &str) -> BannerText {
    let text = render(phrase, locale, name, a1);
    let over = width(&text.text).saturating_sub(BANNER_CAP);
    if over == 0 {
        return text;
    }
    let budget = width(name).saturating_sub(over);
    let short = match code {
        Some(code) if width(code) <= budget && !code.is_empty() => code.to_owned(),
        _ => fit(name, budget),
    };
    render(phrase, locale, &short, a1)
}

/// Display width: two units for wide characters, one for the rest.
pub fn width(text: &str) -> usize {
    text.chars().map(char_width).sum()
}

#[inline]
fn char_width(c: char) -> usize {
    // East Asian Wide and Fullwidth blocks: Hangul, CJK, kana, full-width
    // forms and emoji. Half-width katakana stays narrow.
    match c as u32 {
        0x1100..=0x115F
        | 0x2E80..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE4F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1FAFF
        | 0x20000..=0x3FFFD => 2,
        _ => 1,
    }
}

/// `text` cut on a character boundary to at most `budget` display units,
/// with `…` marking the cut.
#[inline(never)]
pub fn fit(text: &str, budget: usize) -> String {
    if width(text) <= budget {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in text.chars() {
        let w = char_width(c);
        // Leave one unit for the ellipsis.
        if used + w + 1 > budget {
            break;
        }
        out.push(c);
        used += w;
    }
    let kept = out.trim_end_matches([' ', '・', '·', '-', ',']).len();
    out.truncate(kept);
    if budget > 0 {
        out.push('…');
    }
    out
}

/// Caps a banner line in place.
pub fn cap(text: &mut BannerText) {
    if width(&text.text) > BANNER_CAP {
        text.text = fit(&text.text, BANNER_CAP);
    }
}

#[inline(never)]
pub fn fmt_u32(mut val: u32, buf: &mut [u8; 10]) -> &str {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (val % 10) as u8;
        val /= 10;
        if val == 0 {
            break;
        }
    }
    std::str::from_utf8(&buf[i..]).unwrap_or("0")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_complete_and_never_says_before() {
        assert_eq!(PHRASES.len(), Phrase::Arrive as usize + 1);
        assert_eq!(ACTS.len(), Act::Straight as usize + 1);
        for row in PHRASES.iter().chain(ACTS).chain(SIDES) {
            for tpl in row {
                assert!(!tpl.is_empty());
                let lower = tpl.to_lowercase();
                assert!(!lower.contains("before") && !tpl.contains("手前"), "\"before\" phrasing is banned: {tpl}");
                // Metres belong to the countdown.
                assert!(!lower.contains(" m ") && !lower.ends_with(" m") && !tpl.contains("メートル"), "{tpl}");
            }
        }
    }

    #[test]
    fn renders_landmark_phrases_in_both_locales() {
        let r = |p, l, a: &str, b: &str| render(p, l, a, b).text;
        assert_eq!(r(Phrase::ActAt, Locale::En, "Cafe Sora", act_word(Act::Left, Locale::En)), "Turn left at Cafe Sora");
        assert_eq!(r(Phrase::ActAt, Locale::Ja, "カフェ", act_word(Act::Left, Locale::Ja)), "カフェで左へ");
        assert_eq!(r(Phrase::ActAfter, Locale::En, "Main Gate", act_word(Act::Right, Locale::En)), "Turn right after Main Gate");
        assert_eq!(r(Phrase::ActAfter, Locale::Ja, "中央改札", act_word(Act::Right, Locale::Ja)), "中央改札を過ぎて右へ");
        assert_eq!(r(Phrase::ThenAct, Locale::En, "", act_word(Act::BearRight, Locale::En)), "Then bear right");
        assert_eq!(r(Phrase::ExitAct, Locale::En, "", act_word(Act::UTurn, Locale::En)), "Make a U-turn as you exit");
        assert_eq!(r(Phrase::WrongStop, Locale::En, "1F", "B1"), "This is 1F · stay on for B1");
        assert_eq!(r(Phrase::WrongStop, Locale::Ja, "1F", "B1"), "ここは1F · B1まで乗ったまま");
        assert_eq!(r(Phrase::BankEscalatorUp, Locale::En, side_word(Side::Left, Locale::En), ""), "Left escalator, up");
        assert_eq!(r(Phrase::BankEscalatorUp, Locale::Ja, side_word(Side::Left, Locale::Ja), ""), "左のエスカレーター（上り）");
        assert_eq!(r(Phrase::BankEscalatorDown, Locale::En, side_word(Side::Center, Locale::En), ""), "Center escalator, down");
    }

    #[test]
    fn widths_and_cuts_respect_char_boundaries() {
        assert_eq!(width("Turn left"), 9);
        assert_eq!(width("左へ"), 4);
        assert_eq!(width("（2F）"), 6);
        assert_eq!(fit("abc", 3), "abc");
        assert_eq!(fit("abcdef", 4), "abc…");
        assert_eq!(fit("あいうえお", 6), "あい…");
        assert_eq!(fit("あいうえお", 5), "あい…");
        assert_eq!(fit("Cafe · Sora", 7), "Cafe…");
        assert_eq!(fit("😀😀😀", 4), "😀…");
        assert_eq!(fit("abc", 0), "");
        for budget in 0..20 {
            for text in ["カフェ ミドリ東口店", "Grand Concourse Bakery", "ﾊﾟﾝ工房 こむぎ", "é́é́é́é́"] {
                assert!(width(&fit(text, budget)) <= budget, "{text} @ {budget}");
            }
        }
    }

    #[test]
    fn render_fit_caps_long_names_and_prefers_short_codes() {
        let long_en = "The Extraordinarily Long Concourse Bakery";
        let t = render_fit(Phrase::ActAt, Locale::En, long_en, None, act_word(Act::Left, Locale::En));
        assert!(width(&t.text) <= BANNER_CAP && t.text.starts_with("Turn left at The") && t.text.ends_with('…'), "{}", t.text);
        let t = render_fit(Phrase::ActAt, Locale::En, long_en, Some("B7"), act_word(Act::Left, Locale::En));
        assert_eq!(t.text, "Turn left at B7");
        let long_ja = "とても長い名前のベーカリー東口コンコース店";
        let t = render_fit(Phrase::ActAfter, Locale::Ja, long_ja, None, act_word(Act::Right, Locale::Ja));
        assert!(t.text.chars().count() <= 14 && t.text.ends_with("を過ぎて右へ"), "{}", t.text);
        let t = render_fit(Phrase::ActAt, Locale::Ja, "売店", Some("K1"), act_word(Act::Left, Locale::Ja));
        assert_eq!(t.text, "売店で左へ", "a name that fits keeps its name");
    }

    #[test]
    fn fmt_u32_writes_digits() {
        let mut buf = [0u8; 10];
        assert_eq!(fmt_u32(0, &mut buf), "0");
        assert_eq!(fmt_u32(4_294_967_295, &mut buf), "4294967295");
    }
}
