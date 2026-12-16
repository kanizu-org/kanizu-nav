//! Floor-local wayfinding geometry for boarding points. Package coordinates, never
//! label offsets or nearby graph nodes, locate the signs. Routes and picking stay
//! with the existing POIs. Authored artwork in a floor GLB replaces the sign and bay
//! of each stop it lists, on a mesh node or on any group node above it in the scene.

mod bays;
mod symbol;

use knz_core::package::l10n::{CompactL10n, Lang};
use knz_core::package::levels::{GroupIdx, LevelIdx};
use knz_core::package::LoadedPackage;
use knz_core::search::category::PoiCategory;

use crate::glb::MeshPart;
use crate::math::Vec3;
use crate::mesh::{MeshChunk, TriSoup};

struct Stop {
    /// Every level a POI at this post is on: a post on a building boundary can
    /// be listed under each building's level.
    levels: Vec<LevelIdx>,
    base: Vec3,
    code: String,
    /// The floor GLB already draws this stop. It still competes for bays.
    authored: bool,
}

/// POI ids of the stops a decoded floor's own artwork draws.
pub(super) fn authored(parts: &[MeshPart]) -> Vec<String> {
    parts.iter().flat_map(|p| p.tag.bus_stops.iter().cloned()).collect()
}

/// Normalize full-width Latin letters, digits and punctuation on station signs.
fn normalize(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '！'..='～' => char::from_u32(c as u32 - 0xfee0).unwrap(),
            '　' => ' ',
            _ => c,
        })
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

fn valid_code(s: &str) -> bool {
    (1..=4).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric())
}

/// A bay number names a boarding point: a short code with at least one digit.
fn bay_number(s: &str) -> bool {
    valid_code(s) && s.bytes().any(|c| c.is_ascii_digit())
}

/// The number a name gives its own boarding point.
#[derive(Debug, Clone, PartialEq)]
enum Code {
    Unnumbered,
    Number(String),
    /// Several numbers, or a number that may belong to something else. Print none.
    Withheld,
}

impl Code {
    fn and(self, other: Code) -> Code {
        match (self, other) {
            (Code::Unnumbered, c) | (c, Code::Unnumbered) => c,
            (Code::Number(a), Code::Number(b)) if a == b => Code::Number(a),
            _ => Code::Withheld,
        }
    }
}

/// What one language's name says the POI is.
#[derive(Debug, Clone, PartialEq)]
enum Label {
    /// No boarding noun.
    Silent,
    /// The POI is a boarding point.
    Stop(Code),
    /// A boarding noun describes another facility: a waiting room by the stop, a café.
    Other,
}

/// Characters that join several numbers: `4・5`, `4、5`, `4~5`.
fn joins_numbers(c: char) -> bool {
    matches!(c, '・' | '･' | '、' | ',' | '/' | '-' | '~' | '〜' | '&' | '+' | 'と' | '及')
}

fn parenthesis(name: &str) -> Option<(&str, &str)> {
    name.strip_suffix(')')?.rsplit_once('(')
}

/// Peel trailing parenthesized qualifiers ("3番のりば(空港行)(北口)", "Bus stop 4 (North Exit) (Pick-up)"),
/// while preserving "シャトルバス(3番のりば)" where the parenthesis completes the stop head.
fn peel_parentheses(mut name: &str, is_stop: impl Fn(&str) -> bool) -> (String, Vec<&str>) {
    let mut inners = Vec::new();
    while let Some((head, inner)) = parenthesis(name) {
        let head = head.trim_end();
        inners.push(inner);
        if is_stop(head) {
            return (head.to_owned(), inners);
        }
        if parenthesis(head).is_some() {
            name = head;
            continue;
        }
        if head.ends_with("バス") || head.ends_with("BUS") {
            // "シャトルバス(3番のりば)": the parenthesis completes the label.
            inners.pop();
            return (format!("{head} {inner}"), inners);
        }
        return (head.to_owned(), inners);
    }
    (name.to_owned(), inners)
}

const JA_BOARDING: [&str; 6] = ["のりば", "乗り場", "乗場", "乗降場", "停留所", "バス停"];

/// Head nouns of facilities found at or beside a stop. Both languages put the head last.
const JA_FACILITY: [&str; 14] =
    ["待合室", "待合所", "待合スペース", "待合い室", "案内所", "券売機", "切符売場", "売店", "トイレ", "化粧室", "ロッカー", "窓口", "事務所", "カフェ"];
const EN_FACILITY: [&str; 33] = [
    "ROOM",
    "ROOMS",
    "AREA",
    "SPACE",
    "LOUNGE",
    "OFFICE",
    "COUNTER",
    "DESK",
    "MACHINE",
    "MACHINES",
    "KIOSK",
    "SHOP",
    "STORE",
    "CAFE",
    "RESTAURANT",
    "TOILET",
    "TOILETS",
    "RESTROOM",
    "RESTROOMS",
    "WC",
    "LAVATORY",
    "INFORMATION",
    "LOCKER",
    "LOCKERS",
    "BOOTH",
    "SHELTER",
    "ELEVATOR",
    "LIFT",
    "ESCALATOR",
    "STAIRS",
    "ATM",
    "PARKING",
    "TIMETABLE",
];

/// The name ends with a facility noun, ignoring trailing parentheticals, numbers,
/// or a whitespace-separated cardinal qualifier: "待合室B2", "待合室(北)", "待合室 北".
fn japanese_facility(mut name: &str) -> bool {
    loop {
        let trimmed = name.trim_end();
        if let Some((head, _)) = parenthesis(trimmed) {
            name = head;
            continue;
        }
        let stripped = trimmed.trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c.is_whitespace());
        if stripped.len() < trimmed.len() {
            name = stripped;
            continue;
        }
        if let Some(rest) = ["北", "南", "東", "西", "中央"].iter().find_map(|d| trimmed.strip_suffix(d)).filter(|r| r.ends_with(char::is_whitespace)) {
            name = rest;
            continue;
        }
        name = trimmed;
        break;
    }
    JA_FACILITY.iter().any(|f| name.ends_with(f))
}

/// True when any word in `words` (already cut before any destination preposition) names
/// a station facility. `BOARDING AREA` stays a boarding noun, `EXIT A3` stays a code qualifier,
/// and `ENTRANCE` / bare `EXIT` veto only when attached to a stop noun ("Bus stop entrance", not
/// a `bus_stop` POI located at "Southwest Entrance").
fn english_facility(words: &[&str], after_stop: bool) -> bool {
    words.iter().enumerate().any(|(i, &w)| {
        if w == "AREA" {
            return i == 0 || words[i - 1] != "BOARDING";
        }
        if matches!(w, "CENTER" | "CENTRE") {
            return i > 0 && matches!(words[i - 1], "INFORMATION" | "SERVICE" | "TICKET" | "CUSTOMER" | "VISITOR" | "HELP" | "SUPPORT");
        }
        if after_stop && (w == "ENTRANCE" || (w == "EXIT" && words.get(i + 1).is_none_or(|next| !bay_number(next)))) {
            return true;
        }
        EN_FACILITY.contains(&w.replace('é', "E").as_str())
    })
}

#[derive(Clone, Copy)]
enum FacilityScope {
    /// Standalone head when no boarding noun is present ("Waiting room", "Southwest Entrance").
    Head,
    /// Text directly following a stop noun or colon ("Bus stop entrance", "Bus stop 4: Waiting room").
    AfterStop,
    /// Parenthesized or prepositional location qualifier ("Bus stop 4 (North Exit)", "Bus stop 4 at East Entrance").
    Qualifier,
}

/// True when a parenthesized or prepositional stop qualifier names a facility or bare entrance/exit.
fn english_qualifier_facility(words: &[&str]) -> bool {
    let inner = words.first().filter(|w| EN_LOCATION.contains(w)).map_or(words, |_| &words[1..]);
    matches!(inner, ["ENTRANCE" | "EXIT"]) || english_facility(inner, false)
}

/// True when words attached after a stop name a facility rather than a named location.
/// Prepositional location qualifiers ("at North Exit", "by East Entrance") allow a named
/// exit/entrance, while bare "entrance"/"exit" and station facilities still veto.
fn english_after_stop_facility(words: &[&str]) -> bool {
    let loc = words.iter().position(|w| EN_LOCATION.contains(w)).unwrap_or(words.len());
    if english_facility(&words[..loc], true) {
        return true;
    }
    loc < words.len() && english_qualifier_facility(&words[loc + 1..])
}

/// The facility a text names before any destination: "waiting room (North)", not "for Airport Lounge".
fn english_facility_text(text: &str, scope: FacilityScope) -> bool {
    let words: Vec<_> = english_words(text).take_while(|w| !EN_DESTINATION.contains(w)).collect();
    match scope {
        FacilityScope::Head => english_facility(&words, false),
        FacilityScope::AfterStop => english_after_stop_facility(&words),
        FacilityScope::Qualifier => english_qualifier_facility(&words),
    }
}

fn english_words(text: &str) -> impl DoubleEndedIterator<Item = &str> {
    text.split(|c: char| c.is_ascii() && !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty())
}

const JA_PROHIBIT: [&str; 7] = ["不可", "禁止", "できません", "出来ません", "お断り", "になれません", "いただけません"];

