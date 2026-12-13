//! Every word the trip shows or speaks, in one five-language table.
//!
//! Each row holds one template per locale, in [`LOCALES`] order
//! (`ja`, `en`, `zh-Hant`, `zh-Hans`, `ko`). Templates take up to two
//! arguments, `{0}` and `{1}`, plus optional Korean postposition markers
//! `{0:로}` / `{0:을}` / `{0:이}` (and `{1:...}`) resolved via [`ko_josa`].
//! Adding a language means adding a column to every row and a slot to [`slot`];
//! no call site changes.
//!
//! Banner text is landmark first and never carries metres: the countdown is
//! [`crate::Banner::countdown_m`]. Every banner line fits [`BANNER_CAP`]
//! display units, a wide (CJK, kana, Hangul, full-width) character counting
//! two: at most 14 CJK/Hangul or 28 Latin characters.

use knz_core::package::manifest::Locale;

use crate::types::BannerText;

/// Locales the table carries, in column order (`ja`, `en`, `zh-Hant`, `zh-Hans`, `ko`).
pub const LOCALES: usize = 5;
/// Display units a banner line may use; a wide character counts two.
pub const BANNER_CAP: usize = 28;

/// Korean postposition pair selected by the preceding noun's final sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Josa {
    /// `~(으)로` — `로` with no batchim OR `ㄹ` batchim (the `ㄹ` exception), else `으로`.
    Euro,
    /// `을/를` — `을` with batchim, `를` without.
    Eul,
    /// `이/가` — `이` with batchim, `가` without.
    I,
}

/// Selects the Korean postposition (`로/으로`, `을/를`, `이/가`) for `noun`,
/// handling Hangul jongseong (including the `ㄹ` batchim exception for `~(으)로`),
/// digits (`1`/`7`/`8` end in `ㄹ`), and common ASCII floor/exit codes (`2F`, `ATM`, `Hall`).
pub fn ko_josa(noun: &str, kind: Josa) -> &'static str {
    let (has_batchim, is_rieul) = ko_final_coda(noun);
    match kind {
        Josa::Euro => {
            if has_batchim && !is_rieul {
                "으로"
            } else {
                "로"
            }
        }
        Josa::Eul => {
            if has_batchim {
                "을"
            } else {
                "를"
            }
        }
        Josa::I => {
            if has_batchim {
                "이"
            } else {
                "가"
            }
        }
    }
}

/// `(has_batchim, is_rieul)` for the final spoken sound of `noun`.
fn ko_final_coda(noun: &str) -> (bool, bool) {
    // Strip trailing parenthetical qualifiers like `" (2F)"` / `"（2F）"` so
    // `"서점 (2F)"` decides batchim from `"서점"`, unless the whole noun is parenthetical.
    let mut s = noun.trim_end();
    loop {
        if let Some(inner) = s.strip_suffix(')').or_else(|| s.strip_suffix('）')) {
            if let Some(open) = inner.rfind(['(', '（']) {
                let before = inner[..open].trim_end();
                if !before.is_empty() {
                    s = before;
                    continue;
                }
            }
        }
        break;
    }
    let last = s.chars().rev().find(|c| {
        !c.is_whitespace()
            && !matches!(c, ')' | '）' | ']' | '」' | '』' | '】' | '}' | '.' | ',' | '…' | '·' | '・' | '-' | '~' | '!' | '?' | '/' | '\'' | '"')
    });
    let Some(c) = last else {
        return (false, false);
    };
    let cp = c as u32;
    if (0xAC00..=0xD7A3).contains(&cp) {
        let jong = (cp - 0xAC00) % 28;
        // Jongseong index 8 is single `ㄹ`; compound codas like `ㄺ`(9), `ㄻ`(10) take `으로`.
        return (jong != 0, jong == 8);
    }
    let folded = match c {
        '０'..='９' => char::from_u32('0' as u32 + (cp - '０' as u32)).unwrap_or(c),
        'Ａ'..='Ｚ' => char::from_u32('A' as u32 + (cp - 'Ａ' as u32)).unwrap_or(c),
        'ａ'..='ｚ' => char::from_u32('a' as u32 + (cp - 'ａ' as u32)).unwrap_or(c),
        other => other,
    };
    match folded {
        // Sino-Korean digit readings: 0=영(ㅇ), 1=일(ㄹ), 2=이, 3=삼(ㅁ), 4=사, 5=오, 6=육(ㄱ), 7=칠(ㄹ), 8=팔(ㄹ), 9=구.
        '1' | '7' | '8' => (true, true),
        '0' | '3' | '6' => (true, false),
        '2' | '4' | '5' | '9' => (false, false),
        // Letter/loanword codas: L/R (`엘`/`알`/`홀`), M/N (`엠`/`엔`/`메인`), lowercase `p`/`b`/`g`/`k` (`숍`/`펍`/`파킹`/`북`).
        'l' | 'L' | 'r' | 'R' => (true, true),
        'm' | 'M' | 'n' | 'N' | 'p' | 'b' | 'g' | 'k' => (true, false),
        _ => (false, false),
    }
}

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
    /// `{0}` landmark, `{1}` [`Act`]: prominent landmark directly ahead across a T-junction.
    ActBefore,
    /// `{0}` landmark: mid-leg confirmation along a long straight leg.
    ContinuePast,
    /// `{1}` [`Act`]: a second maneuver close behind the first.
    ThenAct,
    /// `{1}` [`Act`]: the first move out of a lift or off an escalator.
    ExitAct,
    /// `{0}` gate name.
    Gate,
    GateDefault,
    GateEnter,
    GateEnterDefault,
    GateExit,
    GateExitDefault,
    GateTransfer,
    GateTransferDefault,
    IcOnlyGate,
    /// `{0}` [`Side`], `{1}` floor.
    BankEscalatorUp,
    BankEscalatorDown,
    StandLeft,
    StandRight,
    /// `{0}` destination.
    Arrive,
    Start,
    MovingWalkway,
    Ramp,
    NoRoute,
}

