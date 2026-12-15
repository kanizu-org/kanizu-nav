//! Floor-local wayfinding geometry for boarding points. Package coordinates, never
//! label offsets or nearby graph nodes, locate the signs. Routes and picking stay
//! with the existing POIs. Authored artwork in a floor GLB replaces the sign and bay
//! of each stop it lists, on a mesh node or on any group node above it in the scene.

mod bays;
mod symbol;

use std::collections::{BTreeMap, BTreeSet};

use knz_core::package::levels::{GroupIdx, LevelIdx};
use knz_core::package::LoadedPackage;
use knz_core::search::category::PoiCategory;

use crate::glb::MeshPart;
use crate::math::Vec3;
use crate::mesh::{MeshChunk, TriSoup};

struct Stop {
    /// Every level a POI at this post is on: a post on a building boundary can
    /// be listed under each building's level.
    levels: BTreeSet<LevelIdx>,
    base: Vec3,
    code: String,
    /// The floor GLB already draws this stop. It still competes for bays.
    authored: bool,
}

/// POI ids of the stops a decoded floor's own artwork draws.
pub(super) fn authored(parts: &[MeshPart]) -> BTreeSet<String> {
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

/// Split off a trailing parenthesis. It qualifies a stop ("3番のりば(空港行)"), or
/// only locates the facility before it ("売店(バスのりば前)").
fn without_parenthesis(name: &str, is_stop: impl Fn(&str) -> bool) -> String {
    let Some((head, inner)) = parenthesis(name) else { return name.to_owned() };
    let head = head.trim_end();
    if is_stop(head) {
        head.to_owned()
    } else if head.ends_with("バス") || head.ends_with("BUS") {
        // "シャトルバス(3番のりば)": the parenthesis completes the label.
        format!("{head} {inner}")
    } else {
        head.to_owned()
    }
}

const JA_BOARDING: [&str; 6] = ["のりば", "乗り場", "乗場", "乗降場", "停留所", "バス停"];

/// Head nouns of facilities found at or beside a stop. Both languages put the head last.
const JA_FACILITY: [&str; 14] =
    ["待合室", "待合所", "待合スペース", "待合い室", "案内所", "券売機", "切符売場", "売店", "トイレ", "化粧室", "ロッカー", "窓口", "事務所", "カフェ"];
const EN_FACILITY: [&str; 24] = [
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
];

/// The name ends with a facility noun, ignoring a trailing number: "待合室B2".
fn japanese_facility(name: &str) -> bool {
    let name = name.trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c.is_whitespace());
    JA_FACILITY.iter().any(|f| name.ends_with(f))
}

/// The last word that is not a number is a facility noun: "waiting room 2". `normalize` capitalised only ASCII letters.
fn english_facility<'a>(words: impl DoubleEndedIterator<Item = &'a str>) -> bool {
    words.rev().find(|w| !bay_number(w)).is_some_and(|w| EN_FACILITY.contains(&w.replace('é', "E").as_str()))
}

fn english_words(text: &str) -> impl DoubleEndedIterator<Item = &str> {
    text.split(|c: char| c.is_ascii() && !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty())
}

/// A name whose head is a facility, or whose parenthesis names one, is not a stop,
/// even with an explicit stop type: "待合室", "売店(バスのりば前)", "バス4番のりば(待合室)".
fn other_if_facility(label: Label, head: &str, name: &str, facility: impl Fn(&str) -> bool) -> Label {
    match label {
        Label::Silent if facility(head) => Label::Other,
        Label::Stop(_) if parenthesis(name).is_some_and(|(_, inner)| facility(inner)) => Label::Other,
        label => label,
    }
}

fn japanese(name: &str) -> Label {
    let name = normalize(name);
    // A destination follows a colon: "3番のりば:空港".
    let name = name.split(':').next().unwrap_or_default().trim();
    let head = without_parenthesis(name, |head| matches!(japanese_label(head), Label::Stop(_)));
    other_if_facility(japanese_label(&head), &head, name, japanese_facility)
}