/// Explicit Japanese alighting-only restriction or boarding prohibition
/// ("降車専用", "下車のみ", "乗車不可", "乗車は不可", "乗車はできません", "ご乗車いただけません"),
/// sparing combined boarding-and-alighting stops ("乗車・降車場", "乗降可") and drop-off bans ("降車不可").
fn japanese_alighting_only(name: &str) -> bool {
    let suffix_after = |stem: &str, at: usize| {
        let rest = name[at + stem.len()..].trim_start();
        rest.strip_prefix(['は', 'の', 'が']).map_or(rest, str::trim_start)
    };
    let has_suffix = |stem: &str, suffixes: &[&str]| {
        name.match_indices(stem).any(|(at, _)| {
            let rest = suffix_after(stem, at);
            suffixes.iter().any(|s| rest.starts_with(s))
        })
    };
    if ["降車", "下車", "到着"].iter().any(|stem| has_suffix(stem, &["専用", "のみ", "限定"])) || has_suffix("乗車", &JA_PROHIBIT) {
        return true;
    }
    if name.contains("乗車") || name.contains("乗降") {
        return false;
    }
    ["降車", "下車"].iter().any(|stem| name.match_indices(stem).any(|(at, _)| !JA_PROHIBIT.iter().any(|s| suffix_after(stem, at).starts_with(s))))
}

fn boarding_span(words: &[&str], i: usize, allow_departures: bool) -> Option<usize> {
    match words[i] {
        "PICKUP" | "EMBARK" | "EMBARKING" | "EMBARKATION" => Some(1),
        "DEPARTURE" | "DEPARTURES" if allow_departures => Some(1),
        "PICK" if words.get(i + 1) == Some(&"UP") => Some(2),
        "BOARDING" if !matches!(words.get(i + 1), Some(&("AREA" | "PASS" | "PASSES" | "GATE" | "GATES" | "TICKET" | "TICKETS"))) => Some(1),
        _ => None,
    }
}

fn alighting_span(words: &[&str], i: usize) -> Option<usize> {
    match words[i] {
        "DROPOFF" | "ALIGHT" | "ALIGHTING" | "DISEMBARK" | "DISEMBARKING" | "DISEMBARKATION" => Some(1),
        "DROP" if words.get(i + 1) == Some(&"OFF") => Some(2),
        "EXIT" | "ARRIVAL" | "ARRIVALS" if words.get(i + 1) == Some(&"ONLY") => Some(2),
        _ => None,
    }
}

fn action_span(words: &[&str], i: usize) -> Option<usize> {
    boarding_span(words, i, true).or_else(|| alighting_span(words, i))
}

fn prev_action_start(words: &[&str], end: usize) -> Option<usize> {
    if end >= 2 && action_span(words, end - 2) == Some(2) {
        Some(end - 2)
    } else if end >= 1 && action_span(words, end - 1) == Some(1) {
        Some(end - 1)
    } else {
        None
    }
}

fn is_prefix_negated(words: &[&str], mut i: usize) -> bool {
    // Allow coordinated negated subjects within the same clause: "no boarding or pick-up", "no drop-off or pick-up".
    if i >= 2 && matches!(words[i - 1], "OR" | "AND") {
        if let Some(prev_start) = prev_action_start(words, i - 1) {
            i = prev_start;
        }
    }
    if i >= 1 && words[i - 1] == "TO" {
        i -= 1;
    }
    while i >= 1 && matches!(words[i - 1], "PASSENGER" | "PASSENGERS" | "BUS" | "ANY") {
        i -= 1;
    }
    if i >= 1 && words[i - 1] == "FOR" {
        i -= 1;
    }
    i >= 1 && matches!(words[i - 1], "NO" | "NOT" | "WITHOUT" | "NON")
}

fn is_suffix_prohibited(words: &[&str], end: usize) -> bool {
    let mut j = end;
    // Allow coordinated subjects sharing a trailing prohibition: "boarding and alighting are prohibited".
    if matches!(words.get(j), Some(&("OR" | "AND"))) {
        if let Some(n) = (j + 1 < words.len()).then(|| action_span(words, j + 1)).flatten() {
            j += 1 + n;
        }
    }
    if words.get(j) == Some(&"HERE") {
        j += 1;
    }
    // Skip an optional linking verb or modal ("boarding is not allowed", "pick-up is no longer permitted").
    match words.get(j).copied() {
        Some("CANNOT" | "CANT") => return true,
        Some("ISN" | "AREN" | "DOESN" | "DON" | "WON") if words.get(j + 1) == Some(&"T") => return true,
        Some("IS" | "ARE" | "BE" | "CAN" | "MAY" | "MUST" | "WILL" | "DOES" | "DO") => {
            j += 1;
            if words.get(j) == Some(&"T") {
                return true;
            }
        }
        _ => {}
    }
    if matches!(words.get(j), Some(&("STRICTLY" | "CURRENTLY" | "TEMPORARILY" | "HERE" | "ALSO"))) {
        j += 1;
    }
    if words.get(j) == Some(&"NO") && words.get(j + 1) == Some(&"LONGER") {
        return matches!(
            words.get(j + 2),
            Some(&("ALLOWED" | "PERMITTED" | "AVAILABLE" | "POSSIBLE" | "OFFERED" | "PROVIDED" | "ACCEPTED" | "SUPPORTED" | "SERVED" | "HERE"))
        );
    }
    matches!(
        words.get(j),
        Some(&("NOT" | "NEVER" | "PROHIBITED" | "FORBIDDEN" | "DISALLOWED" | "UNAVAILABLE" | "BANNED" | "DENIED" | "UNPERMITTED" | "IMPOSSIBLE"))
    )
}

fn is_negated_action(words: &[&str], i: usize, len: usize) -> bool {
    is_prefix_negated(words, i) || is_suffix_prohibited(words, i + len)
}

fn is_negated_board_verb(words: &[&str], i: usize) -> bool {
    words[i] == "BOARD" && i.checked_sub(1).is_some_and(|p| matches!(words[p], "NOT" | "CANNOT" | "CANT" | "NEVER"))
}

/// True when a slash-delimited part ends cleanly with an unnegated boarding action
/// ("Pick-up", "Boarding", "For pick-up") so an adjacent "/ drop-off only" shares "only".
fn ends_with_bare_boarding(words: &[&str]) -> bool {
    let end = words.len();
    let start = if end >= 2 && boarding_span(words, end - 2, false) == Some(2) {
        end - 2
    } else if end >= 1 && boarding_span(words, end - 1, false) == Some(1) {
        end - 1
    } else {
        return false;
    };
    !is_negated_action(words, start, end - start) && words[..start].iter().all(|w| matches!(*w, "FOR" | "PASSENGER" | "PASSENGERS" | "BUS"))
}

/// Split on major clause separators and whitespace-bounded hyphens (" - "),
/// leaving intra-word hyphens ("drop-off", "pick-up", "4-5") intact.
fn for_each_major_clause(text: &str, mut f: impl FnMut(&str)) {
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    let mut prev = None;
    while let Some((idx, ch)) = chars.next() {
        if matches!(ch, ',' | ';' | '|' | '・' | '—' | '–') {
            f(&text[start..idx]);
            start = idx + ch.len_utf8();
            prev = Some(ch);
            continue;
        }
        if ch == '-' && prev.is_some_and(char::is_whitespace) {
            let mut end = idx + 1;
            while let Some(&(next_idx, '-')) = chars.peek() {
                chars.next();
                end = next_idx + 1;
            }
            if chars.peek().is_some_and(|&(_, next)| next.is_whitespace()) {
                f(&text[start..idx]);
                start = end;
            }
            prev = Some('-');
            continue;
        }
        prev = Some(ch);
    }
    f(&text[start..]);
}

