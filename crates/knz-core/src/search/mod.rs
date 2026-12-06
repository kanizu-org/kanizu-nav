//! Bilingual POI search.
//!
//! Every searchable string is normalised once at load and laid end to end in
//! an arena. A query is then a single substring scan over that arena — a few
//! hundred kilobytes for a mega-hub — rather than one string search per
//! field, which keeps a keystroke well under the 2 ms budget.
//!
//! Scoring follows the web prototype: exact 100, prefix 80, substring 60,
//! typo-tolerant subsequence 25, scaled by a per-field weight, plus a small
//! priority bonus; results are ranked by relevance tier, then distance.

pub mod category;
pub mod normalize;

use serde::{Deserialize, Serialize};

use crate::package::levels::{LevelIdx, Levels};
use crate::package::manifest::Locale;
use crate::package::poi::{Poi, PoiIdx, PoiTable};
use crate::routing::graph::{ZoneIdx, UNPAID_ZONE};
use crate::routing::spatial::LevelScope;
use category::{PoiCategory, QuickChip, ACCESSIBLE_RESTROOM_SYNONYMS, WHEELCHAIR_SYNONYMS};
use normalize::{has_kana, kana_to_romaji, normalize, romaji_fold};

const SCORE_EXACT: f32 = 100.0;
const SCORE_PREFIX: f32 = 80.0;
const SCORE_SUBSTRING: f32 = 60.0;
const SCORE_FUZZY: f32 = 25.0;

const WEIGHT_NAME: f32 = 1.0;
const WEIGHT_ROMAJI: f32 = 0.9;
const WEIGHT_KEYWORD: f32 = 0.85;
const WEIGHT_CATEGORY: f32 = 0.7;

/// Shortest query the typo-tolerant pass accepts, and how many stray
/// characters it forgives.
const FUZZY_MIN_LEN: usize = 4;
const FUZZY_SLACK: usize = 2;

const PRIORITY_BONUS: f32 = 0.4;
const TIER_WIDTH: f32 = 12.0;
const FIELD_BREAK: char = '\n';

/// Normalised field texts, concatenated and separated by [`FIELD_BREAK`].
#[derive(Debug, Clone, Default)]
struct Arena {
    text: String,
    field_start: Vec<u32>,
    field_poi: Vec<PoiIdx>,
    field_weight: Vec<f32>,
}

impl Arena {
    fn push(&mut self, poi: PoiIdx, weight: f32, text: &str) {
        if text.is_empty() {
            return;
        }
        self.field_start.push(self.text.len() as u32);
        self.field_poi.push(poi);
        self.field_weight.push(weight);
        self.text.push_str(text);
        self.text.push(FIELD_BREAK);
    }

    fn field_bytes(&self, field: usize) -> &[u8] {
        let start = self.field_start[field] as usize;
        let end = self.field_start.get(field + 1).map_or(self.text.len(), |&next| next as usize) - 1;
        &self.text.as_bytes()[start..end]
    }

    /// Raises `best[poi]` for every field containing `needle`.
    fn scan(&self, needle: &str, scale: f32, best: &mut [f32]) {
        if needle.is_empty() {
            return;
        }
        for (at, _) in self.text.match_indices(needle) {
            let field = self.field_start.partition_point(|&start| start as usize <= at) - 1;
            let start = self.field_start[field] as usize;
            let len = self.field_bytes(field).len();
            let quality = match (at == start, at + needle.len() == start + len) {
                (true, true) => SCORE_EXACT,
                (true, false) => SCORE_PREFIX,
                _ => SCORE_SUBSTRING,
            };
            let score = quality * self.field_weight[field] * scale;
            let slot = &mut best[self.field_poi[field] as usize];
            if score > *slot {
                *slot = score;
            }
        }
    }

    /// Typo-tolerant pass for POIs nothing else matched.
    fn scan_fuzzy(&self, needle: &[u8], scale: f32, best: &mut [f32]) {
        for field in 0..self.field_start.len() {
            let poi = self.field_poi[field] as usize;
            if best[poi] > 0.0 {
                continue;
            }
            if subsequence(needle, self.field_bytes(field)) {
                best[poi] = SCORE_FUZZY * self.field_weight[field] * scale;
            }
        }
    }
}