const PHRASES: &[[&str; LOCALES]] = &[
    // BlackoutStepThrough
    [
        "位置情報が途切れました。手動案内に切り替えます",
        "Position signal lost. Switching to step-through",
        "定位訊號中斷，已切換為手動指引",
        "定位信号中断，已切换为手动指引",
        "위치 신호가 끊어져 수동 안내로 전환합니다",
    ],
    // LiveResumed
    ["位置情報が復帰しました", "Live positioning resumed", "即時定位已恢復", "实时定位已恢复", "실시간 위치 안내가 재개되었습니다"],
    // OffRouteSpoken
    [
        "ルートから外れました。新しいルートを確認してください",
        "Off route. Review the new route",
        "已偏離路線，請確認新路線",
        "已偏离路线，请确认新路线",
        "경로를 벗어났습니다. 새 경로를 확인해 주세요",
    ],
    // OffRouteBanner
    ["ルートから外れました", "Off route", "已偏離路線", "已偏离路线", "경로 이탈"],
    // OffRouteMinBanner
    ["ルート外・新ルート +{0}分", "Off route · +{0} min", "偏離路線 · +{0} 分鐘", "偏离路线 · +{0} 分钟", "경로 이탈 · +{0}분"],
    // StepFreeBlocked
    [
        "バリアフリールートが通行止めです。駅係員にお尋ねください",
        "Step-free route is blocked. Ask station staff for assistance",
        "無障礙路線受阻，請洽詢站務人員",
        "无障碍路线受阻，请咨询站务人员",
        "무장애 경로가 차단되었습니다. 역무원에게 문의해 주세요",
    ],
    // RouteUpdated
    ["ルートを更新しました", "Route updated", "路線已更新", "路线已更新", "경로가 업데이트되었습니다"],
    // WrongWaySpoken
    ["反対方向です。戻ってください", "Wrong way. Turn around", "方向相反，請折返", "方向相反，请掉头返回", "반대 방향입니다. 되돌아가 주세요"],
    // WrongWayBanner
    ["反対方向です・戻ってください", "Wrong way · turn around", "方向相反 · 請折返", "方向相反 · 请掉头", "반대 방향 · 되돌아가세요"],
    // StayOnElevator
    ["エレベーターに乗ったまま", "Stay on the elevator", "請繼續搭乘電梯", "请继续乘坐电梯", "엘리베이터에 계속 탑승"],
    // WaitingElevator
    ["エレベーター待ち（{0}へ）", "Waiting for elevator to {0}", "等候往 {0} 的電梯", "等候去往 {0} 的电梯", "{0}행 엘리베이터 대기"],
    // Paused
    ["案内を一時停止中", "Navigation paused", "導航已暫停", "导航已暂停", "안내 일시정지"],
    // Ended
    ["案内を終了しました", "Navigation ended", "導航已結束", "导航已结束", "안내 종료"],
    // TurnLeft
    ["左に曲がる", "Turn left", "左轉", "左转", "좌회전"],
    // TurnRight
    ["右に曲がる", "Turn right", "右轉", "右转", "우회전"],
    // SlightLeft
    ["斜め左へ", "Bear left", "靠左前行", "靠左前行", "왼쪽 방향으로"],
    // SlightRight
    ["斜め右へ", "Bear right", "靠右前行", "靠右前行", "오른쪽 방향으로"],
    // UTurn
    ["Uターン", "Make a U-turn", "迴轉", "掉头", "유턴"],
    // Straight
    ["まっすぐ進む", "Continue straight", "直走", "直行", "직진"],
    // ApproachElevator
    ["エレベーターで{0}へ", "Elevator to {0}", "搭電梯至 {0}", "乘电梯到 {0}", "엘리베이터로 {0}{0:로}"],
    // ApproachEscalatorMultiUp
    ["エスカレーター{1}本で{0}へ", "{1} escalators up to {0}", "搭 {1} 段電扶梯上至 {0}", "乘 {1} 段扶梯上至 {0}", "에스컬레이터 {1}대로 {0}{0:로}"],
    // ApproachEscalatorUp
    ["エスカレーターで{0}へ上がる", "Escalator up to {0}", "搭電扶梯上至 {0}", "乘扶梯上至 {0}", "{0}{0:로} 상행 에스컬레이터"],
    // ApproachEscalatorDown
    ["エスカレーターで{0}へ下りる", "Escalator down to {0}", "搭電扶梯下至 {0}", "乘扶梯下至 {0}", "{0}{0:로} 하행 에스컬레이터"],
    // ApproachStairsUp
    ["階段で{0}へ上がる", "Stairs up to {0}", "走樓梯上至 {0}", "走楼梯上至 {0}", "계단으로 {0}{0:로} 올라감"],
    // ApproachStairsDown
    ["階段で{0}へ下りる", "Stairs down to {0}", "走樓梯下至 {0}", "走楼梯下至 {0}", "계단으로 {0}{0:로} 내려감"],
    // ApproachGenericUp
    ["{0}へ上がる", "Go up to {0}", "上至 {0}", "上至 {0}", "{0}{0:로} 올라감"],
    // ApproachGenericDown
    ["{0}へ下りる", "Go down to {0}", "下至 {0}", "下至 {0}", "{0}{0:로} 내려감"],
    // BoardElevator
    ["乗って{0}へ", "Board for {0}", "搭乘至 {0}", "乘坐到 {0}", "탑승하여 {0}{0:로}"],
    // RidingElevator
    ["{0}で降ります", "Get off at {0}", "在 {0} 下梯", "在 {0} 下梯", "{0}에서 하차"],
    // RidingGeneric
    ["{0}へ移動中", "Heading to {0}", "前往 {0}", "前往 {0}", "{0}{0:로} 이동 중"],
    // DoorsBehind
    ["後ろのドアが開きます", "Doors open behind you", "後方車門將開啟", "后方梯门将开启", "뒤쪽 문이 열립니다"],
    // AlightLeft
    ["{0}です・降りて左へ", "{0} · turn left", "{0} · 左轉", "{0} · 左转", "{0} · 내려서 좌회전"],
    // AlightRight
    ["{0}です・降りて右へ", "{0} · turn right", "{0} · 右轉", "{0} · 右转", "{0} · 내려서 우회전"],
    // AlightTurnAround
    ["{0}です・降りて反対へ", "{0} · turn around", "{0} · 迴轉", "{0} · 掉头", "{0} · 내려서 뒤로"],
    // AlightStraight
    ["{0}です・まっすぐ進む", "{0} · continue straight", "{0} · 直走", "{0} · 直行", "{0} · 직진"],
    // AlightPlain
    ["{0}です", "Now on {0}", "已到達 {0}", "已到达 {0}", "{0} 도착"],
    // WrongStop
    ["ここは{0} · {1}まで乗ったまま", "This is {0} · stay on for {1}", "此層為 {0} · 續乘至 {1}", "此层为 {0} · 续乘至 {1}", "여기는 {0} · {1}까지 탑승"],
    // WrongFloor
    ["{0}にいます・ルートは{1}", "On {0} · route is on {1}", "目前在 {0} · 路線在 {1}", "当前在 {0} · 路线在 {1}", "현재 {0} · 경로는 {1}"],
    // ArrivedFallback
    ["目的地に到着", "Arrived", "已抵達目的地", "已到达目的地", "목적지 도착"],
    // ActAt
    ["{0}で{1}", "{1} at {0}", "在{0}{1}", "在{0}{1}", "{0}에서 {1}"],
    // ActAfter
    ["{0}を過ぎて{1}", "{1} after {0}", "過了{0}{1}", "过了{0}{1}", "{0}{0:을} 지나 {1}"],
    // ActBefore
    ["{0}の手前で{1}", "{1} before {0}", "在{0}前{1}", "在{0}前{1}", "{0} 앞에서 {1}"],
    // ContinuePast
    ["{0}を過ぎて直進", "Continue past {0}", "經過{0}直走", "经过{0}直行", "{0}{0:을} 지나 직진"],
    // ThenAct
    ["すぐ{1}", "Then {1}", "接著{1}", "接着{1}", "바로 {1}"],
    // ExitAct
    ["降りて{1}", "{1} as you exit", "離開後{1}", "离开后{1}", "내려서 {1}"],
    // Gate
    ["{0}を通る", "Through {0}", "通過{0}", "通过{0}", "{0}{0:을} 통과"],
    // GateDefault
    ["改札を通る", "Through the ticket gate", "通過驗票閘門", "通过检票闸机", "개찰구 통과"],
    // GateEnter
    ["{0}から入場", "Enter through {0}", "從{0}進站", "从{0}进站", "{0}{0:로} 입장"],
    // GateEnterDefault
    ["改札から入場", "Enter through the gate", "從驗票閘門進站", "从检票闸机进站", "개찰구로 입장"],
    // GateExit
    ["{0}から出場", "Exit through {0}", "從{0}出站", "从{0}出站", "{0}{0:로} 퇴장"],
    // GateExitDefault
    ["改札から出場", "Exit through the gate", "從驗票閘門出站", "从检票闸机出站", "개찰구로 퇴장"],
    // GateTransfer
    ["{0}で乗り換え", "Transfer via {0}", "通過{0}轉乘", "通过{0}换乘", "{0}{0:로} 환승"],
    // GateTransferDefault
    ["乗り換え改札を通る", "Through the transfer gate", "通過轉乘閘門", "通过换乘闸机", "환승 개찰구 통과"],
    // IcOnlyGate
    ["ICカード専用改札です", "IC cards only", "僅限IC卡閘門", "仅限IC卡闸机", "IC카드 전용 개찰구"],
    // BankEscalatorUp
    ["{0}のエスカレーター（上り）", "{0} escalator, up", "{0}電扶梯（上行）", "{0}扶梯（上行）", "{0} 에스컬레이터 (상행)"],
    // BankEscalatorDown
    ["{0}のエスカレーター（下り）", "{0} escalator, down", "{0}電扶梯（下行）", "{0}扶梯（下行）", "{0} 에스컬레이터 (하행)"],
    // StandLeft
    ["左側に立つ", "Stand on the left", "靠左站立", "靠左站立", "왼쪽에 서기"],
    // StandRight
    ["右側に立つ", "Stand on the right", "靠右站立", "靠右站立", "오른쪽에 서기"],
    // Arrive
    ["{0}に到着", "Arrive at {0}", "抵達{0}", "到达{0}", "{0} 도착"],
    // Start
    ["出発", "Start", "出發", "出发", "출발"],
    // MovingWalkway
    ["動く歩道に乗る", "Ride moving walkway", "搭乘電動步道", "乘坐自动步道", "무빙워크 탑승"],
    // Ramp
    ["スロープを進む", "Take the ramp", "走無障礙坡道", "走无障碍坡道", "경사로로 이동"],
    // NoRoute
    [
        "このルートは通行できません。駅係員にお尋ねください",
        "This route is closed. Ask station staff for assistance",
        "此路線無法通行，請洽詢站務人員",
        "此路线无法通行，请咨询站务人员",
        "이 경로는 통행할 수 없습니다. 역무원에게 문의해 주세요",
    ],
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
    ["左へ", "turn left", "左轉", "左转", "좌회전"],
    ["右へ", "turn right", "右轉", "右转", "우회전"],
    ["斜め左へ", "bear left", "靠左", "靠左", "왼쪽 방향"],
    ["斜め右へ", "bear right", "靠右", "靠右", "오른쪽 방향"],
    ["Uターン", "make a U-turn", "迴轉", "掉头", "유턴"],
    ["直進", "go straight", "直走", "直行", "직진"],
];

