//! Floor-local wayfinding geometry for boarding points. Package coordinates, never
//! label offsets or nearby graph nodes, locate the signs. Routes and picking stay
//! with the existing POIs. Authored artwork in a floor GLB replaces the sign and bay
//! of each stop it lists.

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
    level: LevelIdx,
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

// The broad "bus" category also includes ticket counters, waiting areas and
// shops. Require a boarding label or an explicit stop type. An authored
// signage code then numbers the stop, but cannot make one by itself.
fn boarding_code(kind: &str, signage: Option<&str>, ja: &str, en: &str) -> Option<String> {
    let named = named_code(kind, ja, en)?;
    Some(signage.map(|s| normalize(s.trim())).filter(|s| valid_code(s)).unwrap_or(named))
}

fn named_code(kind: &str, ja: &str, en: &str) -> Option<String> {
    let ja = normalize(ja);
    let name = ja.split(':').next()?.trim();
    // A parenthetical direction to a stop doesn't turn the host facility into one.
    let name = if name.ends_with(')') && name.split('(').next()?.ends_with("バス") { name.trim_end_matches(')') } else { name };
    for token in ["のりば", "乗り場", "乗場", "乗降場", "バス停"] {
        let Some((prefix, suffix)) = name.rsplit_once(token) else { continue };
        let suffix = suffix.trim();
        if !suffix.is_empty() {
            if bay_number(suffix) {
                return Some(suffix.to_owned());
            }
            continue;
        }
        let prefix = prefix.trim_end_matches('番').trim_end();
        let letters = prefix.trim_end_matches(|c: char| c.is_ascii_alphanumeric());
        let code = &prefix[letters.len()..];
        return Some(if bay_number(code) && !letters.ends_with(['・', '/', ',', '-']) { code.to_owned() } else { String::new() });
    }
    let english = normalize(en);
    let words: Vec<_> = english.split_whitespace().collect();
    let (label, code) = match words.split_last() {
        Some((last, rest)) if bay_number(last) => (rest, *last),
        _ => (words.as_slice(), ""),
    };
    // Only a stop label numbers the stop: in "Airport shuttle route 205" the number is a route.
    if label.ends_with(&["BUS", "STOP"]) || label.ends_with(&["BUS", "BAY"]) || label == ["BAY"] {
        return Some(code.to_owned());
    }
    // `.wheelchair` and other qualifiers follow the base category.
    let base = kind.split('.').next().unwrap_or_default().trim().to_ascii_lowercase();
    matches!(base.as_str(), "bus_stop" | "busstop").then(String::new)
}

fn stops(pkg: &LoadedPackage, group: GroupIdx, authored: &BTreeSet<String>) -> Vec<Stop> {
    // Several services may list the same post. Do not print one service's
    // number on a shared post if the numbers conflict.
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
                stop.authored |= drawn;
            })
            .or_insert(Stop { level: poi.level, base, code, authored: drawn });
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
    ground.extend(paint.into_chunks());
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
}