/// The bytes of `needle` appear in order inside a window of `needle.len() +
/// FUZZY_SLACK` bytes of `text`: forgives a dropped or extra letter without
/// matching half the station.
fn subsequence(needle: &[u8], text: &[u8]) -> bool {
    let first = needle[0];
    let mut from = 0;
    while let Some(offset) = text[from..].iter().position(|&b| b == first) {
        let start = from + offset;
        let end = text.len().min(start + needle.len() + FUZZY_SLACK);
        let mut matched = 0;
        for &b in &text[start..end] {
            if b == needle[matched] {
                matched += 1;
                if matched == needle.len() {
                    return true;
                }
            }
        }
        from = start + 1;
    }
    false
}

/// One searchable term attached to a whole category.
#[derive(Debug, Clone)]
struct CategoryTerm {
    category: Option<PoiCategory>,
    /// Applies only to POIs asserting wheelchair access.
    accessible_only: bool,
    plain: String,
    romaji: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct SearchIndex {
    plain: Arena,
    romaji: Arena,
    category_terms: Vec<CategoryTerm>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Near {
    /// `(east, north, up)` metres in the package frame.
    pub xyz: [f32; 3],
    /// Drop POIs farther than this in a straight line.
    pub radius_m: Option<f32>,
}

/// Fare-zone filter for [`SearchQuery`]. When the active package defines no
/// fare zones (`pois.has_zones() == false`), this filter is a no-op.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaidFilter {
    #[default]
    All,
    Paid,
    Free,
}

#[derive(Debug, Clone)]
pub struct SearchQuery<'a> {
    pub text: &'a str,
    /// Language of the names shown to the user; selects `match_range_utf16`.
    pub locale: Locale,
    pub level: Option<LevelIdx>,
    pub level_scope: LevelScope,
    pub category: Option<PoiCategory>,
    /// Quick-chip filter (one of the 9 station quick-chips).
    pub chip: Option<QuickChip>,
    /// Keep only POIs in the station's main step-free area.
    pub step_free_only: bool,
    /// Keep only wheelchair-accessible POIs.
    pub accessible_only: bool,
    pub zone: Option<ZoneIdx>,
    /// Filter by paid vs free concourse when the package defines fare zones.
    pub paid: PaidFilter,
    pub near: Option<Near>,
    /// Network travel cost per graph node (see [`crate::routing::costs_from`]).
    /// Ranks by walking cost instead of straight-line distance.
    pub node_costs: Option<&'a [f32]>,
    pub include_hidden: bool,
    pub limit: usize,
}

impl<'a> SearchQuery<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            locale: Locale::Ja,
            level: None,
            level_scope: LevelScope::Floor,
            category: None,
            chip: None,
            step_free_only: false,
            accessible_only: false,
            zone: None,
            paid: PaidFilter::All,
            near: None,
            node_costs: None,
            include_hidden: false,
            limit: 50,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct SearchHit {
    pub poi: PoiIdx,
    pub score: f32,
    /// `[start, end)` of the literal query inside the displayed name, in
    /// UTF-16 code units of the lowercased name (what JS, Swift's `NSString`
    /// and Kotlin index by).
    pub match_range_utf16: Option<(u32, u32)>,
    /// Walking cost when `node_costs` is given, else straight-line metres
    /// from `near`.
    pub distance: Option<f32>,
}

fn utf16_len(text: &str) -> u32 {
    text.encode_utf16().count() as u32
}

fn literal_range(name: &str, query: &str) -> Option<(u32, u32)> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return None;
    }
    let haystack = name.to_lowercase();
    let at = haystack.find(&needle)?;
    let start = utf16_len(&haystack[..at]);
    Some((start, start + utf16_len(&needle)))
}