/// Where an escalator stands in its bank, seen on approach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Side {
    Left = 0,
    Center,
    Right,
}

const SIDES: &[[&str; LOCALES]] =
    &[["左", "Left", "左側", "左侧", "왼쪽"], ["中央", "Center", "中間", "中间", "가운데"], ["右", "Right", "右側", "右侧", "오른쪽"]];

#[inline]
fn slot(locale: Locale) -> usize {
    match locale {
        Locale::Ja => 0,
        Locale::En => 1,
        Locale::ZhHant => 2,
        Locale::ZhHans => 3,
        Locale::Ko => 4,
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
    let mut out = String::with_capacity(tpl.len() + a0.len() + a1.len() + 6);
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
        } else if let Some(tail) = after.strip_prefix("0:로}") {
            out.push_str(ko_josa(a0, Josa::Euro));
            rest = tail;
        } else if let Some(tail) = after.strip_prefix("0:을}") {
            out.push_str(ko_josa(a0, Josa::Eul));
            rest = tail;
        } else if let Some(tail) = after.strip_prefix("0:이}") {
            out.push_str(ko_josa(a0, Josa::I));
            rest = tail;
        } else if let Some(tail) = after.strip_prefix("1:로}") {
            out.push_str(ko_josa(a1, Josa::Euro));
            rest = tail;
        } else if let Some(tail) = after.strip_prefix("1:을}") {
            out.push_str(ko_josa(a1, Josa::Eul));
            rest = tail;
        } else if let Some(tail) = after.strip_prefix("1:이}") {
            out.push_str(ko_josa(a1, Josa::I));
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
    let mut budget = width(name).saturating_sub(over);
    if let Some(code) = code.filter(|c| !c.is_empty() && width(c) <= budget) {
        let candidate = render(phrase, locale, code, a1);
        if width(&candidate.text) <= BANNER_CAP {
            return candidate;
        }
    }
    let short = fit(name, budget);
    let mut out = render(phrase, locale, &short, a1);
    // Truncation can change a Korean final coda (`로` → `으로`, +2 units); tighten once if needed.
    let extra = width(&out.text).saturating_sub(BANNER_CAP);
    if extra > 0 {
        budget = budget.saturating_sub(extra);
        let tighter = fit(name, budget);
        out = render(phrase, locale, &tighter, a1);
    }
    out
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
    fn table_is_complete_and_respects_wording_rules() {
        assert_eq!(PHRASES.len(), Phrase::NoRoute as usize + 1);
        assert_eq!(ACTS.len(), Act::Straight as usize + 1);
        assert_eq!(SIDES.len(), Side::Right as usize + 1);
        for (idx, row) in PHRASES.iter().enumerate() {
            for tpl in row {
                assert!(!tpl.is_empty());
                let lower = tpl.to_lowercase();
                if idx != Phrase::ActBefore as usize {
                    assert!(!lower.contains("before") && !tpl.contains("手前"), "\"before\" is reserved for ActBefore: {tpl}");
                }
                // Metres belong to the countdown.
                assert!(
                    !lower.contains(" m ") && !lower.ends_with(" m") && !tpl.contains("メートル") && !tpl.contains("公尺") && !tpl.contains("미터"),
                    "{tpl}"
                );
            }
        }
        for row in ACTS.iter().chain(SIDES) {
            for tpl in row {
                assert!(!tpl.is_empty());
                let lower = tpl.to_lowercase();
                assert!(!lower.contains("before") && !tpl.contains("手前"), "{tpl}");
                assert!(
                    !lower.contains(" m ") && !lower.ends_with(" m") && !tpl.contains("メートル") && !tpl.contains("公尺") && !tpl.contains("미터"),
                    "{tpl}"
                );
            }
        }
    }

    #[test]
    fn renders_landmark_phrases_in_all_five_locales() {
        let r = |p, l, a: &str, b: &str| render(p, l, a, b);
        assert_eq!(r(Phrase::ActAt, Locale::En, "Cafe Sora", act_word(Act::Left, Locale::En)).text, "Turn left at Cafe Sora");
        assert_eq!(r(Phrase::ActAt, Locale::Ja, "カフェ", act_word(Act::Left, Locale::Ja)).text, "カフェで左へ");
        assert_eq!(r(Phrase::ActAt, Locale::ZhHant, "咖啡館", act_word(Act::Left, Locale::ZhHant)).text, "在咖啡館左轉");
        assert_eq!(r(Phrase::ActAt, Locale::ZhHans, "咖啡馆", act_word(Act::Left, Locale::ZhHans)).text, "在咖啡馆左转");
        assert_eq!(r(Phrase::ActAt, Locale::Ko, "카페", act_word(Act::Left, Locale::Ko)).text, "카페에서 좌회전");

        assert_eq!(r(Phrase::ActAfter, Locale::En, "Main Gate", act_word(Act::Right, Locale::En)).text, "Turn right after Main Gate");
        assert_eq!(r(Phrase::ActAfter, Locale::Ja, "中央改札", act_word(Act::Right, Locale::Ja)).text, "中央改札を過ぎて右へ");
        assert_eq!(r(Phrase::ActAfter, Locale::ZhHant, "中央閘門", act_word(Act::Right, Locale::ZhHant)).text, "過了中央閘門右轉");
        assert_eq!(r(Phrase::ActAfter, Locale::ZhHans, "中央闸机", act_word(Act::Right, Locale::ZhHans)).text, "过了中央闸机右转");
        assert_eq!(r(Phrase::ActAfter, Locale::Ko, "서점", act_word(Act::Right, Locale::Ko)).text, "서점을 지나 우회전");
        assert_eq!(r(Phrase::ActAfter, Locale::Ko, "카페", act_word(Act::Right, Locale::Ko)).text, "카페를 지나 우회전");

        assert_eq!(r(Phrase::ThenAct, Locale::En, "", act_word(Act::BearRight, Locale::En)).text, "Then bear right");
        assert_eq!(r(Phrase::ThenAct, Locale::ZhHant, "", act_word(Act::BearRight, Locale::ZhHant)).text, "接著靠右");
        assert_eq!(r(Phrase::ThenAct, Locale::ZhHans, "", act_word(Act::BearRight, Locale::ZhHans)).text, "接着靠右");
        assert_eq!(r(Phrase::ThenAct, Locale::Ko, "", act_word(Act::BearRight, Locale::Ko)).text, "바로 오른쪽 방향");

        assert_eq!(r(Phrase::ExitAct, Locale::En, "", act_word(Act::UTurn, Locale::En)).text, "Make a U-turn as you exit");
        assert_eq!(r(Phrase::ExitAct, Locale::Ko, "", act_word(Act::UTurn, Locale::Ko)).text, "내려서 유턴");

        assert_eq!(r(Phrase::WrongStop, Locale::En, "1F", "B1").text, "This is 1F · stay on for B1");
        assert_eq!(r(Phrase::WrongStop, Locale::Ja, "1F", "B1").text, "ここは1F · B1まで乗ったまま");
        assert_eq!(r(Phrase::WrongStop, Locale::ZhHant, "1F", "B1").text, "此層為 1F · 續乘至 B1");
        assert_eq!(r(Phrase::WrongStop, Locale::ZhHans, "1F", "B1").text, "此层为 1F · 续乘至 B1");
        assert_eq!(r(Phrase::WrongStop, Locale::Ko, "1F", "B1").text, "여기는 1F · B1까지 탑승");

        assert_eq!(r(Phrase::BankEscalatorUp, Locale::En, side_word(Side::Left, Locale::En), "").text, "Left escalator, up");
        assert_eq!(r(Phrase::BankEscalatorUp, Locale::Ja, side_word(Side::Left, Locale::Ja), "").text, "左のエスカレーター（上り）");
        assert_eq!(r(Phrase::BankEscalatorUp, Locale::ZhHant, side_word(Side::Left, Locale::ZhHant), "").text, "左側電扶梯（上行）");
        assert_eq!(r(Phrase::BankEscalatorUp, Locale::ZhHans, side_word(Side::Left, Locale::ZhHans), "").text, "左侧扶梯（上行）");
        assert_eq!(r(Phrase::BankEscalatorUp, Locale::Ko, side_word(Side::Left, Locale::Ko), "").text, "왼쪽 에스컬레이터 (상행)");
        assert_eq!(r(Phrase::BankEscalatorDown, Locale::En, side_word(Side::Center, Locale::En), "").text, "Center escalator, down");

        for locale in Locale::ALL {
            assert_eq!(r(Phrase::TurnLeft, locale, "", "").lang, locale.tag());
        }
    }

    #[test]
    fn ko_josa_handles_batchim_and_rieul_exception() {
        // No batchim -> 로 / 를 / 가
        assert_eq!(ko_josa("카페", Josa::Euro), "로");
        assert_eq!(ko_josa("카페", Josa::Eul), "를");
        assert_eq!(ko_josa("카페", Josa::I), "가");
        assert_eq!(ko_josa("개찰구", Josa::Euro), "로");
        assert_eq!(ko_josa("개찰구", Josa::Eul), "를");
        assert_eq!(ko_josa("개찰구", Josa::I), "가");

        // Regular batchim (ㄱ, ㄴ, ㅁ, ㅂ, ㅇ) -> 으로 / 을 / 이
        assert_eq!(ko_josa("3층", Josa::Euro), "으로");
        assert_eq!(ko_josa("3층", Josa::Eul), "을");
        assert_eq!(ko_josa("3층", Josa::I), "이");
        assert_eq!(ko_josa("서점", Josa::Euro), "으로");
        assert_eq!(ko_josa("서점", Josa::Eul), "을");
        assert_eq!(ko_josa("서점", Josa::I), "이");
        assert_eq!(ko_josa("역", Josa::Euro), "으로");
        assert_eq!(ko_josa("흙", Josa::Euro), "으로");

        // ㄹ batchim exception: 로 for Euro, but 을 / 이 for Eul / I!
        assert_eq!(ko_josa("화장실", Josa::Euro), "로");
        assert_eq!(ko_josa("화장실", Josa::Eul), "을");
        assert_eq!(ko_josa("화장실", Josa::I), "이");
        assert_eq!(ko_josa("터미널", Josa::Euro), "로");
        assert_eq!(ko_josa("지하철", Josa::Euro), "로");
        assert_eq!(ko_josa("길", Josa::Euro), "로");

        // Digits & floor/exit codes & trailing punctuation
        assert_eq!(ko_josa("B1", Josa::Euro), "로"); // 1 = 일 (ㄹ)
        assert_eq!(ko_josa("B1", Josa::Eul), "을");
        assert_eq!(ko_josa("2F", Josa::Euro), "로"); // F = 에프
        assert_eq!(ko_josa("3", Josa::Euro), "으로"); // 3 = 삼 (ㅁ)
        assert_eq!(ko_josa("7", Josa::Euro), "로"); // 7 = 칠 (ㄹ)
        assert_eq!(ko_josa("8", Josa::Euro), "로"); // 8 = 팔 (ㄹ)
        assert_eq!(ko_josa("0", Josa::Euro), "으로"); // 0 = 영 (ㅇ)
        assert_eq!(ko_josa("ATM", Josa::Euro), "으로"); // M = 엠 (ㅁ)
        assert_eq!(ko_josa("Hall", Josa::Euro), "로"); // L = 엘 (ㄹ)
        assert_eq!(ko_josa("화장실 (2F)", Josa::Euro), "로");
        assert_eq!(ko_josa("화장실 (2F)", Josa::Eul), "을");
        assert_eq!(ko_josa("서점 (2F)", Josa::Euro), "으로");
        assert_eq!(ko_josa("서점（2F）", Josa::Euro), "으로");
        assert_eq!(ko_josa("서점（2F）", Josa::Eul), "을");
        assert_eq!(ko_josa("（서점）", Josa::Euro), "으로");
        assert_eq!(ko_josa("서점）", Josa::Eul), "을");
        assert_eq!(ko_josa("Parking", Josa::Euro), "으로");
        assert_eq!(ko_josa("Parking", Josa::Eul), "을");
        assert_eq!(ko_josa("Book", Josa::Euro), "으로");
        assert_eq!(ko_josa("Book", Josa::I), "이");
        assert_eq!(ko_josa("5G", Josa::Euro), "로");
        assert_eq!(ko_josa("OK", Josa::Euro), "로");
        assert_eq!(ko_josa("서점…", Josa::Eul), "을");

        // Rendered Korean phrases apply josa dynamically
        assert_eq!(render(Phrase::ApproachElevator, Locale::Ko, "3층", "").text, "엘리베이터로 3층으로");
        assert_eq!(render(Phrase::ApproachElevator, Locale::Ko, "B1", "").text, "엘리베이터로 B1로");
        assert_eq!(render(Phrase::ApproachElevator, Locale::Ko, "2F", "").text, "엘리베이터로 2F로");
        assert_eq!(render(Phrase::Gate, Locale::Ko, "중앙 개찰구", "").text, "중앙 개찰구를 통과");
        assert_eq!(render(Phrase::Gate, Locale::Ko, "서쪽 출입문", "").text, "서쪽 출입문을 통과");
        assert_eq!(render(Phrase::GateEnter, Locale::Ko, "중앙 개찰구", "").text, "중앙 개찰구로 입장");
        assert_eq!(render(Phrase::GateEnter, Locale::Ko, "서쪽 출입문", "").text, "서쪽 출입문으로 입장");
        assert_eq!(render(Phrase::GateExit, Locale::Ko, "중앙 개찰구", "").text, "중앙 개찰구로 퇴장");
        assert_eq!(render(Phrase::GateExit, Locale::Ko, "서쪽 출입문", "").text, "서쪽 출입문으로 퇴장");
        assert_eq!(render(Phrase::GateTransfer, Locale::Ko, "환승 개찰구", "").text, "환승 개찰구로 환승");
        assert_eq!(render(Phrase::GateTransfer, Locale::Ko, "남쪽 출입문", "").text, "남쪽 출입문으로 환승");
    }

    #[test]
    fn directional_gate_and_ic_only_phrases_fit_banner_cap_in_all_locales() {
        for phrase in [Phrase::GateDefault, Phrase::GateEnterDefault, Phrase::GateExitDefault, Phrase::GateTransferDefault, Phrase::IcOnlyGate] {
            for locale in Locale::ALL {
                let t = render(phrase, locale, "", "");
                assert!(width(&t.text) <= BANNER_CAP, "{phrase:?} {locale:?}: {:?} ({})", t.text, width(&t.text));
                if locale == Locale::Ja {
                    assert!(t.text.chars().count() <= 14, "{phrase:?} ja over 14 chars: {:?}", t.text);
                }
            }
        }
        assert_eq!(render(Phrase::GateEnter, Locale::Ja, "北改札", "").text, "北改札から入場");
        assert_eq!(render(Phrase::GateEnter, Locale::En, "North Gate", "").text, "Enter through North Gate");
        assert_eq!(render(Phrase::GateEnter, Locale::ZhHant, "北閘門", "").text, "從北閘門進站");
        assert_eq!(render(Phrase::GateEnter, Locale::ZhHans, "北闸机", "").text, "从北闸机进站");
        assert_eq!(render(Phrase::GateExit, Locale::Ja, "南改札", "").text, "南改札から出場");
        assert_eq!(render(Phrase::GateExit, Locale::En, "South Gate", "").text, "Exit through South Gate");
        assert_eq!(render(Phrase::GateExit, Locale::ZhHant, "南閘門", "").text, "從南閘門出站");
        assert_eq!(render(Phrase::GateExit, Locale::ZhHans, "南闸机", "").text, "从南闸机出站");
        assert_eq!(render(Phrase::GateTransfer, Locale::Ja, "連絡改札", "").text, "連絡改札で乗り換え");
        assert_eq!(render(Phrase::GateTransfer, Locale::En, "Link Gate", "").text, "Transfer via Link Gate");
        assert_eq!(render(Phrase::GateTransfer, Locale::ZhHant, "轉乘閘門", "").text, "通過轉乘閘門轉乘");
        assert_eq!(render(Phrase::GateTransfer, Locale::ZhHans, "换乘闸机", "").text, "通过换乘闸机换乘");
        assert_eq!(render(Phrase::IcOnlyGate, Locale::Ja, "", "").text, "ICカード専用改札です");
        assert_eq!(render(Phrase::IcOnlyGate, Locale::En, "", "").text, "IC cards only");
        assert_eq!(render(Phrase::IcOnlyGate, Locale::ZhHant, "", "").text, "僅限IC卡閘門");
        assert_eq!(render(Phrase::IcOnlyGate, Locale::ZhHans, "", "").text, "仅限IC卡闸机");
        assert_eq!(render(Phrase::IcOnlyGate, Locale::Ko, "", "").text, "IC카드 전용 개찰구");
    }

    #[test]
    fn widths_and_cuts_respect_char_boundaries() {
        assert_eq!(width("Turn left"), 9);
        assert_eq!(width("左へ"), 4);
        assert_eq!(width("（2F）"), 6);
        assert_eq!(width("화장실"), 6);
        assert_eq!(fit("abc", 3), "abc");
        assert_eq!(fit("abcdef", 4), "abc…");
        assert_eq!(fit("あいうえお", 6), "あい…");
        assert_eq!(fit("あいうえお", 5), "あい…");
        assert_eq!(fit("Cafe · Sora", 7), "Cafe…");
        assert_eq!(fit("😀😀😀", 4), "😀…");
        assert_eq!(fit("abc", 0), "");
        for budget in 0..20 {
            for text in ["カフェ ミドリ東口店", "Grand Concourse Bakery", "ﾊﾟﾝ工房 こむぎ", "중앙 콘코스 베이커리", "é́é́é́é́"]
            {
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
        let long_ko = "아주긴이름의중앙콘코스베이커리전문매장";
        let t = render_fit(Phrase::ActAfter, Locale::Ko, long_ko, None, act_word(Act::Right, Locale::Ko));
        assert!(width(&t.text) <= BANNER_CAP && t.text.ends_with("지나 우회전"), "{}", t.text);
        let long_zh = "非常長名稱的中央大廳烘焙咖啡專賣店";
        let t = render_fit(Phrase::ActAfter, Locale::ZhHant, long_zh, None, act_word(Act::Left, Locale::ZhHant));
        assert!(width(&t.text) <= BANNER_CAP && t.text.starts_with("過了") && t.text.ends_with("左轉"), "{}", t.text);
    }

    #[test]
    fn fmt_u32_writes_digits() {
        let mut buf = [0u8; 10];
        assert_eq!(fmt_u32(0, &mut buf), "0");
        assert_eq!(fmt_u32(4_294_967_295, &mut buf), "4294967295");
    }
}