/// Drop-off-only or boarding-prohibited English segment, evaluated per punctuation-delimited clause
/// so negation binds to the action it actually qualifies ("Pick-up, no drop-off" keeps boarding;
/// adjacent affirmative slash-joined pairs such as "Pick-up/drop-off only" share "only";
/// explicit boarding denials and drop-off-only restrictions prevail over destinations or redirects).
fn english_alighting_only(text: &str) -> bool {
    let mut boarding_allowed = false;
    let mut boarding_denied = false;
    let mut alighting_only_explicit = false;
    let mut alighting_positive = false;
    let mut alighting_after_for = false;

    for_each_major_clause(text, |major| {
        let mut prev_bare_boarding = false;
        for clause in major.split('/') {
            let words: Vec<_> = english_words(clause).collect();
            if words.is_empty() {
                continue;
            }
            let split = words.iter().position(|w| EN_DESTINATION.contains(w) || EN_LOCATION.contains(w)).unwrap_or(words.len());
            let mut clause_boarding = false;
            let shared_with_prior_boarding =
                prev_bare_boarding && split > 0 && alighting_span(&words[..split], 0).is_some_and(|len| !is_negated_action(&words, 0, len));

            for i in 0..split {
                if let Some(len) = boarding_span(&words[..split], i, true) {
                    if is_negated_action(&words, i, len) {
                        boarding_denied = true;
                    } else {
                        boarding_allowed = true;
                        clause_boarding = true;
                    }
                } else if is_negated_board_verb(&words, i) {
                    boarding_denied = true;
                }
            }
            for i in 0..split {
                if let Some(len) = alighting_span(&words[..split], i) {
                    if !is_negated_action(&words, i, len) {
                        alighting_positive = true;
                        let end = i + len;
                        let has_only = words[end - 1] == "ONLY" || (end < split && words[end] == "ONLY");
                        if has_only && !clause_boarding && !(i == 0 && shared_with_prior_boarding) {
                            alighting_only_explicit = true;
                        }
                    }
                }
            }

            // After "FOR" or "TO", scan only when the phrase immediately names a service action
            // ("for alighting only", "for bus passenger drop-off only", "for passengers to alight only",
            // "to alight only", "not for boarding"), not a destination ("for Airport Departures").
            if split < words.len() && matches!(words[split], "FOR" | "TO") {
                let mut svc_start = split + 1;
                if words[split] == "FOR" {
                    let mod_start = svc_start;
                    while svc_start < words.len() && matches!(words[svc_start], "PASSENGER" | "PASSENGERS" | "BUS" | "ANY" | "ONLY") {
                        svc_start += 1;
                    }
                    if svc_start > mod_start && words.get(svc_start) == Some(&"TO") {
                        svc_start += 1;
                    }
                }
                let after_end = svc_start
                    + words[svc_start..].iter().position(|w| EN_DESTINATION.contains(w) || EN_LOCATION.contains(w)).unwrap_or(words.len() - svc_start);
                let is_service = svc_start < after_end
                    && (boarding_span(&words[..after_end], svc_start, false).is_some() || alighting_span(&words[..after_end], svc_start).is_some());
                if is_service {
                    let mut for_boarding = false;
                    for i in svc_start..after_end {
                        if let Some(len) = boarding_span(&words[..after_end], i, false) {
                            if is_negated_action(&words, i, len) {
                                boarding_denied = true;
                            } else {
                                boarding_allowed = true;
                                for_boarding = true;
                            }
                        }
                    }
                    for i in svc_start..after_end {
                        if let Some(len) = alighting_span(&words[..after_end], i) {
                            if !is_negated_action(&words, i, len) {
                                let end = i + len;
                                let has_only =
                                    words[end - 1] == "ONLY" || (end < after_end && words[end] == "ONLY") || (split > 0 && words[split - 1] == "ONLY");
                                if has_only && !clause_boarding && !for_boarding {
                                    alighting_only_explicit = true;
                                }
                                if has_only || end == after_end {
                                    alighting_after_for = true;
                                }
                            }
                        }
                    }
                }
            }
            prev_bare_boarding = ends_with_bare_boarding(&words);
        }
    });

    if boarding_denied || alighting_only_explicit {
        return true;
    }
    !boarding_allowed && (alighting_positive || alighting_after_for)
}

/// Evaluate each top-level parenthesized qualifier and the remaining outer text separately
/// so neither destination nor trailing location text can swallow an explicit restriction.
fn has_alighting(text: &str, alighting: &impl Fn(&str) -> bool) -> bool {
    let mut outer = String::with_capacity(text.len());
    let mut depth = 0usize;
    let mut start = None;
    for (idx, ch) in text.char_indices() {
        match ch {
            '(' => {
                if depth == 0 {
                    start = Some(idx + 1);
                    outer.push(' ');
                }
                depth += 1;
            }
            ')' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    if let Some(s) = start.take() {
                        if alighting(&text[s..idx]) {
                            return true;
                        }
                    }
                    outer.push(' ');
                }
            }
            _ if depth == 0 => outer.push(ch),
            _ => {}
        }
    }
    if let Some(s) = start {
        outer.push_str(&text[s - 1..]);
    }
    alighting(&outer)
}

/// A name whose head is a facility, or whose parenthesis or text after a colon names
/// one, is not a stop, even with an explicit stop type: "待合室", "売店(バスのりば前)",
/// "バス4番のりば(待合室)", "Bus stop 4: Waiting room". Nor is a drop-off-only point.
fn classify(name: &str, alighting: impl Fn(&str) -> bool, stop: impl Fn(&str) -> Label, facility: impl Fn(&str, FacilityScope) -> bool) -> Label {
    let name = normalize(name);
    // A destination or a facility follows a colon: "3番のりば:空港", "4番のりば:待合室".
    let (name, tail) = name.split_once(':').unwrap_or((&name, ""));
    let name = name.trim();
    if has_alighting(name, &alighting) || has_alighting(tail, &alighting) {
        return Label::Other;
    }
    let (head, inners) = peel_parentheses(name, |head| matches!(stop(head), Label::Stop(_)));
    match stop(&head) {
        Label::Silent if facility(&head, FacilityScope::Head) => Label::Other,
        Label::Stop(_) if facility(tail, FacilityScope::AfterStop) || inners.iter().any(|s| facility(s, FacilityScope::Qualifier)) => Label::Other,
        Label::Stop(mut code) => {
            for inner in inners {
                if let Label::Stop(other) = stop(inner) {
                    code = code.and(other);
                }
            }
            let code = match stop(tail.trim()) {
                Label::Stop(other) => code.and(other),
                _ => code,
            };
            Label::Stop(code)
        }
        label => label,
    }
}

fn japanese(name: &str) -> Label {
    classify(name, japanese_alighting_only, japanese_label, |s, _| japanese_facility(s))
}

/// The last boarding noun is the head of the name. "バス停留所" ends with 停留所, not バス停.
fn last_boarding(name: &str) -> Option<(usize, &'static str)> {
    JA_BOARDING.iter().filter_map(|t| Some((name.rfind(t)?, *t))).max_by_key(|(at, t)| (at + t.len(), t.len()))
}

fn japanese_label(name: &str) -> Label {
    let Some((at, token)) = last_boarding(name) else { return Label::Silent };
    let Label::Stop(mut code) = japanese_head(name, at, token) else { return Label::Other };
    // Each earlier boarding noun names a stop too: "4番のりば/5番のりば" serves two.
    let mut rest = &name[..at];
    while let Some((at, token)) = last_boarding(rest) {
        code = code.and(number_before(&rest[..at], token));
        rest = &rest[..at];
    }
    Label::Stop(code)
}

fn japanese_head(name: &str, at: usize, token: &str) -> Label {
    let suffix = name[at + token.len()..].trim();
    if !suffix.is_empty() {
        // "のりば 12", "のりば 3番".
        let number = suffix.strip_suffix('番').unwrap_or(suffix).trim_end();
        if bay_number(number) {
            return Label::Stop(Code::Number(number.to_owned()));
        }
        // "3番のりば 空港行き" names a destination. "のりば前 待合室" or "のりば案内" names something else.
        if ["行", "行き", "方面"].iter().any(|d| suffix.ends_with(d)) {
            return Label::Stop(number_before(&name[..at], token));
        }
        let parts: Vec<_> = suffix.split(|c: char| c.is_whitespace() || joins_numbers(c)).filter(|s| !s.is_empty()).collect();
        return if parts.len() > 1 && parts.iter().all(|p| bay_number(p)) { Label::Stop(Code::Withheld) } else { Label::Other };
    }
    Label::Stop(number_before(&name[..at], token))
}

/// The code written just before a boarding noun: "4番のりば", "A01乗り場".
fn number_before(prefix: &str, token: &str) -> Code {
    let before = prefix.trim_end();
    let (before, counter) = match before.strip_suffix('番') {
        Some(b) => (b.trim_end(), true),
        None => (before, false),
    };
    let rest = before.trim_end_matches(|c: char| c.is_ascii_alphanumeric());
    let code = &before[rest.len()..];
    if code.is_empty() {
        return Code::Unnumbered;
    }
    let spaced = rest.trim_end();
    // "4・5番のりば", "4 5番のりば": several bays share the label.
    if !bay_number(code) || spaced.ends_with(joins_numbers) || (spaced.len() < rest.len() && spaced.ends_with(|c: char| c.is_ascii_alphanumeric())) {
        return Code::Withheld;
    }
    // Without the 番 counter a number before a whole stop, or after a route word, is a route: "路線205バス停".
    if !counter && (matches!(token, "バス停" | "停留所") || ["路線", "系統", "ルート", "線", "便"].iter().any(|w| spaced.ends_with(w))) {
        return Code::Unnumbered;
    }
    Code::Number(code.to_owned())
}

/// Words that place a facility relative to a stop: "Waiting room near bus stop 4".
const EN_RELATIONAL: [&str; 23] = [
    "NEAR", "BY", "BESIDE", "NEXT", "TO", "OPPOSITE", "BEHIND", "FROM", "FOR", "AT", "OUTSIDE", "INSIDE", "ACROSS", "TOWARD", "TOWARDS", "VIA", "IN", "OF",
    "AROUND", "BEFORE", "AFTER", "PAST", "ALONG",
];
/// Words that start a destination after a stop: "Bus stop 4 for Airport".
const EN_DESTINATION: [&str; 6] = ["FOR", "TO", "TOWARD", "TOWARDS", "VIA", "BOUND"];
/// Prepositions that attach a location qualifier after a stop: "Bus stop 4 at North Exit".
const EN_LOCATION: [&str; 6] = ["AT", "BY", "NEAR", "BESIDE", "OUTSIDE", "OPPOSITE"];

fn english(name: &str) -> Label {
    classify(name, english_alighting_only, english_label, english_facility_text)
}