impl SearchIndex {
    pub(crate) fn build(pois: &PoiTable) -> Self {
        let mut index = Self::default();
        for (i, poi) in pois.all().iter().enumerate() {
            let i = i as PoiIdx;
            let mut add = |weight: f32, raw: &str| {
                let plain = normalize(raw);
                // The romaji arena holds romanised kana and Latin text in one
                // folded spelling, so kana queries reach Latin names and
                // loosely spelled Latin queries reach kana names.
                if let Some(romaji) = kana_to_romaji(&plain) {
                    index.romaji.push(i, weight * WEIGHT_ROMAJI, &romaji_fold(&romaji));
                } else if plain.is_ascii() {
                    index.romaji.push(i, weight * WEIGHT_ROMAJI, &romaji_fold(&plain));
                }
                index.plain.push(i, weight, &plain);
            };
            add(WEIGHT_NAME, &poi.name.ja);
            if poi.name.en != poi.name.ja {
                add(WEIGHT_NAME, &poi.name.en);
            }
            if let Some(kind) = &poi.kind {
                add(WEIGHT_CATEGORY, &kind.ja);
                if kind.en != kind.ja {
                    add(WEIGHT_CATEGORY, &kind.en);
                }
            }
            for keyword in &poi.keywords {
                add(WEIGHT_KEYWORD, keyword);
            }
        }

        let mut term = |category: Option<PoiCategory>, accessible_only: bool, raw: &str| {
            let plain = normalize(raw);
            let romaji = kana_to_romaji(&plain).map(|r| romaji_fold(&r));
            index.category_terms.push(CategoryTerm { category, accessible_only, plain, romaji });
        };
        for category in PoiCategory::ALL {
            for synonym in category.synonyms() {
                term(Some(category), false, synonym);
            }
        }
        for synonym in WHEELCHAIR_SYNONYMS {
            term(None, true, synonym);
        }
        for synonym in ACCESSIBLE_RESTROOM_SYNONYMS {
            term(Some(PoiCategory::Restroom), true, synonym);
        }
        index
    }