fn japanese_label(name: &str) -> Label {
    // The last boarding noun is the head of the name. "バス停留所" ends with 停留所, not バス停.
    let Some((at, token)) = JA_BOARDING.iter().filter_map(|t| Some((name.rfind(t)?, *t))).max_by_key(|(at, t)| (at + t.len(), t.len())) else {
        return Label::Silent;
    };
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

fn english(name: &str) -> Label {
    let name = normalize(name);
    let name = name.split(':').next().unwrap_or_default().trim();
    let head = without_parenthesis(name, |head| matches!(english_label(head), Label::Stop(_)));
    other_if_facility(english_label(&head), &head, name, |text| english_facility(english_words(text)))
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
        _ => false,
    };
    let Some(at) = (0..words.len()).rev().find(|&i| noun(i)) else { return Label::Silent };
    let head = if at > 0 && words[at - 1] == "BUS" { at - 1 } else { at };
    if head > 0 && EN_RELATIONAL.contains(&words[head - 1]) {
        return Label::Other;
    }
    let plural = words[at].ends_with('S');
    let mut after = &words[at + 1..];
    if let ["NO" | "NUMBER", rest @ ..] = after {
        after = rest;
    }
    let after = &after[..after.iter().position(|w| EN_DESTINATION.contains(w)).unwrap_or(after.len())];
    // "Bus stop 4 waiting room" names the room.
    if english_facility(after.iter().copied()) {
        return Label::Other;
    }
    let joins = |w: &str| matches!(w, "AND" | "OR" | "TO" | "&" | "-" | "/" | "+") || w.chars().all(joins_numbers);
    match after {
        [] => Label::Stop(Code::Unnumbered),
        [code] if bay_number(code) => Label::Stop(if plural { Code::Withheld } else { Code::Number((*code).to_owned()) }),
        // Text after the number qualifies the stop: "Bus stop 4 Airport Limousine".
        [code, rest @ ..] if bay_number(code) && !rest.iter().any(|w| bay_number(w) || joins(w)) => Label::Stop(Code::Number((*code).to_owned())),
        [code, ..] if bay_number(code) || code.split(joins_numbers).all(bay_number) => Label::Stop(Code::Withheld),
        _ => Label::Other,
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

fn stops(pkg: &LoadedPackage, group: GroupIdx, authored: &BTreeSet<String>) -> Vec<Stop> {
    // Several services, or the buildings either side of a boundary, may list
    // the same post. Do not print one service's number on a shared post if the
    // numbers conflict. The result must not depend on POI order.
    let mut by_position = BTreeMap::new();
    for poi in pkg.pois().all() {
        if poi.hidden || poi.category != PoiCategory::Bus || poi.lon_lat.is_none() || pkg.levels().get(poi.level).group != group {
            continue;
        }
        let Some(code) = boarding_code(&poi.category_raw, poi.signage_code.as_deref(), poi.name.ja(), poi.name.en()) else { continue };
        let base = Vec3::from_enu(poi.xyz);
        let key = poi.xyz.map(|v| (v * 100.0).round() as i32);
        let drawn = authored.contains(&poi.id);
        by_position
            .entry(key)
            .and_modify(|stop: &mut Stop| {
                if stop.code != code {
                    stop.code.clear();
                }
                stop.levels.insert(poi.level);
                stop.authored |= drawn;
                // Within the centimetre, the lowest-sorting position wins, in any order.
                let order = |v: Vec3| [v.x, v.y, v.z].map(f32::to_bits);
                if order(base) < order(stop.base) {
                    stop.base = base;
                }
            })
            .or_insert_with(|| Stop { levels: BTreeSet::from([poi.level]), base, code, authored: drawn });
        // Bound the cost of generated geometry even on a misclassified import.
        if by_position.len() > 512 {
            return Vec::new();
        }
    }
    by_position.into_values().collect()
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
        let path = &group.glb_path;
        let Ok(floor) = pkg.glb(path) else { continue };
        // A floor whose artwork cannot be read might already draw these bays.
        let Ok(authored) = crate::glb::authored_bus_stops(path, &floor.bytes[..floor.declared_len as usize]) else { continue };
        let stops = stops(pkg, i as GroupIdx, &authored.into_iter().collect());
        if !stops.iter().any(|s| !s.code.is_empty() && !s.authored) {
            continue;
        }
        for (idx, mut corners) in bays::outlines(pkg, &stops) {
            if stops[idx].authored {
                continue;
            }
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

pub(super) fn build(pkg: &LoadedPackage, group: GroupIdx, authored: &BTreeSet<String>) -> Vec<MeshChunk> {
    let stops = stops(pkg, group, authored);
    if stops.iter().all(|s| s.authored) {
        return Vec::new();
    }
    let ordinal = pkg.levels().get(pkg.levels().groups()[group as usize].canonical_level).ordinal;
    let on_terrain = pkg.manifest().entries.context_ground_glb.is_some() && street_ordinal(pkg) == Some(ordinal);
    let outlines = if on_terrain { BTreeMap::new() } else { bays::outlines(pkg, &stops) };
    // Local batches keep quantisation precise even for outlying stops.
    let mut tiles = BTreeMap::new();
    for (i, stop) in stops.iter().enumerate().filter(|(_, s)| !s.authored) {
        let key = ((stop.base.x / 128.0).floor() as i32, (stop.base.z / 128.0).floor() as i32);
        let mesh = tiles.entry(key).or_insert_with(TriSoup::new);
        symbol::sign(mesh, stop.base, &stop.code);
        if let Some(corners) = outlines.get(&i) {
            symbol::bay(mesh, *corners, &stop.code);
        }
    }
    let mut chunks: Vec<_> = tiles.into_values().flat_map(TriSoup::into_chunks).collect();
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
}