fn english_label(name: &str) -> Label {
    let words: Vec<&str> = name
        .split_whitespace()
        .map(|w| w.strip_prefix("NO.").unwrap_or(w).trim_matches(|c| matches!(c, ',' | '.' | ';' | '#')))
        .filter(|w| !w.is_empty())
        .collect();
    let noun = |i: usize| match words[i] {
        "STOP" | "STOPS" => i > 0 && words[i - 1] == "BUS",
        "BAY" | "BAYS" => i == 0 || words[i - 1] == "BUS",
        "BUSSTOP" | "BUSSTOPS" => true,
        "AREA" => i > 0 && words[i - 1] == "BOARDING",
        _ => false,
    };
    // Each boarding noun starts a phrase that runs to the next: "Bus stop 4 / Bus stop 5" serves two.
    let mut label = Label::Silent;
    let mut end = words.len();
    for at in (0..words.len()).rev().filter(|&i| noun(i)) {
        let mut head = at;
        while head > 0 && matches!(words[head - 1], "BUS" | "BOARDING") {
            head -= 1;
        }
        label = match (english_phrase(&words[..end], head, at), label) {
            (Label::Stop(a), Label::Stop(b)) => Label::Stop(a.and(b)),
            (Label::Other, _) | (_, Label::Other) => Label::Other,
            (phrase, _) => phrase,
        };
        end = head;
    }
    label
}

/// The phrase whose boarding noun is `words[at]`, starting at `words[head]`.
fn english_phrase(words: &[&str], head: usize, at: usize) -> Label {
    if head > 0 && EN_RELATIONAL.contains(&words[head - 1]) {
        return Label::Other;
    }
    let plural = words[at].ends_with('S');
    let mut after = &words[at + 1..];
    if let ["NO" | "NUMBER", rest @ ..] = after {
        after = rest;
    }
    let after = &after[..after.iter().position(|w| EN_DESTINATION.contains(w)).unwrap_or(after.len())];
    // "Bus stop 4 waiting room" or "Bus stop ticket booth" names the facility.
    if english_after_stop_facility(after) {
        return Label::Other;
    }
    let joins = |w: &str| matches!(w, "AND" | "OR" | "TO" | "&" | "-" | "/" | "+") || w.chars().all(joins_numbers);
    match after {
        [] => Label::Stop(Code::Unnumbered),
        [code] if bay_number(code) => Label::Stop(if plural { Code::Withheld } else { Code::Number((*code).to_owned()) }),
        // Text after the number qualifies the stop: "Bus stop 4 Airport Limousine".
        [code, rest @ ..] if bay_number(code) && !rest.iter().any(|w| bay_number(w) || joins(w)) => Label::Stop(Code::Number((*code).to_owned())),
        [code, ..] if bay_number(code) || code.split(joins_numbers).all(bay_number) => Label::Stop(Code::Withheld),
        // Words name or place the stop: "Bus stop North", "Bus stop A". A number among them may not be its own.
        _ => Label::Stop(if after.iter().any(|w| bay_number(w)) { Code::Withheld } else { Code::Unnumbered }),
    }
}

/// Every short Latin code either name mentions: "A3" in "A3出口".
fn mentions(names: [&str; 2], code: &str) -> bool {
    names.iter().any(|n| normalize(n).split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w == code))
}

// The broad "bus" category also includes ticket counters, waiting areas and
// shops. Require a boarding label or an explicit stop type. A label that puts
// the facility beside a stop rules it out. Both languages must agree on the
// number. An authored signage code numbers an unnumbered stop, but cannot make
// one, and is ignored when the name uses it for another object such as an exit.
fn boarding_code(kind: &str, signage: Option<&str>, ja: &str, en: &str) -> Option<String> {
    let labels = [japanese(ja), english(en)];
    if labels.contains(&Label::Other) {
        return None;
    }
    // `.wheelchair` and other qualifiers follow the base category.
    let base = kind.split('.').next().unwrap_or_default().trim().to_ascii_lowercase();
    let explicit = matches!(base.as_str(), "bus_stop" | "busstop");
    let mut named = None;
    for label in labels {
        if let Label::Stop(code) = label {
            named = Some(named.unwrap_or(Code::Unnumbered).and(code));
        }
    }
    let named = named.or(explicit.then_some(Code::Unnumbered))?;
    let signage = signage.map(|s| normalize(s.trim())).filter(|s| valid_code(s));
    let unrelated = |s: &str| mentions([ja, en], s);
    Some(match (named, signage) {
        (Code::Withheld, _) => String::new(),
        (Code::Number(n), Some(s)) if s != n && !unrelated(&s) => String::new(),
        (Code::Number(n), _) => n,
        (Code::Unnumbered, Some(s)) if !unrelated(&s) => s,
        (Code::Unnumbered, _) => String::new(),
    })
}