    /// Ranked hits for `query`. Text is optional: with a category, `near`,
    /// level or zone filter and empty text this lists everything that passes
    /// the filters, nearest first.
    pub fn search(&self, pois: &PoiTable, levels: &Levels, query: &SearchQuery) -> Vec<SearchHit> {
        let plain = normalize(query.text);
        let browsing = plain.is_empty();
        let has_zones = pois.has_zones();
        let paid_filter_active = has_zones && query.paid != PaidFilter::All;
        if browsing
            && query.category.is_none()
            && query.chip.is_none()
            && query.near.is_none()
            && query.level.is_none()
            && query.zone.is_none()
            && !paid_filter_active
        {
            return Vec::new();
        }

        let mut best = vec![0.0f32; pois.len()];
        if !browsing {
            // Latin input is also compared in folded-romaji space against
            // romanised kana; kana input is romanised first.
            let romaji = if has_kana(&plain) {
                kana_to_romaji(&plain).map(|r| romaji_fold(&r))
            } else {
                // Latin once macrons are folded away (`kōen`); kanji stay out.
                Some(romaji_fold(&plain)).filter(|folded| folded.is_ascii())
            };
            self.plain.scan(&plain, 1.0, &mut best);
            if let Some(romaji) = &romaji {
                self.romaji.scan(romaji, 1.0, &mut best);
            }

            let mut by_category = [0.0f32; PoiCategory::ALL.len()];
            let mut accessible_by_category = [0.0f32; PoiCategory::ALL.len()];
            let mut accessible_boost = 0.0f32;
            for term in &self.category_terms {
                let quality = term_quality(&plain, &term.plain).max(match (&romaji, &term.romaji) {
                    (Some(q), Some(t)) => term_quality(q, t) * WEIGHT_ROMAJI,
                    _ => 0.0,
                });
                let score = quality * WEIGHT_CATEGORY;
                match (term.category, term.accessible_only) {
                    (Some(category), false) => by_category[category as usize] = by_category[category as usize].max(score),
                    (Some(category), true) => accessible_by_category[category as usize] = accessible_by_category[category as usize].max(score),
                    // "Accessible" describes every kind of POI, so only a
                    // query that starts the word selects on it; a stray
                    // substring would light up the whole station.
                    (None, true) if quality >= SCORE_PREFIX * WEIGHT_ROMAJI => accessible_boost = accessible_boost.max(score),
                    (None, _) => {}
                }
            }
            for (slot, poi) in best.iter_mut().zip(pois.all()) {
                let category = poi.category as usize;
                let boost = by_category[category].max(if poi.accessible { accessible_by_category[category].max(accessible_boost) } else { 0.0 });
                if boost > *slot {
                    *slot = boost;
                }
            }

            if plain.is_ascii() && plain.len() >= FUZZY_MIN_LEN {
                self.plain.scan_fuzzy(plain.as_bytes(), 1.0, &mut best);
                if let Some(romaji) = romaji.as_deref().filter(|r| r.len() >= FUZZY_MIN_LEN) {
                    self.romaji.scan_fuzzy(romaji.as_bytes(), 1.0, &mut best);
                }
            }
        }

        let mut hits: Vec<SearchHit> = Vec::new();
        for (i, poi) in pois.all().iter().enumerate() {
            if (!browsing && best[i] <= 0.0) || !passes(poi, levels, has_zones, query) {
                continue;
            }
            let straight = query.near.map(|near| {
                let (dx, dy, dz) = (poi.xyz[0] - near.xyz[0], poi.xyz[1] - near.xyz[1], poi.xyz[2] - near.xyz[2]);
                (dx * dx + dy * dy + dz * dz).sqrt()
            });
            if let (Some(distance), Some(radius)) = (straight, query.near.and_then(|n| n.radius_m)) {
                if distance > radius {
                    continue;
                }
            }
            let distance = match query.node_costs {
                Some(costs) => costs.get(poi.node as usize).copied(),
                None => straight,
            };
            hits.push(SearchHit {
                poi: i as PoiIdx,
                score: best[i] + poi.priority * PRIORITY_BONUS,
                match_range_utf16: literal_range(poi.name.get(query.locale), query.text),
                distance,
            });
        }

        hits.sort_by(|a, b| {
            let tier = |hit: &SearchHit| (hit.score / TIER_WIDTH).round() as i32;
            tier(b)
                .cmp(&tier(a))
                // Within a relevance tier the closer POI wins; unknown distances go last.
                .then_with(|| a.distance.unwrap_or(f32::INFINITY).total_cmp(&b.distance.unwrap_or(f32::INFINITY)))
                .then_with(|| b.score.total_cmp(&a.score))
                .then_with(|| a.poi.cmp(&b.poi))
        });
        hits.truncate(query.limit);
        hits
    }
}

fn term_quality(query: &str, term: &str) -> f32 {
    if query.is_empty() || term.is_empty() {
        0.0
    } else if term == query {
        SCORE_EXACT
    } else if term.starts_with(query) {
        SCORE_PREFIX
    } else if term.contains(query) {
        SCORE_SUBSTRING
    } else if query.is_ascii() && query.len() >= FUZZY_MIN_LEN && subsequence(query.as_bytes(), term.as_bytes()) {
        SCORE_FUZZY
    } else {
        0.0
    }
}

fn passes(poi: &Poi, levels: &Levels, has_zones: bool, query: &SearchQuery) -> bool {
    if poi.hidden && !query.include_hidden {
        return false;
    }
    if let Some(level) = query.level {
        let same = match query.level_scope {
            LevelScope::Exact => poi.level == level,
            LevelScope::Floor => levels.same_floor(poi.level, level),
        };
        if !same {
            return false;
        }
    }
    let paid_ok = if !has_zones {
        true
    } else {
        match query.paid {
            PaidFilter::All => true,
            PaidFilter::Paid => poi.zone != UNPAID_ZONE,
            PaidFilter::Free => poi.zone == UNPAID_ZONE,
        }
    };
    query.category.is_none_or(|c| poi.category == c)
        && query.chip.is_none_or(|chip| chip.matches(poi))
        && (!query.step_free_only || poi.step_free_reachable)
        && (!query.accessible_only || poi.accessible)
        && query.zone.is_none_or(|z| poi.zone == z)
        && paid_ok
}