fn has_japanese(s: &str) -> bool {
    s.chars().any(|c| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{4e00}'..='\u{9fff}' | '\u{3400}'..='\u{4dbf}' | '\u{ff66}'..='\u{ff9f}'))
}

/// Authored `(ja, en)` texts without feeding a Japanese-only name into the English rules.
fn authored_names(name: &CompactL10n) -> (&str, &str) {
    if name.is_ja_fallback() {
        ("", name.en())
    } else {
        let ja = name.ja();
        let en = name.authored(Lang::En).unwrap_or_else(|| if has_japanese(ja) { "" } else { ja });
        (ja, en)
    }
}

fn stops(pkg: &LoadedPackage, group: GroupIdx, authored: &[String]) -> Vec<Stop> {
    // Several services, or the buildings either side of a boundary, may list
    // the same post. Do not print one service's number on a shared post if the
    // numbers conflict. The result must not depend on POI order.
    let mut by_position: Vec<([i32; 3], Stop)> = Vec::new();
    for poi in pkg.pois().all() {
        if poi.hidden || poi.category != PoiCategory::Bus || poi.lon_lat.is_none() || pkg.levels().get(poi.level).group != group {
            continue;
        }
        let (ja, en) = authored_names(&poi.name);
        let Some(code) = boarding_code(&poi.category_raw, poi.signage_code.as_deref(), ja, en) else { continue };
        let base = Vec3::from_enu(poi.xyz);
        let key = poi.xyz.map(|v| (v * 100.0).round() as i32);
        let drawn = authored.contains(&poi.id);
        match by_position.binary_search_by_key(&key, |(k, _)| *k) {
            Ok(at) => {
                let stop = &mut by_position[at].1;
                if stop.code != code {
                    stop.code.clear();
                }
                if !stop.levels.contains(&poi.level) {
                    stop.levels.push(poi.level);
                }
                stop.authored |= drawn;
                // Within the centimetre, the lowest-sorting position wins, in any order.
                let order = |v: Vec3| [v.x, v.y, v.z].map(f32::to_bits);
                if order(base) < order(stop.base) {
                    stop.base = base;
                }
            }
            Err(at) => by_position.insert(at, (key, Stop { levels: vec![poi.level], base, code, authored: drawn })),
        }
        // Bound the cost of generated geometry even on a misclassified import.
        if by_position.len() > 512 {
            return Vec::new();
        }
    }
    by_position.into_iter().map(|(_, stop)| stop).collect()
}

fn street_ordinal(pkg: &LoadedPackage) -> Option<i32> {
    pkg.levels().groups().iter().map(|g| pkg.levels().get(g.canonical_level).ordinal).filter(|&o| o >= 0).min()
}

/// Attach street paint to the terrain job so it can sample the actual road
/// mesh. Signs always travel with their own floor, including on GPU reload.
pub(super) fn paint_street(pkg: &LoadedPackage, ground: &mut Vec<MeshChunk>) {
    let Some(street) = street_ordinal(pkg) else { return };
    let mut paint = TriSoup::new();
    for (i, group) in pkg.levels().groups().iter().enumerate() {
        if pkg.levels().get(group.canonical_level).ordinal != street {
            continue;
        }
        // Skip fetching and parsing the street GLB when this floor has no numbered
        // boarding stop that could receive bay paint. Unnumbered and authored stops
        // still compete for bay ownership once a numbered candidate exists.
        if !stops(pkg, i as GroupIdx, &[]).iter().any(|s| !s.code.is_empty()) {
            continue;
        }
        let path = &group.glb_path;
        let Ok(floor) = pkg.glb(path) else { continue };
        // A floor whose artwork cannot be read might already draw these bays.
        let Ok(authored) = crate::glb::authored_bus_stops(path, &floor.bytes[..floor.declared_len as usize]) else { continue };
        let stops = stops(pkg, i as GroupIdx, &authored);
        if !stops.iter().any(|s| !s.code.is_empty() && !s.authored) {
            continue;
        }
        for (idx, corners) in bays::outlines(pkg, &stops).into_iter().enumerate() {
            let Some(mut corners) = corners.filter(|_| !stops[idx].authored) else { continue };
            bays::place_on_pavement(ground, &mut corners);
            symbol::bay(&mut paint, corners, &stops[idx].code);
        }
    }
    // Like the signs, street paint stays off a flat plan drawn from the 3D meshes.
    ground.extend(paint.into_chunks().into_iter().map(|mut chunk| {
        chunk.decoration = true;
        chunk
    }));
}

pub(super) fn build(pkg: &LoadedPackage, group: GroupIdx, authored: &[String]) -> Vec<MeshChunk> {
    let stops = stops(pkg, group, authored);
    if stops.iter().all(|s| s.authored) {
        return Vec::new();
    }
    let ordinal = pkg.levels().get(pkg.levels().groups()[group as usize].canonical_level).ordinal;
    let on_terrain = pkg.manifest().entries.context_ground_glb.is_some() && street_ordinal(pkg) == Some(ordinal);
    let outlines = if on_terrain { Vec::new() } else { bays::outlines(pkg, &stops) };
    // Local batches keep quantisation precise even for outlying stops.
    let mut tiles: Vec<((i32, i32), TriSoup)> = Vec::new();
    for (i, stop) in stops.iter().enumerate().filter(|(_, s)| !s.authored) {
        let key = ((stop.base.x / 128.0).floor() as i32, (stop.base.z / 128.0).floor() as i32);
        let at = tiles.binary_search_by_key(&key, |(k, _)| *k).unwrap_or_else(|at| {
            tiles.insert(at, (key, TriSoup::new()));
            at
        });
        let mesh = &mut tiles[at].1;
        symbol::sign(mesh, stop.base, &stop.code);
        if let Some(corners) = outlines.get(i).copied().flatten() {
            symbol::bay(mesh, corners, &stop.code);
        }
    }
    let mut chunks: Vec<_> = tiles.into_iter().flat_map(|(_, mesh)| mesh.into_chunks()).collect();
    for chunk in &mut chunks {
        chunk.decoration = true;
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognise_boarding_points_without_numbering_routes_or_nearby_facilities() {
        let code = |ja, en| boarding_code("bus", None, ja, en);
        assert_eq!(code("西口バス３番のりば：空港", ""), Some("3".into()));
        assert_eq!(code("ターミナル Ａ０１乗り場", ""), Some("A01".into()));
        assert_eq!(code("バスのりば １２", ""), Some("12".into()));
        assert_eq!(code("バス 4・5・6番のりば", ""), Some(String::new()));
        assert_eq!(code("コミュニティバス「中央駅」乗降場", ""), Some(String::new()));
        assert_eq!(code("バス 待合スペースB2", "Bus terminal waiting area B2"), None);
        assert_eq!(code("自動販売機（バスのりば前 B2）", ""), None);
        assert_eq!(code("施設（シャトルバスのりば）", ""), None);
        assert_eq!(code("", "Bus stop A2"), Some("A2".into()));
        assert_eq!(code("", "Bus stop café"), None);
        assert_eq!(boarding_code("bus_stop", None, "東口", "East"), Some(String::new()));
        assert_eq!(boarding_code("bus", Some("ｂ４"), "バスのりば", ""), Some("B4".into()));
        assert_eq!(boarding_code("bus", Some("A3"), "A3出口 バス待合スペース", "Bus waiting area by Exit A3"), None);
        assert_eq!(boarding_code("bus_stop", None, "空港行き", "Airport shuttle route 205"), Some(String::new()));
        assert_eq!(boarding_code("bus_stop.wheelchair", None, "東口", "East Gate"), Some(String::new()));
    }

    #[test]
    fn number_only_from_a_label_that_names_this_stop_in_either_language() {
        let code = |signage, ja, en| boarding_code("bus", signage, ja, en);
        // An exit code in the name and the signage does not replace the bay number.
        assert_eq!(code(Some("A3"), "A3出口 バス4番のりば", "Exit A3 Bus stop 4"), Some("4".into()));
        assert_eq!(code(Some("A3"), "A3出口 バスのりば", "Exit A3 Bus stop"), Some(String::new()));
        assert_eq!(code(Some("A4"), "バスA4番のりば", ""), Some("A4".into()));
        assert_eq!(code(Some("7"), "バス4番のりば", ""), Some(String::new()), "signage and name disagree");
        // One language may number a stop the other leaves generic. They must not disagree.
        assert_eq!(code(None, "バス停", "Bus stop 4"), Some("4".into()));
        assert_eq!(code(None, "東口", "Bus stop 4"), Some("4".into()));
        assert_eq!(code(None, "バス4番のりば", "Bus stop 4"), Some("4".into()));
        assert_eq!(code(None, "バス3番のりば", "Bus stop 4"), Some(String::new()));
        // Route numbers and joined lists.
        assert_eq!(boarding_code("bus_stop", None, "路線205バス停", "Route 205 Bus Stop"), Some(String::new()));
        assert_eq!(boarding_code("bus_stop", None, "205系統のりば", ""), Some(String::new()));
        assert_eq!(code(None, "バス4、5番のりば", "Bus stops 4 and 5"), Some(String::new()));
        assert_eq!(code(None, "バス４・５番のりば", ""), Some(String::new()));
        assert_eq!(code(None, "バス4 5番のりば", ""), Some(String::new()));
        assert_eq!(code(None, "", "Bus stops 4 and 5"), Some(String::new()));
        assert_eq!(code(None, "", "Bus stop 4-5"), Some(String::new()));
        // Destinations qualify the stop.
        assert_eq!(code(None, "3番のりば 空港行き", "Bus stop 3 for Airport"), Some("3".into()));
        assert_eq!(code(None, "", "Bus stop 3 Airport Limousine"), Some("3".into()));
        assert_eq!(code(None, "", "Bus stop 3 (Airport)"), Some("3".into()));
        assert_eq!(code(None, "バス停留所", "Bus stop"), Some(String::new()));
        assert_eq!(code(None, "西口 バスのりば 3番", "Bus Stop No.3"), Some("3".into()));
        assert_eq!(code(None, "", "Bus stop #3"), Some("3".into()));
    }

    #[test]
    fn a_facility_beside_a_stop_is_not_one() {
        let code = |ja, en| boarding_code("bus", None, ja, en);
        assert_eq!(code("バス4番のりば前 待合室", "Waiting room near Bus stop 4"), None);
        assert_eq!(code("バス4番のりば前 待合室", ""), None);
        assert_eq!(code("", "Waiting room near Bus stop 4"), None);
        assert_eq!(code("", "Kiosk by bus stop 2"), None);
        assert_eq!(code("バスのりば案内", ""), None);
        // Either language placing it beside the stop rules out a sign, even with an explicit type.
        assert_eq!(boarding_code("bus_stop", None, "バス4番のりば", "Waiting room near Bus stop 4"), None);
        assert_eq!(code("バス4番のりば", "Bus stop café"), None);
    }

    #[test]
    fn a_facility_named_after_a_stop_is_not_one() {
        let code = |ja, en| boarding_code("bus", None, ja, en);
        for en in [
            "Bus stop 4 waiting room",
            "Bus stop 4 Waiting Area 2",
            "Bus stop No.4 ticket office",
            "Bus stop 4 toilets",
            "Bus stop 4 café",
            "Bus stop 4 (waiting room)",
        ] {
            assert_eq!(code("", en), None, "{en}");
            assert_eq!(code("バス4番のりば", en), None, "{en} beside a Japanese stop");
        }
        for ja in ["バス4番のりば(待合室)", "バス4番のりば 待合所", "バス4番のりば券売機"] {
            assert_eq!(code(ja, ""), None, "{ja}");
            assert_eq!(code(ja, "Bus stop 4"), None, "{ja} beside an English stop");
        }
        // An explicit stop type does not make a named facility a stop.
        assert_eq!(boarding_code("bus_stop", None, "待合室", "Waiting room"), None);
        assert_eq!(boarding_code("bus_stop", None, "東口", "Bus waiting lounge"), None);
        assert_eq!(boarding_code("bus_stop", None, "売店(バスのりば前)", "Kiosk (bus stop)"), None);
        // Stop names, destinations and locations still number the stop.
        assert_eq!(code("", "Bus stop 4 Airport Limousine"), Some("4".into()));
        assert_eq!(code("", "Bus stop 4 for Airport Lounge"), Some("4".into()));
        assert_eq!(code("", "Bus stop 4 Exit A3"), Some(String::new()), "a second code withholds the number");
        assert_eq!(code("", "Bus stop 4 (Airport)"), Some("4".into()));
        assert_eq!(code("4番のりば(空港行)", "Bus stop 4 for Airport"), Some("4".into()));
        assert_eq!(code("バス停(トイレ前)", ""), Some(String::new()));
        assert_eq!(boarding_code("bus_stop", None, "東口", "East"), Some(String::new()));
    }

    #[test]
    fn a_label_listing_several_stops_gives_none_its_number() {
        let code = |ja, en| boarding_code("bus", None, ja, en);
        assert_eq!(code("バス4番のりば／バス5番のりば", "Bus stop 4 / Bus stop 5"), Some(String::new()));
        assert_eq!(code("バス4番のりば／バス5番のりば", ""), Some(String::new()));
        assert_eq!(code("", "Bus stop 4 / Bus stop 5"), Some(String::new()));
        assert_eq!(code("バス停", "Bus stop 4 and Bus stop 5"), Some(String::new()));
        assert_eq!(code("4番のりば 5番乗り場", ""), Some(String::new()));
        assert_eq!(code("バスのりば 4番のりば", "Bus stop / Bus stop 4"), Some("4".into()), "an unnumbered phrase does not conflict");
    }

    #[test]
    fn a_facility_after_a_colon_is_not_a_stop() {
        let code = |ja, en| boarding_code("bus", None, ja, en);
        assert_eq!(code("バス4番のりば：待合室", "Bus stop 4: Waiting room"), None);
        assert_eq!(code("バス4番のりば：待合室", ""), None);
        assert_eq!(code("", "Bus stop 4: Waiting room"), None);
        assert_eq!(code("", "Bus stop 4: ticket office 2"), None);
        // A destination still follows the colon.
        assert_eq!(code("バス4番のりば：空港行き", "Bus stop 4: for Airport Lounge"), Some("4".into()));
        assert_eq!(code("", "Bus stop 4: Airport"), Some("4".into()));
        assert_eq!(code("", "Bus stop 4 (for Airport Lounge)"), Some("4".into()));
    }

    #[test]
    fn a_neutral_english_description_keeps_the_stop() {
        let code = |ja, en| boarding_code("bus", None, ja, en);
        assert_eq!(code("バス4番のりば", "Bus Stop North"), Some("4".into()));
        assert_eq!(code("丸の内バスのりば", "Bus Stop Marunouchi"), Some(String::new()));
        assert_eq!(code("バスAのりば", "Bus Stop A"), Some(String::new()));
        assert_eq!(boarding_code("bus_stop", None, "東口バス停留所", "Bus Stop East"), Some(String::new()));
        assert_eq!(code("JRハイウェイバスのりば", "JR Highway Bus Boarding Area"), Some(String::new()));
        assert_eq!(boarding_code("bus_stop", None, "高速バスのりば", "Highway Bus Boarding Area"), Some(String::new()));
        // A number elsewhere in the description may name something else.
        assert_eq!(code("", "Bus stop North 4"), Some(String::new()));
        assert_eq!(code("バス5番のりば", "Bus stop North 4"), Some(String::new()));
        // Facilities, waiting areas and drop-off points are still not stops.
        assert_eq!(code("バス4番のりば", "Waiting room"), None);
        assert_eq!(code("", "Bus boarding area waiting room"), None);
        assert_eq!(code("バス 待合スペースB2", "Bus terminal waiting area B2"), None);
        assert_eq!(code("バス4番のりば(降車専用)", "Bus stop 4 (Drop-off only)"), None);
        assert_eq!(code("バス4番のりば", "Bus stop drop-off"), None);
        assert_eq!(code("バス降車場", ""), None);
        assert_eq!(code("", "Bus alighting stop 4"), None);
    }

    #[test]
    fn nearby_facilities_with_trailing_qualifiers_are_not_stops() {
        let code = |ja, en| boarding_code("bus", None, ja, en);
        // R1: unlisted English facility nouns after Bus stop / Boarding area.
        for en in [
            "Bus stop ticket booth",
            "Bus stop information center",
            "Bus stop service center",
            "Bus stop shelter",
            "Bus stop entrance",
            "Bus stop exit",
            "Bus stop elevator",
            "Bus stop stairs",
            "Bus stop ATM",
            "Bus stop parking",
            "Bus stop timetable",
            "Bus boarding area ticket booth",
        ] {
            assert_eq!(code("", en), None, "{en}");
        }
        assert_eq!(code("バスチケットブース", "Bus stop ticket booth"), None);
        assert_eq!(code("バス案内センター", "Bus stop information center"), None);
        // R2: trailing direction or parenthetical qualifier after a facility noun.
        assert_eq!(code("", "Bus stop waiting room north"), None);
        assert_eq!(code("", "Bus boarding area waiting room north"), None);
        assert_eq!(code("", "Bus stop 4: Waiting room (North)"), None);
        assert_eq!(code("", "Bus stop 4 (Waiting room North)"), None);
        assert_eq!(code("バス4番のりば：待合室（北）", ""), None);
        assert_eq!(code("バス4番のりば：待合室 北", ""), None);
        // Controls: valid stops with neutral directional/place names and Exit A3 still work.
        assert_eq!(code("バス4番のりば", "Bus Stop North"), Some("4".into()));
        assert_eq!(code("", "Bus Stop Marunouchi"), Some(String::new()));
        assert_eq!(code("", "Bus Stop City Center"), Some(String::new()));
        assert_eq!(code("バス4番のりば", "Bus stop 4 (City Center)"), Some("4".into()));
        assert_eq!(code("", "Free Shuttle Bus Stop Tokyo Station"), Some(String::new()));
        assert_eq!(code("", "Bus stop 4 Exit A3"), Some(String::new()));
        assert_eq!(code("バス停(トイレ前)", ""), Some(String::new()));
    }

    #[test]
    fn combined_boarding_and_alighting_stops_and_destinations_stay_stops_while_alighting_only_is_rejected() {
        let code = |ja, en| boarding_code("bus", None, ja, en);
        // R3: combined boarding+alighting stops and destinations containing "Drop".
        assert_eq!(code("バス4番乗車・降車場", "Bus stop 4 (Boarding & Alighting)"), Some("4".into()));
        assert_eq!(code("バス4番のりば(乗降可)", "Bus stop 4 (Pick-up & Drop-off)"), Some("4".into()));
        assert_eq!(code("バス4番のりば", "Bus stop 4 (Boarding and Drop-off)"), Some("4".into()));
        assert_eq!(code("バス4番のりば", "Bus stop 4 for Lemon Drop Mall"), Some("4".into()));
        assert_eq!(code("無料巡回バス「駅前」乗降場", "Free shuttle bus stop"), Some(String::new()));
        // R4: drop-off-only / alighting-only stops in either language.
        for (ja, en) in [
            ("バス4番のりば(下車専用)", "Bus stop 4 (Disembark only)"),
            ("バス4番のりば(到着専用)", "Bus stop 4 (Arrival only)"),
            ("バス4番のりば", "Bus stop 4 (Dropoff only)"),
            ("バス4番のりば", "Bus stop 4 (Alight only)"),
            ("バス4番のりば", "Bus stop 4 (Exit only)"),
            ("バス4番のりば(下車専用)", ""),
            ("バス4番のりば(到着専用)", ""),
            ("", "Bus stop 4 (Dropoff only)"),
            ("", "Bus stop 4 (Alight only)"),
            ("", "Bus stop 4 (Disembark only)"),
            ("", "Bus stop 4 (Arrival only)"),
            ("", "Bus stop 4 (Exit only)"),
        ] {
            assert_eq!(code(ja, en), None, "{ja} / {en}");
        }
        // R5: a second stop in parentheses withholds the bay number.
        assert_eq!(code("バス4番のりば(5番のりば)", "Bus stop 4 (Bus stop 5)"), Some(String::new()));
    }

    #[test]
    fn explicit_alighting_only_after_for_and_with_negated_boarding_are_rejected() {
        let code = |kind, ja, en| boarding_code(kind, None, ja, en);
        for (kind, ja, en) in [
            ("bus", "", "Bus stop 4 for alighting only"),
            ("bus", "", "Bus stop 4 for drop-off only"),
            ("bus", "バス4番のりば", "Bus stop 4 (For drop-off only)"),
            ("bus_stop", "バス4番のりば", "Bus stop 4 (For drop-off only)"),
            ("bus", "", "Bus stop 4 (Drop-off only, no pick-up)"),
            ("bus", "", "Bus stop 4 (Drop-off only / No boarding)"),
            ("bus", "", "Bus stop 4 (No pickup, drop-off only)"),
            ("bus", "", "Bus stop 4 (No boarding, alighting only)"),
            ("bus", "", "Bus stop 4 (For alighting only, no boarding)"),
            ("bus", "", "Bus stop 4 (Not for boarding, drop-off only)"),
            ("bus", "バス4番のりば（降車のみ・乗車不可）", ""),
            ("bus", "バス4番のりば(乗車不可・降車のみ)", ""),
            ("bus", "バス4番のりば（降車のみ）", ""),
            ("bus", "バス4番のりば（乗車禁止・降車専用）", ""),
            // Facility-as-stop errors remain rejected.
            ("bus", "", "Bus stop entrance"),
            ("bus", "", "Bus stop exit"),
        ] {
            assert_eq!(code(kind, ja, en), None, "{kind} {ja} / {en}");
        }
        // Controls: destinations containing Drop / Lounge, genuine combined boarding+alighting (including Embark & Disembark),
        // and parenthesized exit/entrance location qualifiers remain numbered stops.
        assert_eq!(code("bus", "", "Bus stop 4 for Lemon Drop Mall"), Some("4".into()));
        assert_eq!(code("bus", "", "Bus stop 4 for Airport Lounge"), Some("4".into()));
        assert_eq!(code("bus", "", "Bus stop 4 (Pick-up and drop-off only)"), Some("4".into()));
        assert_eq!(code("bus", "", "Bus stop 4 (Embark & Disembark)"), Some("4".into()));
        assert_eq!(code("bus", "バス4番乗車・降車場", "Bus stop 4 (Boarding & Alighting)"), Some("4".into()));
        assert_eq!(code("bus", "バス4番のりば(乗降可)", "Bus stop 4 (Pick-up & Drop-off)"), Some("4".into()));
        assert_eq!(code("bus", "バス4番のりば（北口）", "Bus stop 4 (North Exit)"), Some("4".into()));
        assert_eq!(code("bus", "バス4番のりば（東口）", "Bus stop 4 (East Entrance)"), Some("4".into()));
        assert_eq!(code("bus", "バス4番のりば（丸の内北口）", "Bus stop 4 (Marunouchi North Exit)"), Some("4".into()));
        // Conflicting second stops after a colon or in parentheses withhold the bay number.
        assert_eq!(code("bus", "バス4番のりば(5番のりば)", "Bus stop 4 (Bus stop 5)"), Some(String::new()));
        assert_eq!(code("bus", "バス4番のりば：5番のりば", "Bus stop 4: Bus stop 5"), Some(String::new()));
        assert_eq!(code("bus", "バス4番のりば：5番のりば", ""), Some(String::new()));
        assert_eq!(code("bus", "", "Bus stop 4: Bus stop 5"), Some(String::new()));
    }

    #[test]
    fn prohibited_boarding_clauses_and_named_exit_locations_classify_cleanly() {
        let code = |kind, ja, en| boarding_code(kind, None, ja, en);
        for (kind, ja, en, want) in [
            // Explicit prohibitions after the boarding subject (including linking verbs, adverbs, coordination, JA particles).
            ("bus", "", "Bus stop 4 (Drop-off only, boarding is prohibited)", None),
            ("bus", "", "Bus stop 4 (Alighting only, boarding is not allowed)", None),
            ("bus_stop", "バス4番のりば", "Bus stop 4 (Alighting only, boarding is prohibited)", None),
            ("bus", "", "Bus stop 4 (Drop-off only, pick-up is not permitted)", None),
            ("bus", "", "Bus stop 4 (Alighting only, boarding is strictly prohibited)", None),
            ("bus", "", "Bus stop 4 (Drop-off only, boarding and pick-up are not allowed)", None),
            ("bus", "", "Bus stop 4 (Drop-off only, no boarding or pick-up)", None),
            ("bus", "バス4番のりば（降車のみ・乗車は不可）", "", None),
            ("bus", "バス4番のりば（降車専用・乗車はできません）", "", None),
            // Standalone boarding prohibitions with no companion alighting phrase (EN, JA, and bilingual).
            ("bus", "", "Bus stop 4 (No boarding)", None),
            ("bus_stop", "バス4番のりば", "Bus stop 4 (No boarding)", None),
            ("bus", "", "Bus stop 4 (Boarding is prohibited)", None),
            ("bus", "", "Bus stop 4 (No pick-up)", None),
            ("bus", "", "Bus stop 4 (Not for boarding)", None),
            ("bus", "バス4番のりば（乗車不可）", "", None),
            ("bus_stop", "バス4番のりば（乗車禁止）", "Bus stop 4", None),
            ("bus", "バス4番のりば（乗車できません）", "", None),
            // Compound noun ("boarding pass") is not a boarding prohibition.
            ("bus", "", "Bus stop 4 (No boarding pass required)", Some("4")),
            // Genuine numbered stops located at named exits/entrances keep their number.
            ("bus_stop", "バス4番のりば（北口）", "Bus stop 4 at North Exit", Some("4")),
            ("bus_stop", "バス4番のりば（東口）", "Bus stop 4 at East Entrance", Some("4")),
            ("bus_stop", "バス4番のりば（丸の内北口）", "Bus stop 4 at Marunouchi North Exit", Some("4")),
            ("bus_stop", "バス4番のりば（北口）", "Bus stop 4 (at North Exit)", Some("4")),
            ("bus_stop", "バス4番のりば（東口）", "Bus stop 4 (at East Entrance)", Some("4")),
            ("bus_stop", "バス4番のりば", "Bus stop 4 at City Center", Some("4")),
            ("bus", "", "Bus stop 4 by South Exit", Some("4")),
            ("bus", "", "Bus stop 4 outside West Entrance", Some("4")),
            // Valid unnumbered stops and exit-code withholding stay blank.
            ("bus", "", "Bus stop at North Exit", Some("")),
            ("bus", "", "Bus stop 4 Exit A3", Some("")),
            ("bus", "", "Bus stop 4 at Exit A3", Some("")),
            ("bus_stop", "", "Southwest Entrance", Some("")),
            // Facilities, bare entrances/exits, and POIs near a stop remain rejected.
            ("bus", "", "Bus stop entrance", None),
            ("bus", "", "Bus stop exit", None),
            ("bus", "", "Bus stop 4 entrance", None),
            ("bus", "", "Bus stop 4 exit", None),
            ("bus", "", "Bus stop 4 (Entrance)", None),
            ("bus", "", "Bus stop 4 at Entrance", None),
            ("bus", "", "Bus stop 4 at Waiting Room", None),
            ("bus", "", "Bus stop 4 near Ticket Booth", None),
            ("bus", "", "Waiting room near Bus stop 4", None),
            ("bus", "", "Bus stop ticket booth", None),
            ("bus", "", "Bus stop waiting room north", None),
            // Combined boarding+alighting and ordinary destinations remain numbered stops.
            ("bus", "", "Bus stop 4 (Pick-up and drop-off only)", Some("4")),
            ("bus", "バス4番のりば(乗降可)", "Bus stop 4 (Embark & Disembark)", Some("4")),
            ("bus", "", "Bus stop 4 for Lemon Drop Mall", Some("4")),
            ("bus", "", "Bus stop 4 for Airport Lounge", Some("4")),
        ] {
            assert_eq!(code(kind, ja, en).as_deref(), want, "{kind} {ja} / {en}");
        }
    }

    #[test]
    fn complementary_action_negations_bind_to_their_own_action() {
        for (kind, signage, ja, en, want) in [
            // Five pick-up / boarding stops where a trailing "no ..." clause qualifies drop-off or reservation, not boarding.
            ("bus", None, "", "Bus stop 4 (Pick-up, no drop-off)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Boarding / No alighting)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Boarding, no reservation required)", Some("4")),
            ("bus_stop", Some("4"), "バス4番のりば（乗車専用）", "Bus stop 4 (Boarding, no alighting)", Some("4")),
            ("bus_stop", Some("4"), "バス4番のりば（乗車専用）", "Bus stop 4 (Pick-up, no drop-off)", Some("4")),
            // Complementary word orders, unpunctuated pairs, suffix drop-off prohibitions, and mixed service stay numbered stops.
            ("bus", None, "", "Bus stop 4 (Pick-up only, no drop-off)", Some("4")),
            ("bus", None, "", "Bus stop 4 (No drop-off, pick-up)", Some("4")),
            ("bus", None, "", "Bus stop 4 (No alighting / Boarding)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Pick-up no drop-off)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Pick-up, drop-off is not allowed)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Boarding, alighting prohibited)", Some("4")),
            ("bus", None, "", "Bus stop 4 (No drop-off)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Alighting is prohibited)", Some("4")),
            ("bus", None, "バス4番のりば（乗車専用・降車不可）", "", Some("4")),
            ("bus", None, "バス4番のりば（降車不可）", "", Some("4")),
            ("bus", None, "バス4番のりば(乗降可)", "Bus stop 4 (Pick-up & Drop-off)", Some("4")),
            // Reversed drop-off / alighting-only and explicit boarding denials stay suppressed.
            ("bus_stop", None, "バス4番のりば（降車専用）", "Bus stop 4 (Drop-off, no pick-up)", None),
            ("bus", None, "", "Bus stop 4 (Alighting / No boarding)", None),
            ("bus", None, "", "Bus stop 4 (Drop-off, pick-up is not allowed)", None),
            ("bus", None, "", "Bus stop 4 (No boarding)", None),
            ("bus", None, "", "Bus stop 4 (No pick-up)", None),
            ("bus", None, "", "Bus stop 4 (Boarding is prohibited)", None),
            ("bus", None, "", "Bus stop 4 (Passengers may not board)", None),
            ("bus", None, "バス4番のりば（ご乗車いただけません）", "", None),
            ("bus", None, "バス4番のりば（乗車不可）", "", None),
        ] {
            assert_eq!(boarding_code(kind, signage, ja, en).as_deref(), want, "{kind} {signage:?} {ja} / {en}");
        }
    }

    #[test]
    fn explicit_restrictions_prevail_over_destinations_and_no_longer_modifiers() {
        for (kind, signage, ja, en, want) in [
            // Eight review regressions: "no longer" prohibitions, destinations containing "Departures", and next-stop redirects.
            ("bus", None, "", "Bus stop 4 (Boarding is no longer allowed)", None),
            ("bus", None, "", "Bus stop 4 (Drop-off only, pick-up is no longer permitted)", None),
            ("bus_stop", Some("4"), "バス4番のりば", "Bus stop 4 (Alighting only, boarding is no longer allowed)", None),
            ("bus", None, "", "Bus stop 4 (Drop-off only for Airport Departures)", None),
            ("bus", None, "", "Bus stop 4 (Drop-off only for the Departures level)", None),
            ("bus_stop", Some("4"), "バス4番のりば", "Bus stop 4 (No boarding for Airport Departures)", None),
            ("bus", None, "", "Bus stop 4 (No boarding, use the next stop for pick-up)", None),
            ("bus", None, "", "Bus stop 4 (Drop-off only, use the next stop for pick-up)", None),
            // Reversed order, bare drop-off destinations, shared coordination, and prefix/suffix negation controls.
            ("bus", None, "", "Bus stop 4 (Pick-up is no longer permitted, drop-off only)", None),
            ("bus", None, "", "Bus stop 4 (For Airport Departures, drop-off only)", None),
            ("bus", None, "", "Bus stop 4 (Drop-off for Airport Departures)", None),
            ("bus", None, "", "Bus stop 4 (Use the next stop for pick-up, no boarding)", None),
            ("bus", None, "", "Bus stop 4 (Use the next stop for pick-up, drop-off only)", None),
            ("bus", None, "", "Bus stop 4 (Drop-off only, pick-up at stop 5)", None),
            ("bus", None, "", "Bus stop 4 (No drop-off or pick-up)", None),
            ("bus", None, "", "Bus stop 4 (Boarding and alighting are prohibited)", None),
            ("bus", None, "", "Bus stop 4 (Not for passenger pick-up)", None),
            ("bus", None, "", "Bus stop 4 (Drop-off and no pick-up)", None),
            ("bus", None, "", "Bus stop 4 (Drop-off no pick-up)", None),
            ("bus", None, "", "Bus stop 4 (For drop-off only for Airport Departures)", None),
            // Positive controls: "no longer" on non-service or drop-off, dual service with destination, reversed dual service, and for-service controls.
            ("bus", None, "", "Bus stop 4 (Boarding, no longer any need to reserve)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Boarding pass no longer required)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Drop-off is no longer allowed)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Pick-up only, drop-off is no longer permitted)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Drop-off is no longer permitted, pick-up only)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Pick-up and drop-off for Airport Departures)", Some("4")),
            ("bus", None, "", "Bus stop 4 (For Airport Departures, pick-up and drop-off)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Drop-off for Central Station, pick-up for Airport)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Pick-up for Airport, drop-off for Central Station)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Pick-up only, drop-off at stop 5)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Pick-up and no drop-off)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Pick-up no drop-off)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Not for alighting)", Some("4")),
            ("bus", None, "", "Bus stop 4 (For pick-up and drop-off only)", Some("4")),
            ("bus", None, "", "Bus stop 4 (For drop-off and pick-up only)", Some("4")),
            ("bus", None, "", "Bus stop 4 (No drop-off for Airport Departures)", Some("4")),
            ("bus", None, "", "Bus stop 4 for Lemon Drop Mall", Some("4")),
            ("bus", None, "", "Bus stop 4 (For Airport Departures)", Some("4")),
        ] {
            assert_eq!(boarding_code(kind, signage, ja, en).as_deref(), want, "{kind} {signage:?} {ja} / {en}");
        }
    }

    #[test]
    fn reordered_parenthesized_restrictions_and_slash_combined_services_classify_consistently() {
        for (kind, signage, ja, en, want) in [
            // All four destination/location permutations with parenthesized restrictions must veto regardless of order.
            ("bus_stop", Some("4"), "バス4番のりば", "Bus stop 4 at North Exit for Airport (No boarding)", None),
            ("bus_stop", Some("4"), "バス4番のりば", "Bus stop 4 for Airport (No boarding) at North Exit", None),
            ("bus_stop", Some("4"), "バス4番のりば", "Bus stop 4 for Airport (North Exit) (Drop-off only)", None),
            ("bus_stop", Some("4"), "バス4番のりば", "Bus stop 4 for Airport (Drop-off only) (North Exit)", None),
            ("bus_stop", Some("4"), "バス4番のりば", "Bus stop 4 for Airport (No boarding) (North Exit)", None),
            ("bus_stop", Some("4"), "バス4番のりば", "Bus stop 4 (Drop-off only) at North Exit", None),
            ("bus", None, "バス4番のりば（降車専用）（北口）", "", None),
            ("bus", None, "バス4番のりば（北口）（降車専用）", "", None),
            // Positive counterparts in the same destination/location orders stay stop 4.
            ("bus_stop", Some("4"), "バス4番のりば", "Bus stop 4 for Airport (Pick-up, no drop-off) at North Exit", Some("4")),
            ("bus_stop", Some("4"), "バス4番のりば", "Bus stop 4 for Airport (Pick-up/drop-off only) (North Exit)", Some("4")),
            ("bus", None, "", "Bus stop 4 (North Exit) (Pick-up, no drop-off)", Some("4")),
            ("bus", None, "バス4番のりば（乗降可）（北口）", "", Some("4")),
            // All three bilingual combined-service variants and slash/full-width pairs sharing "only" keep stop 4.
            ("bus_stop", Some("4"), "バス4番のりば（乗降可）", "Bus stop 4 (Pick-up and drop-off only)", Some("4")),
            ("bus_stop", Some("4"), "バス4番のりば（乗降可）", "Bus stop 4 (Pick-up/drop-off only)", Some("4")),
            ("bus_stop", Some("4"), "バス4番のりば（乗降可）", "Bus stop 4 (Drop-off/pick-up only)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Pick-up / Drop-off only)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Boarding/alighting only)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Pick-up／drop-off only)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Pick-up/drop-off only for Airport Departures)", Some("4")),
            ("bus", None, "", "Bus stop 4 (For pick-up/drop-off only)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Pick-up only / drop-off at stop 5)", Some("4")),
            // Redirects, denials, and destination-slash phrases must not group with drop-off only.
            ("bus", None, "", "Bus stop 4 (Drop-off only / pick-up at stop 5)", None),
            ("bus", None, "", "Bus stop 4 (No boarding / pick-up at stop 5)", None),
            ("bus", None, "", "Bus stop 4 (No boarding / drop-off only)", None),
            ("bus", None, "", "Bus stop 4 (Use next stop for pick-up / drop-off only)", None),
            ("bus", None, "", "Bus stop 4 (Airport Departures / Drop-off only)", None),
            // Number conflicts stay blank unless vetoed by an explicit restriction.
            ("bus_stop", Some("5"), "バス4番のりば", "Bus stop 4 at East Entrance (Pick-up, no drop-off)", Some("")),
            ("bus_stop", Some("5"), "バス4番のりば", "Bus stop 4 at East Entrance (Boarding is no longer permitted)", None),
        ] {
            assert_eq!(boarding_code(kind, signage, ja, en).as_deref(), want, "{kind} {signage:?} {ja} / {en}");
        }
    }

    #[test]
    fn restriction_boundaries_cover_for_to_lead_ins_spaced_hyphens_and_location_qualifiers() {
        for (kind, signage, ja, en, want) in [
            // Seven remaining frozen passenger-facing false stop signs must suppress boarding geometry.
            ("bus", None, "", "Bus stop 4 (For bus passenger drop-off only)", None),
            ("bus", None, "", "Bus stop 4 (For passengers to alight only)", None),
            ("bus", None, "", "Bus stop 4 (To alight only)", None),
            ("bus_stop", Some("4"), "バス4番のりば", "Bus stop 4 for passengers to alight only", None),
            ("bus", None, "", "Bus stop 4 for Airport - No boarding", None),
            ("bus", None, "", "Bus stop 4 for Airport - Drop-off only", None),
            ("bus", None, "", "Bus stop 4 (Drop-off only at Airport Departures)", None),
            // Matched boundary variants in the same rule families stay suppressed.
            ("bus", None, "", "Bus stop 4 (For bus passengers to alight only)", None),
            ("bus", None, "", "Bus stop 4 (Drop-off at Airport Departures)", None),
            ("bus", None, "", "Bus stop 4 (No boarding at Airport Departures)", None),
            ("bus", None, "", "Bus stop 4 (At Airport Departures, drop-off only)", None),
            ("bus_stop", Some("4"), "バス4番のりば", "Bus stop 4 for Airport - Drop-off only", None),
            ("bus", None, "", "Bus stop 4 (Not for bus passenger pick-up)", None),
            // Agreed positives: destinations, bare identifiers, combined services, no-drop-off, and intra-word hyphens.
            ("bus", None, "", "Bus stop 4 (For passengers to board only)", Some("4")),
            ("bus", None, "", "Bus stop 4 at Airport Departures", Some("4")),
            ("bus", None, "", "Bus stop 4 for Airport Departures", Some("4")),
            ("bus", None, "", "Bus stop 4 for Lemon Drop Mall", Some("4")),
            ("bus", None, "", "Bus stop 4 for Airport - Lemon Drop Mall", Some("4")),
            ("bus", None, "", "Bus stop 4 for Airport - Pick-up/drop-off only", Some("4")),
            ("bus", None, "", "Bus stop 4 for Airport - No drop-off", Some("4")),
            ("bus", None, "", "Bus stop 4 (Pick-up/drop-off only at Airport Departures)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Pick-up and drop-off at Airport Departures)", Some("4")),
            ("bus", None, "", "Bus stop 4 (No drop-off at Airport Departures)", Some("4")),
            ("bus", None, "", "Bus stop 4 (For bus passenger pick-up/drop-off only)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Not for bus passenger drop-off)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Not for passengers to alight)", Some("4")),
            ("bus", None, "", "Bus stop 4 (No-drop-off)", Some("4")),
            ("bus", None, "", "Bus stop 4 (No-boarding)", None),
            ("bus", None, "", "Bus stop 4-5", Some("")),
            ("bus", None, "", "Bus stop 4 (Pick-up/drop-off only)", Some("4")),
            ("bus", None, "", "Bus stop 4 (Drop-off only / pick-up at stop 5)", None),
            ("bus", None, "", "Bus stop 4 (Pick-up only / drop-off at stop 5)", Some("4")),
            ("bus", None, "", "Bus stop 4 near Ticket Booth (Pick-up, no drop-off)", None),
            ("bus_stop", Some("4"), "バス4番のりば", "Bus stop 4", Some("4")),
        ] {
            assert_eq!(boarding_code(kind, signage, ja, en).as_deref(), want, "{kind} {signage:?} {ja} / {en}");
        }
    }
}
