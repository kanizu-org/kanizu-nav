//! Five-language station POI search (`ja`, `en`, `zh-Hant`, `zh-Hans`, `ko`).
//!
//! Every searchable string is normalised once at load and laid end to end in
//! compact arenas (plain + Han-folded, primary Hepburn romaji, degeminated
//! kana romaji skeleton, Hangul Jamo, and Hangul Choseong) plus a deduplicated
//! token dictionary for O(L) char-level OSA / Damerau-Levenshtein ED1 typo
//! recovery and a sorted designator table (`#plat:<n>`, `#exit:<code>`).
//!
//! Scoring: exact 100, prefix 80, substring 60, OSA-1 typo 30, scaled by a
//! per-field weight, plus soft floor/zone facet boosts and a small priority
//! bonus; results rank by relevance tier, fare-zone class, then distance (or
//! `ja-Hira` natural-numeric order when no position is known).

pub mod category;
pub mod han_fold;
pub mod normalize;

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::package::l10n::Lang;
use crate::package::levels::{LevelIdx, Levels};
use crate::package::poi::{Poi, PoiIdx, PoiTable};
use crate::routing::graph::{ZoneIdx, UNPAID_ZONE};
use crate::routing::spatial::LevelScope;
use crate::routing::walk::{PoiWalk, WalkTier};
use category::{PoiCategory, QuickChip, ACCESSIBLE_RESTROOM_SYNONYMS, DIAPER_SYNONYMS, OSTOMATE_SYNONYMS, WHEELCHAIR_SYNONYMS};
use normalize::{hangul_to_choseong, hangul_to_jamo, has_kana, is_choseong_query, kana_to_romaji, normalize, romaji_fold, romaji_skeleton, tokenize};

const SCORE_EXACT: f32 = 100.0;
const SCORE_PREFIX: f32 = 80.0;
const SCORE_SUBSTRING: f32 = 60.0;
const SCORE_TYPO: f32 = 30.0;

const WEIGHT_NAME: f32 = 1.0;
const WEIGHT_ROMAJI: f32 = 0.9;
const WEIGHT_SKELETON: f32 = 0.72;
const WEIGHT_JAMO: f32 = 0.85;
const WEIGHT_CHOSEONG: f32 = 0.75;
const WEIGHT_KEYWORD: f32 = 0.85;
const WEIGHT_CATEGORY: f32 = 0.7;

/// Soft facet boost (> `TIER_WIDTH`, so matching floor/zone rises cleanly
/// without hiding non-matching POIs such as `"Exit B1"` on 1F).
const FACET_BOOST: f32 = 20.0;

/// Shortest ASCII / non-ASCII query length eligible for OSA-1 typo matching.
const OSA_MIN_ASCII_LEN: usize = 4;
const OSA_MIN_CJK_LEN: usize = 3;
const OSA_MAX_TOKEN_LEN: usize = 24;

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
}

/// One deduplicated token in the OSA-1 vocabulary dictionary.
#[derive(Debug, Clone)]
struct VocabEntry {
    token: Box<str>,
    char_len: u8,
    first_byte: u8,
    last_byte: u8,
    ascii: bool,
    /// Range into [`VocabIndex::postings`].
    posting_start: u32,
    posting_len: u32,
    /// Optional category link when this token came from a category synonym.
    category: Option<PoiCategory>,
    accessible_only: bool,
}

/// Deduplicated vocabulary sorted by `(char_len, token)` for `< 80 µs` OSA-1
/// typo queries across all five scripts.
#[derive(Debug, Clone, Default)]
struct VocabIndex {
    entries: Vec<VocabEntry>,
    postings: Vec<(PoiIdx, f32)>,
    /// Start index in `entries` for each `char_len` in `0..=OSA_MAX_TOKEN_LEN + 1`.
    len_starts: [u32; OSA_MAX_TOKEN_LEN + 2],
}

impl VocabIndex {
    fn build(mut raw_poi: Vec<(String, PoiIdx, f32)>, raw_cat: Vec<(String, Option<PoiCategory>, bool)>) -> Self {
        // Combine into unified sorted list of tokens.
        enum Src {
            Poi(PoiIdx, f32),
            Cat(Option<PoiCategory>, bool),
        }
        let mut items: Vec<(u8, String, Src)> = Vec::with_capacity(raw_poi.len() + raw_cat.len());
        for (tok, poi, weight) in raw_poi.drain(..) {
            let clen = tok.chars().count();
            if (2..=OSA_MAX_TOKEN_LEN).contains(&clen) {
                items.push((clen as u8, tok, Src::Poi(poi, weight)));
            }
        }
        for (tok, cat, acc) in raw_cat {
            let clen = tok.chars().count();
            if (2..=OSA_MAX_TOKEN_LEN).contains(&clen) {
                items.push((clen as u8, tok, Src::Cat(cat, acc)));
            }
        }
        let src_key = |src: &Src| match *src {
            Src::Poi(poi, _) => (0u8, poi, 0u8),
            Src::Cat(cat, acc) => (1u8, u32::from(acc), cat.map_or(u8::MAX, |c| c as u8)),
        };
        crate::sort::shell_sort_by(&mut items, |a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| src_key(&a.2).cmp(&src_key(&b.2))));

        let mut entries: Vec<VocabEntry> = Vec::new();
        let mut postings: Vec<(PoiIdx, f32)> = Vec::new();
        let mut i = 0;
        while i < items.len() {
            let clen = items[i].0;
            let token = items[i].1.clone();
            let posting_start = postings.len() as u32;
            let mut cat_link: Option<(Option<PoiCategory>, bool)> = None;
            while i < items.len() && items[i].0 == clen && items[i].1 == token {
                match items[i].2 {
                    Src::Poi(poi, weight) => {
                        if let Some(last) = postings[posting_start as usize..].last_mut().filter(|p| p.0 == poi) {
                            if weight > last.1 {
                                last.1 = weight;
                            }
                        } else {
                            postings.push((poi, weight));
                        }
                    }
                    Src::Cat(cat, acc) => {
                        let replace = match cat_link {
                            None => true,
                            Some((prev_cat, prev_acc)) => (prev_acc && !acc) || (prev_cat.is_none() && cat.is_some() && !acc),
                        };
                        if replace {
                            cat_link = Some((cat, acc));
                        }
                    }
                }
                i += 1;
            }
            let posting_len = postings.len() as u32 - posting_start;
            let (category, accessible_only) = cat_link.unwrap_or((None, false));
            let bytes = token.as_bytes();
            let first_byte = bytes[0];
            let last_byte = bytes[bytes.len() - 1];
            let ascii = token.is_ascii();
            entries.push(VocabEntry {
                token: token.into_boxed_str(),
                char_len: clen,
                first_byte,
                last_byte,
                ascii,
                posting_start,
                posting_len,
                category,
                accessible_only,
            });
        }

        let mut len_starts = [entries.len() as u32; OSA_MAX_TOKEN_LEN + 2];
        let mut cur_len = 0usize;
        for (idx, e) in entries.iter().enumerate() {
            let l = usize::from(e.char_len).min(OSA_MAX_TOKEN_LEN);
            while cur_len <= l {
                len_starts[cur_len] = idx as u32;
                cur_len += 1;
            }
        }
        Self { entries, postings, len_starts }
    }

    /// Scans deduplicated tokens with `|tok_len - q_len| <= 1` using exact
    /// O(L) char-level OSA / Damerau-Levenshtein ED <= 1.
    fn scan_osa1(&self, query: &str, pois: &PoiTable, best: &mut [f32], named: &mut [bool]) {
        let q_ascii = query.is_ascii();
        let q_bytes = query.as_bytes();
        let q_len = if q_ascii { q_bytes.len() } else { query.chars().count() };
        let min_len = if q_ascii { OSA_MIN_ASCII_LEN } else { OSA_MIN_CJK_LEN };
        if q_len < min_len || q_len > OSA_MAX_TOKEN_LEN {
            return;
        }
        let q_first = q_bytes[0];
        let q_last = q_bytes[q_bytes.len() - 1];
        let q_chars: Vec<char> = if q_ascii { Vec::new() } else { query.chars().collect() };

        let lo = q_len.saturating_sub(1);
        let hi = (q_len + 1).min(OSA_MAX_TOKEN_LEN);
        let start = self.len_starts[lo] as usize;
        let end = self.len_starts[hi + 1] as usize;

        let mut by_cat = [false; PoiCategory::ALL.len()];
        let mut acc_by_cat = [false; PoiCategory::ALL.len()];
        let mut acc_any = false;
        let mut buf: Vec<char> = Vec::new();

        for entry in &self.entries[start..end] {
            // Exact necessary condition for OSA ED <= 1 on length >= 3:
            // at least one endpoint byte must match. Rejects >95% in 2 cycles.
            if entry.first_byte != q_first && entry.last_byte != q_last {
                continue;
            }
            let matched = if q_ascii && entry.ascii {
                osa_ed_le_1_bytes(q_bytes, entry.token.as_bytes())
            } else if q_ascii != entry.ascii {
                continue;
            } else {
                buf.clear();
                buf.extend(entry.token.chars());
                osa_ed_le_1(&q_chars, &buf)
            };
            if !matched {
                continue;
            }
            let p_start = entry.posting_start as usize;
            let p_end = p_start + entry.posting_len as usize;
            for &(poi, weight) in &self.postings[p_start..p_end] {
                let score = SCORE_TYPO * weight;
                let slot = &mut best[poi as usize];
                if score > *slot {
                    *slot = score;
                }
                named[poi as usize] = true;
            }
            if let Some(cat) = entry.category {
                if entry.accessible_only {
                    acc_by_cat[cat as usize] = true;
                } else {
                    by_cat[cat as usize] = true;
                }
            } else if entry.accessible_only {
                acc_any = true;
            }
        }

        let cat_score = SCORE_TYPO * WEIGHT_CATEGORY;
        if by_cat.iter().any(|&v| v) || acc_by_cat.iter().any(|&v| v) || acc_any {
            for (slot, poi) in best.iter_mut().zip(pois.all()) {
                let c = poi.category as usize;
                let hit = by_cat[c] || (poi.accessible && (acc_by_cat[c] || acc_any));
                if hit && cat_score > *slot {
                    *slot = cat_score;
                }
            }
        }
    }
}

/// Fast ASCII byte-slice OSA ED <= 1 (zero UTF-8 decoding, zero allocations).
#[inline]
fn osa_ed_le_1_bytes(a: &[u8], b: &[u8]) -> bool {
    let (la, lb) = (a.len(), b.len());
    if la.abs_diff(lb) > 1 {
        return false;
    }
    let min_l = la.min(lb);
    let mut p = 0;
    while p < min_l && a[p] == b[p] {
        p += 1;
    }
    if p == la && p == lb {
        return true;
    }
    if la == lb {
        a[p + 1..] == b[p + 1..] || (p + 1 < la && a[p] == b[p + 1] && a[p + 1] == b[p] && a[p + 2..] == b[p + 2..])
    } else if la > lb {
        a[p + 1..] == b[p..]
    } else {
        a[p..] == b[p + 1..]
    }
}

/// Exact O(L) Optimal String Alignment (Damerau-Levenshtein) distance <= 1 on
/// Unicode scalar values: handles 1 substitution, 1 insertion, 1 deletion, or
/// 1 adjacent transposition with zero allocations.
pub(crate) fn osa_ed_le_1(a: &[char], b: &[char]) -> bool {
    let (la, lb) = (a.len(), b.len());
    if la.abs_diff(lb) > 1 {
        return false;
    }
    let min_l = la.min(lb);
    let mut p = 0;
    while p < min_l && a[p] == b[p] {
        p += 1;
    }
    if p == la && p == lb {
        return true;
    }
    if la == lb {
        // 1 substitution at `p`, OR 1 adjacent transposition at `(p, p + 1)`.
        a[p + 1..] == b[p + 1..] || (p + 1 < la && a[p] == b[p + 1] && a[p + 1] == b[p] && a[p + 2..] == b[p + 2..])
    } else if la > lb {
        // 1 deletion from `a` at `p`.
        a[p + 1..] == b[p..]
    } else {
        // 1 insertion into `a` at `p`.
        a[p..] == b[p + 1..]
    }
}

/// One searchable term attached to a whole category.
#[derive(Debug, Clone)]
struct CategoryTerm {
    category: Option<PoiCategory>,
    /// Applies only to POIs asserting wheelchair access.
    accessible_only: bool,
    plain: String,
    romaji: Option<String>,
    romaji_skeleton: Option<String>,
    jamo: Option<String>,
    choseong: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct SearchIndex {
    plain: Arena,
    romaji: Arena,
    romaji_skeleton: Arena,
    jamo: Arena,
    choseong: Arena,
    vocab: VocabIndex,
    /// Sorted `(designator_key, poi_idx)` pairs (`#plat:3`, `#exit:a1`, …).
    designators: Vec<(Box<str>, PoiIdx)>,
    /// Pre-folded `ja-Hira` / hiragana sort key per POI (zero-alloc no-position sort).
    ja_sort_keys: Vec<Box<str>>,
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
    /// Language of the names shown to the user; selects `match_range_utf16` and no-position sort.
    pub lang: Lang,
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
    /// Walk to every POI (see [`crate::routing::walk::poi_walks`]). Takes
    /// precedence over `node_costs`: ranks same-zone POIs ahead of those
    /// behind a fare gate, then by real walking seconds.
    pub walks: Option<&'a [PoiWalk]>,
    pub include_hidden: bool,
    pub limit: usize,
}

impl<'a> SearchQuery<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            lang: Lang::Ja,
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
            walks: None,
            include_hidden: false,
            limit: 50,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SearchHit {
    pub poi: PoiIdx,
    pub score: f32,
    /// `[start, end)` of the literal query inside the displayed name, in
    /// UTF-16 code units of the lowercased name (what JS, Swift's `NSString`
    /// and Kotlin index by).
    pub match_range_utf16: Option<(u32, u32)>,
    /// Walking cost when `node_costs` is given, else straight-line metres
    /// from `near`. With `walks`, real walking seconds.
    pub distance: Option<f32>,
    /// The POI's walk, when the query carried `walks`.
    pub walk: Option<PoiWalk>,
    /// Matched by its own name or keywords, not only by its category.
    pub name_match: bool,
}

/// Rank class of a walk: in-zone amenities behind a fare gate sort after
/// every same-zone one; places travellers cross gates for do not.
fn walk_class(poi: &Poi, walk: &PoiWalk) -> u8 {
    match walk.tier {
        WalkTier::Unreachable => 2,
        WalkTier::SameZone => 0,
        _ if poi.category.is_gate_boundary() => 0,
        _ => 1,
    }
}

/// A zero-result search, and what one tap would show instead.
///
/// ADR-05: never suggests dropping `step_free_only` or `accessible_only`.
/// Every counterfactual keeps both, so a wheelchair user is never offered
/// a place they cannot reach or use.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EmptyRecovery {
    /// The other side of the fare gates has `count` matches.
    pub other_zone: Option<(PaidFilter, usize, Option<f32>)>,
    /// Other floors have `count` matches; the best one's level.
    pub other_floors: Option<(usize, LevelIdx, Option<f32>)>,
    /// Chips with matches, when the text itself found nothing.
    pub suggested_chips: Vec<QuickChip>,
}

impl EmptyRecovery {
    pub fn is_empty(&self) -> bool {
        self.other_zone.is_none() && self.other_floors.is_none() && self.suggested_chips.is_empty()
    }
}

/// A category or quick-chip completion for `search.complete`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Completion {
    pub chip: Option<QuickChip>,
    pub category: Option<PoiCategory>,
    pub score: f32,
    /// Visible POIs it selects.
    pub count: usize,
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

// ---- Designator extraction (`#plat:<n>`, `#exit:<code>`) -------------------

fn is_platform_text(norm: &str) -> bool {
    norm.contains("番线")
        || norm.contains("ほむ")
        || norm.contains("のりば")
        || norm.contains("platform")
        || norm.contains("track")
        || norm.contains("月台")
        || norm.contains("站台")
        || norm.contains("승강장")
        || norm.contains("플랫폼")
}

fn is_exit_text(norm: &str) -> bool {
    norm.contains("出口") || norm.contains("出入口") || norm.ends_with('口') || norm.contains("exit") || norm.contains("출구")
}

/// Extracts digit runs from `text` preserving boundaries (`"3・4番線"` → `["3", "4"]`).
fn extract_digit_runs(raw: &str, out: &mut Vec<String>) {
    let mut cur = String::new();
    for c in raw.nfkc() {
        if c.is_ascii_digit() {
            cur.push(c);
        } else if !cur.is_empty() {
            let trimmed = cur.trim_start_matches('0');
            out.push(if trimmed.is_empty() { "0".to_owned() } else { trimmed.to_owned() });
            cur.clear();
        }
    }
    if !cur.is_empty() {
        let trimmed = cur.trim_start_matches('0');
        out.push(if trimmed.is_empty() { "0".to_owned() } else { trimmed.to_owned() });
    }
}

/// Extracts short alphanumeric exit codes (like `a1`, `b2`, `c12`, `east2`)
/// from an exit name or signage code.
fn extract_exit_codes(raw: &str, out: &mut Vec<String>) {
    let mut toks = tokenize(raw);
    for tok in toks.drain(..) {
        // Strip trailing "出口" / "出入口" / "口" / "출구" attached to a short code (`a1出口` → `a1`).
        let stripped = tok
            .strip_suffix("出入口")
            .or_else(|| tok.strip_suffix("出口"))
            .or_else(|| tok.strip_suffix('口'))
            .or_else(|| tok.strip_suffix("출구"))
            .unwrap_or(&tok);
        if stripped.is_empty() || matches!(stripped, "exit" | "entrance" | "gate") {
            continue;
        }
        // Short alphanumeric code (`a1`, `b12`, `e2`, `1`, `3a`) or cardinal (`east`, `west`, `north`, `south`).
        let is_short_code =
            stripped.len() <= 5 && stripped.is_ascii() && stripped.chars().all(|c| c.is_ascii_alphanumeric()) && stripped.chars().any(|c| c.is_ascii_digit());
        if is_short_code {
            out.push(stripped.to_owned());
        }
    }
}

fn push_poi_designators(poi: &Poi, idx: PoiIdx, out: &mut Vec<(Box<str>, PoiIdx)>) {
    let mut nums = Vec::new();
    let mut exits = Vec::new();
    let mut consider = |raw: &str| {
        let norm = normalize(raw);
        if poi.category == PoiCategory::Platform || is_platform_text(&norm) {
            extract_digit_runs(raw, &mut nums);
        }
        if poi.category == PoiCategory::Exit || is_exit_text(&norm) {
            extract_exit_codes(raw, &mut exits);
        }
    };
    for text in poi.name.texts() {
        consider(text);
    }
    if let Some(short) = &poi.short_name {
        for text in short.texts() {
            consider(text);
        }
    }
    if let Some(code) = &poi.signage_code {
        let norm_code = normalize(code);
        if !norm_code.is_empty() {
            if poi.category == PoiCategory::Exit {
                exits.push(norm_code);
            } else if poi.category == PoiCategory::Platform {
                extract_digit_runs(code, &mut nums);
            }
        }
    }
    for n in nums {
        out.push((format!("#plat:{n}").into_boxed_str(), idx));
    }
    for c in exits {
        out.push((format!("#exit:{c}").into_boxed_str(), idx));
    }
}

/// Parses a query's explicit (`#plat:3`, `#exit:a1`) or implicit (`3番線`,
/// `platform 3`, `A1出口`, `exit a1`) designator keys.
fn query_designators(raw: &str) -> Vec<String> {
    let mut keys = Vec::new();
    // Explicit `#plat:<n>` / `#exit:<code>` tokens.
    for word in raw.split_whitespace() {
        let lower = word.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("#plat:") {
            let clean: String = rest.nfkc().filter(char::is_ascii_digit).collect();
            if !clean.is_empty() {
                let trimmed = clean.trim_start_matches('0');
                keys.push(format!("#plat:{}", if trimmed.is_empty() { "0" } else { trimmed }));
            }
        } else if let Some(rest) = lower.strip_prefix("#exit:") {
            let clean = normalize(rest);
            if !clean.is_empty() {
                keys.push(format!("#exit:{clean}"));
            }
        }
    }
    if !keys.is_empty() {
        return keys;
    }
    // Implicit platform/exit designators in natural queries (`"3番線"`, `"platform 3"`, `"exit a1"`).
    let norm = normalize(raw);
    if is_platform_text(&norm) {
        let mut nums = Vec::new();
        extract_digit_runs(raw, &mut nums);
        for n in nums {
            keys.push(format!("#plat:{n}"));
        }
    }
    if is_exit_text(&norm) {
        let mut exits = Vec::new();
        extract_exit_codes(raw, &mut exits);
        for c in exits {
            keys.push(format!("#exit:{c}"));
        }
    }
    keys
}

// ---- Multi-token soft floor & zone facets ----------------------------------

#[derive(Debug, Default)]
struct ParsedFacets {
    floor: Option<LevelIdx>,
    paid: Option<PaidFilter>,
    accessible: bool,
    content_tokens: Vec<String>,
}

/// Canonicalises a floor label (`"B1F"`, `"b1"`, `"地下1階"`, `"지하1층"`,
/// `"1F"`, `"1階"`, `"1층"`, `"1层"`, `"M2F"`, `"m2"`) so floor facets match
/// package `Level::short_name` across all five languages.
fn floor_key(raw: &str) -> Option<String> {
    let norm = normalize(raw);
    if norm.is_empty() {
        return None;
    }
    // Explicit basement prefixes: 地下1階 / 地下1层 / 지하1층 / b1 / b1f
    let basement_body = norm.strip_prefix("地下").or_else(|| norm.strip_prefix("지하")).or_else(|| norm.strip_prefix('b'));
    if let Some(rest) = basement_body {
        let digits = rest
            .strip_suffix('f')
            .or_else(|| rest.strip_suffix('阶'))
            .or_else(|| rest.strip_suffix('层'))
            .or_else(|| rest.strip_suffix('층'))
            .or_else(|| rest.strip_suffix('楼'))
            .unwrap_or(rest);
        if !digits.is_empty() && digits.len() <= 2 && digits.chars().all(|c| c.is_ascii_digit()) {
            return Some(format!("b{digits}"));
        }
    }
    // Mezzanine: m2 / m2f / mb1 / mb1f
    if let Some(rest) = norm.strip_prefix('m') {
        let body = rest.strip_suffix('f').unwrap_or(rest);
        let (sub, digits) = match body.strip_prefix('b') {
            Some(d) => ("mb", d),
            None => ("m", body),
        };
        if !digits.is_empty() && digits.len() <= 2 && digits.chars().all(|c| c.is_ascii_digit()) {
            return Some(format!("{sub}{digits}"));
        }
    }
    // Above-ground: 1f / 2f / 1階 / 2층 / 2层 / 2楼 (must carry a floor suffix so plain `"2"` stays a platform number!)
    let above = norm
        .strip_suffix('f')
        .or_else(|| norm.strip_suffix('阶'))
        .or_else(|| norm.strip_suffix('层'))
        .or_else(|| norm.strip_suffix('층'))
        .or_else(|| norm.strip_suffix('楼'));
    if let Some(digits) = above {
        if !digits.is_empty() && digits.len() <= 2 && digits.chars().all(|c| c.is_ascii_digit()) {
            return Some(format!("{digits}f"));
        }
    }
    None
}

fn match_level_facet(token: &str, levels: &Levels) -> Option<LevelIdx> {
    let key = floor_key(token)?;
    for (idx, level) in levels.all().iter().enumerate() {
        if floor_key(&level.short_name).as_deref() == Some(key.as_str()) {
            return Some(idx as LevelIdx);
        }
    }
    None
}

fn parse_multi_token_facets(raw: &str, levels: &Levels) -> Option<ParsedFacets> {
    let raw_words: Vec<&str> = raw.split_whitespace().collect();
    if raw_words.len() < 2 {
        return None;
    }
    let mut facets = ParsedFacets::default();
    for word in raw_words {
        if word.starts_with('#') {
            continue;
        }
        let norm = normalize(word);
        if norm.is_empty() {
            continue;
        }
        if facets.floor.is_none() {
            if let Some(lvl) = match_level_facet(&norm, levels) {
                facets.floor = Some(lvl);
                continue;
            }
        }
        match norm.as_str() {
            "inside" | "paid" | "改札内" | "闸内" | "개찰구안" => {
                facets.paid = Some(PaidFilter::Paid);
                continue;
            }
            "outside" | "free" | "unpaid" | "改札外" | "闸外" | "개찰구밖" => {
                facets.paid = Some(PaidFilter::Free);
                continue;
            }
            "wheelchair" | "accessible" | "barrierfree" | "ばりあふり" | "车いす" | "车椅子" | "轮椅" | "无障碍" | "휠체어" | "무장애" => {
                facets.accessible = true;
                continue;
            }
            _ => {}
        }
        facets.content_tokens.push(word.to_owned());
    }
    Some(facets)
}

// ---- `ja-Hira` natural-numeric no-position sort ----------------------------

/// Folds a single sort-key character: katakana → hiragana, ASCII/fullwidth
/// digits → ASCII digits, ASCII letters → lowercase. Zero heap allocations.
#[inline]
fn fold_sort_char(c: char) -> char {
    match c {
        'A'..='Z' => c.to_ascii_lowercase(),
        'ァ'..='ヶ' | 'ヽ' | 'ヾ' => char::from_u32(c as u32 - 0x60).unwrap_or(c),
        '０'..='９' => char::from_u32('0' as u32 + (c as u32 - '０' as u32)).unwrap_or(c),
        'Ａ'..='Ｚ' => char::from_u32('a' as u32 + (c as u32 - 'Ａ' as u32)).unwrap_or(c),
        'ａ'..='ｚ' => char::from_u32('a' as u32 + (c as u32 - 'ａ' as u32)).unwrap_or(c),
        other => other,
    }
}

/// Zero-allocation natural-numeric comparator: numeric runs compare by integer
/// value (`2番線` before `10番線`), katakana folds to hiragana so Gojūon order agrees.
pub(crate) fn cmp_natural(a: &str, b: &str) -> Ordering {
    let mut ai = a.chars().map(fold_sort_char).peekable();
    let mut bi = b.chars().map(fold_sort_char).peekable();
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(ca), Some(cb)) if ca.is_ascii_digit() && cb.is_ascii_digit() => {
                let (mut va, mut la) = (0u64, 0usize);
                while let Some(&d) = ai.peek().filter(|c| c.is_ascii_digit()) {
                    va = va.saturating_mul(10).saturating_add(u64::from(d as u8 - b'0'));
                    la += 1;
                    ai.next();
                }
                let (mut vb, mut lb) = (0u64, 0usize);
                while let Some(&d) = bi.peek().filter(|c| c.is_ascii_digit()) {
                    vb = vb.saturating_mul(10).saturating_add(u64::from(d as u8 - b'0'));
                    lb += 1;
                    bi.next();
                }
                match va.cmp(&vb).then_with(|| la.cmp(&lb)) {
                    Ordering::Equal => continue,
                    ord => return ord,
                }
            }
            (Some(ca), Some(cb)) => {
                ai.next();
                bi.next();
                match ca.cmp(&cb) {
                    Ordering::Equal => continue,
                    ord => return ord,
                }
            }
        }
    }
}

fn prefold_sort_key(text: &str) -> Box<str> {
    let folded: String = text.nfkc().flat_map(char::to_lowercase).map(fold_sort_char).collect();
    folded.into_boxed_str()
}

// ---- SearchIndex -----------------------------------------------------------

impl SearchIndex {
    #[inline(never)]
    fn add_poi_text(&mut self, raw_vocab_poi: &mut Vec<(String, PoiIdx, f32)>, i: PoiIdx, weight: f32, raw: &str) {
        let plain = normalize(raw);
        if plain.is_empty() {
            return;
        }
        // Dual romaji streams:
        // - Primary `romaji` preserves consonant gemination (`kitte` != `kite`, `"access"` stays `"access"`).
        // - Secondary `romaji_skeleton` degeminates kana-derived romaji (`koinrokka` -> `koinroka`).
        if let Some(romaji) = kana_to_romaji(&plain) {
            let folded = romaji_fold(&romaji);
            let skel = romaji_skeleton(&folded);
            self.romaji.push(i, weight * WEIGHT_ROMAJI, &folded);
            raw_vocab_poi.push((folded.clone(), i, weight * WEIGHT_ROMAJI));
            if skel != folded {
                self.romaji_skeleton.push(i, weight * WEIGHT_SKELETON, &skel);
                raw_vocab_poi.push((skel, i, weight * WEIGHT_SKELETON));
            }
        } else if plain.is_ascii() {
            let folded = romaji_fold(&plain);
            self.romaji.push(i, weight * WEIGHT_ROMAJI, &folded);
        }
        // Korean Hangul Jamo (full compound vowel/coda) + Choseong streams.
        if let Some(jamo) = hangul_to_jamo(&plain) {
            self.jamo.push(i, weight * WEIGHT_JAMO, &jamo);
        }
        if let Some(cho) = hangul_to_choseong(&plain) {
            self.choseong.push(i, weight * WEIGHT_CHOSEONG, &cho);
        }
        self.plain.push(i, weight, &plain);
        raw_vocab_poi.push((plain, i, weight));
        for tok in tokenize(raw) {
            if let Some(r) = kana_to_romaji(&tok) {
                let f = romaji_fold(&r);
                let s = romaji_skeleton(&f);
                if s != f {
                    raw_vocab_poi.push((s, i, weight * WEIGHT_SKELETON));
                }
                raw_vocab_poi.push((f, i, weight * WEIGHT_ROMAJI));
            }
            raw_vocab_poi.push((tok, i, weight));
        }
    }

    #[inline(never)]
    fn add_category_term(
        &mut self,
        raw_vocab_cat: &mut Vec<(String, Option<PoiCategory>, bool)>,
        category: Option<PoiCategory>,
        accessible_only: bool,
        raw: &str,
    ) {
        let plain = normalize(raw);
        let romaji = if let Some(r) = kana_to_romaji(&plain) {
            Some(romaji_fold(&r))
        } else if plain.is_ascii() {
            Some(romaji_fold(&plain))
        } else {
            None
        };
        let romaji_skel = kana_to_romaji(&plain).map(|r| romaji_skeleton(&romaji_fold(&r))).filter(|s| Some(s.as_str()) != romaji.as_deref());
        let jamo = hangul_to_jamo(&plain);
        let choseong = hangul_to_choseong(&plain);
        raw_vocab_cat.push((plain.clone(), category, accessible_only));
        if let Some(r) = &romaji {
            raw_vocab_cat.push((r.clone(), category, accessible_only));
        }
        if let Some(s) = &romaji_skel {
            raw_vocab_cat.push((s.clone(), category, accessible_only));
        }
        if !accessible_only {
            for tok in tokenize(raw) {
                raw_vocab_cat.push((tok, category, false));
            }
        }
        self.category_terms.push(CategoryTerm { category, accessible_only, plain, romaji, romaji_skeleton: romaji_skel, jamo, choseong });
    }

    pub(crate) fn build(pois: &PoiTable) -> Self {
        const RESTROOM_TAG_SYNONYMS: [(&[&str], &[&str]); 2] =
            [(&["ostomate", "おすとめいと"], OSTOMATE_SYNONYMS), (&["diaper", "baby", "nursing", "おむつ", "べび", "授乳"], DIAPER_SYNONYMS)];

        let mut index = Self::default();
        let mut raw_vocab_poi: Vec<(String, PoiIdx, f32)> = Vec::new();
        let mut raw_vocab_cat: Vec<(String, Option<PoiCategory>, bool)> = Vec::new();
        let mut designators: Vec<(Box<str>, PoiIdx)> = Vec::new();
        index.ja_sort_keys = Vec::with_capacity(pois.len());

        for (i, poi) in pois.all().iter().enumerate() {
            index.ja_sort_keys.push(prefold_sort_key(poi.name.reading().unwrap_or_else(|| poi.name.ja())));
            let i = i as PoiIdx;
            // Every language the package names the POI in, and its reading.
            for text in poi.name.texts() {
                index.add_poi_text(&mut raw_vocab_poi, i, WEIGHT_NAME, text);
            }
            if let Some(short) = &poi.short_name {
                for text in short.texts().filter(|t| !poi.name.texts().any(|n| n == *t)) {
                    index.add_poi_text(&mut raw_vocab_poi, i, WEIGHT_NAME, text);
                }
            }
            if let Some(kind) = &poi.kind {
                for text in kind.texts() {
                    index.add_poi_text(&mut raw_vocab_poi, i, WEIGHT_CATEGORY, text);
                }
            }
            for reading in &poi.readings {
                index.add_poi_text(&mut raw_vocab_poi, i, WEIGHT_KEYWORD, reading);
            }
            for keyword in &poi.keywords {
                index.add_poi_text(&mut raw_vocab_poi, i, WEIGHT_KEYWORD, keyword);
            }
            if poi.category == PoiCategory::Restroom {
                for &(needles, synonyms) in &RESTROOM_TAG_SYNONYMS {
                    if poi_has_any_tag(poi, needles) {
                        for synonym in synonyms {
                            index.add_poi_text(&mut raw_vocab_poi, i, WEIGHT_KEYWORD, synonym);
                        }
                    }
                }
            }
            push_poi_designators(poi, i, &mut designators);
        }

        for category in PoiCategory::ALL {
            for synonym in category.synonyms() {
                index.add_category_term(&mut raw_vocab_cat, Some(category), false, synonym);
            }
        }
        for synonym in WHEELCHAIR_SYNONYMS {
            index.add_category_term(&mut raw_vocab_cat, None, true, synonym);
        }
        for synonym in ACCESSIBLE_RESTROOM_SYNONYMS {
            index.add_category_term(&mut raw_vocab_cat, Some(PoiCategory::Restroom), true, synonym);
        }

        crate::sort::shell_sort(&mut designators);
        designators.dedup();
        index.designators = designators;
        index.vocab = VocabIndex::build(raw_vocab_poi, raw_vocab_cat);
        index
    }

    fn scan_designators(&self, keys: &[String], best: &mut [f32]) {
        for key in keys {
            let start = self.designators.partition_point(|(k, _)| k.as_ref() < key.as_str());
            for (k, poi) in &self.designators[start..] {
                if k.as_ref() != key.as_str() {
                    break;
                }
                let score = SCORE_EXACT * WEIGHT_NAME;
                let slot = &mut best[*poi as usize];
                if score > *slot {
                    *slot = score;
                }
            }
        }
    }

    /// Scores a single text query (plain, dual romaji, Hangul Jamo/Choseong,
    /// category synonyms, designators, and OSA-1 vocab fallback).
    fn score_phrase(&self, raw: &str, pois: &PoiTable, best: &mut [f32], named: &mut [bool]) {
        let plain = normalize(raw);
        if plain.is_empty() {
            return;
        }
        let desigs = query_designators(raw);
        if !desigs.is_empty() {
            self.scan_designators(&desigs, best);
        }

        let romaji =
            if has_kana(&plain) { kana_to_romaji(&plain).map(|r| romaji_fold(&r)) } else { Some(romaji_fold(&plain)).filter(|folded| folded.is_ascii()) };
        let romaji_skel = romaji.as_deref().map(romaji_skeleton);
        let choseong_only = is_choseong_query(&plain);
        let jamo = (!choseong_only).then(|| hangul_to_jamo(&plain)).flatten();

        // Explicit `#plat:...` / `#exit:...` queries rely strictly on designators.
        let trimmed = raw.trim();
        let explicit_desig = trimmed.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("#plat:") || p.eq_ignore_ascii_case("#exit:"));
        if !explicit_desig {
            self.plain.scan(&plain, 1.0, best);
            if let Some(r) = &romaji {
                self.romaji.scan(r, 1.0, best);
                if let Some(s) = &romaji_skel {
                    self.romaji_skeleton.scan(s, 1.0, best);
                }
            }
            if choseong_only {
                self.choseong.scan(&plain, 1.0, best);
            } else if let Some(j) = &jamo {
                self.jamo.scan(j, 1.0, best);
            }
        }
        for (n, &s) in named.iter_mut().zip(best.iter()) {
            if s > 0.0 {
                *n = true;
            }
        }

        if !explicit_desig {
            let mut by_category = [0.0f32; PoiCategory::ALL.len()];
            let mut accessible_by_category = [0.0f32; PoiCategory::ALL.len()];
            let mut accessible_boost = 0.0f32;
            for term in &self.category_terms {
                let mut quality = term_quality(&plain, &term.plain);
                if let (Some(q), Some(t)) = (&romaji, &term.romaji) {
                    quality = quality.max(term_quality(q, t) * WEIGHT_ROMAJI);
                }
                if let (Some(q), Some(t)) = (&romaji_skel, &term.romaji_skeleton) {
                    quality = quality.max(term_quality(q, t) * WEIGHT_SKELETON);
                }
                if choseong_only {
                    if let Some(t) = &term.choseong {
                        quality = quality.max(term_quality(&plain, t) * WEIGHT_CHOSEONG);
                    }
                } else if let (Some(q), Some(t)) = (&jamo, &term.jamo) {
                    quality = quality.max(term_quality(q, t) * WEIGHT_JAMO);
                }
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

            // Char-level OSA-1 typo recovery over the deduplicated vocab dictionary.
            let any_hit = best.iter().any(|&s| s > 0.0);
            if !any_hit && !choseong_only {
                self.vocab.scan_osa1(&plain, pois, best, named);
                if let Some(r) = romaji.as_deref().filter(|r| *r != plain.as_str()) {
                    self.vocab.scan_osa1(r, pois, best, named);
                }
                if let Some(s) = romaji_skel.as_deref().filter(|s| *s != plain.as_str() && Some(*s) != romaji.as_deref()) {
                    self.vocab.scan_osa1(s, pois, best, named);
                }
            }
        }
    }

    /// Ranked hits for `query`. Text is optional: with a category, `near`,
    /// level or zone filter and empty text this lists everything that passes
    /// the filters, nearest first (or `ja-Hira` natural-numeric order when no
    /// position is known).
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
        let mut named = vec![false; pois.len()];
        let mut category_only: Vec<bool> = Vec::new();
        if !browsing {
            // 1. Score the full query first (so `"Exit B1"` or `"coin locker"`
            //    gets exact/prefix credit directly).
            self.score_phrase(query.text, pois, &mut best, &mut named);

            // 2. Multi-token soft floor/zone/accessibility facets & AND-token scoring.
            // Only split into per-token matching when a soft facet was recognized OR
            // the whole query had no direct hits (avoiding splitting spaced-out kana
            // like `"ト イ レ"` into single-character noise).
            if let Some(facets) = parse_multi_token_facets(query.text, levels) {
                let has_facet = facets.floor.is_some() || facets.paid.is_some() || facets.accessible;
                let whole_matched = best.iter().any(|&s| s > 0.0);
                let multi_content_ok = !whole_matched && facets.content_tokens.iter().all(|t| t.chars().count() >= 2 || t.chars().all(|c| c.is_ascii_digit()));
                if !facets.content_tokens.is_empty() && (has_facet || multi_content_ok) {
                    let mut combined = vec![0.0f32; pois.len()];
                    let mut tok_scores = vec![0.0f32; pois.len()];
                    let mut tok_named = vec![false; pois.len()];
                    for (t_idx, tok) in facets.content_tokens.iter().enumerate() {
                        tok_scores.fill(0.0);
                        tok_named.fill(false);
                        self.score_phrase(tok, pois, &mut tok_scores, &mut tok_named);
                        if t_idx == 0 {
                            combined.copy_from_slice(&tok_scores);
                        } else {
                            for (c, &ts) in combined.iter_mut().zip(&tok_scores) {
                                *c = if *c > 0.0 && ts > 0.0 { (*c + ts) * 0.5 } else { 0.0 };
                            }
                        }
                        for (n, (&c, &tn)) in named.iter_mut().zip(combined.iter().zip(&tok_named)) {
                            if c > 0.0 && tn {
                                *n = true;
                            }
                        }
                    }
                    // Apply soft boosts for matching floor/zone/access facets
                    // WITHOUT dropping non-matching floors (e.g., `"Exit B1"` on 1F).
                    for (i, poi) in pois.all().iter().enumerate() {
                        let mut score = combined[i];
                        if score > 0.0 {
                            if let Some(lvl) = facets.floor {
                                if levels.same_floor(poi.level, lvl) {
                                    score += FACET_BOOST;
                                }
                            }
                            if let Some(paid) = facets.paid {
                                if has_zones && ((paid == PaidFilter::Paid && poi.zone != UNPAID_ZONE) || (paid == PaidFilter::Free && poi.zone == UNPAID_ZONE))
                                {
                                    score += FACET_BOOST;
                                }
                            }
                            if facets.accessible && poi.accessible {
                                score += FACET_BOOST;
                            }
                            if score > best[i] {
                                best[i] = score;
                            }
                        }
                    }
                } else if has_facet {
                    // Facet-only multi-token query (e.g., `"wheelchair b1"`):
                    // score POIs matching the declared facets.
                    for (i, poi) in pois.all().iter().enumerate() {
                        let mut score = 0.0f32;
                        if let Some(lvl) = facets.floor {
                            if levels.same_floor(poi.level, lvl) {
                                score += SCORE_SUBSTRING * WEIGHT_CATEGORY;
                            }
                        }
                        if facets.accessible && poi.accessible {
                            score += SCORE_SUBSTRING * WEIGHT_CATEGORY;
                        }
                        if let Some(paid) = facets.paid {
                            if has_zones && ((paid == PaidFilter::Paid && poi.zone != UNPAID_ZONE) || (paid == PaidFilter::Free && poi.zone == UNPAID_ZONE)) {
                                score += SCORE_SUBSTRING * WEIGHT_CATEGORY;
                            }
                        }
                        if score > best[i] {
                            best[i] = score;
                        }
                    }
                }
            }

            category_only.extend(best.iter().zip(&named).map(|(&score, &was_named)| score > 0.0 && !was_named));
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
            let walk = query.walks.and_then(|walks| walks.get(i).copied());
            let distance = match (walk, query.node_costs) {
                (Some(walk), _) => Some(walk.walk_s),
                (None, Some(costs)) => costs.get(poi.node as usize).copied(),
                (None, None) => straight,
            };
            hits.push(SearchHit {
                poi: i as PoiIdx,
                score: best[i] + poi.priority * PRIORITY_BONUS,
                match_range_utf16: literal_range(poi.name.get(query.lang), query.text),
                distance,
                walk,
                name_match: !browsing && !category_only.get(i).copied().unwrap_or(false),
            });
        }

        let sort_text = |idx: PoiIdx| -> &str {
            if query.lang == Lang::Ja {
                &self.ja_sort_keys[idx as usize]
            } else {
                pois.get(idx).name.get(query.lang)
            }
        };
        let class = |hit: &SearchHit| hit.walk.map_or(0, |walk| walk_class(pois.get(hit.poi), &walk));
        let cmp_hit = |a: &SearchHit, b: &SearchHit| {
            let tier = |hit: &SearchHit| (hit.score / TIER_WIDTH).round() as i32;
            tier(b)
                .cmp(&tier(a))
                // Same-zone before behind a gate, whatever the seconds say.
                .then_with(|| class(a).cmp(&class(b)))
                // Within a relevance tier the closer POI wins; unknown distances go last.
                .then_with(|| a.distance.unwrap_or(f32::INFINITY).total_cmp(&b.distance.unwrap_or(f32::INFINITY)))
                // When no position is known, order within a tier by `ja-Hira` natural-numeric sort
                // (e.g. `2番線` before `10番線`, sorted by reading).
                .then_with(|| if a.distance.is_none() && b.distance.is_none() { cmp_natural(sort_text(a.poi), sort_text(b.poi)) } else { Ordering::Equal })
                .then_with(|| b.score.total_cmp(&a.score))
                .then_with(|| a.poi.cmp(&b.poi))
        };
        if query.limit == 0 {
            hits.clear();
        } else {
            crate::sort::shell_sort_by(&mut hits, cmp_hit);
            hits.truncate(query.limit);
        }
        hits
    }

    /// What one tap would find when `query` found nothing. Relaxes the fare
    /// zone, the floor and the text — never `step_free_only` or
    /// `accessible_only` (ADR-05).
    pub fn recover(&self, pois: &PoiTable, levels: &Levels, query: &SearchQuery) -> EmptyRecovery {
        let mut out = EmptyRecovery::default();
        let all = SearchQuery { limit: usize::MAX, ..query.clone() };
        let nearest = |hits: &[SearchHit]| hits.iter().filter_map(|h| h.walk.filter(PoiWalk::reachable).map(|w| w.walk_s)).reduce(f32::min);
        if pois.has_zones() && query.paid != PaidFilter::All {
            let flipped = if query.paid == PaidFilter::Paid { PaidFilter::Free } else { PaidFilter::Paid };
            let hits = self.search(pois, levels, &SearchQuery { paid: flipped, ..all.clone() });
            if !hits.is_empty() {
                out.other_zone = Some((flipped, hits.len(), nearest(&hits)));
            }
        }
        if query.level.is_some() {
            let hits = self.search(pois, levels, &SearchQuery { level: None, ..all.clone() });
            if let Some(first) = hits.first() {
                out.other_floors = Some((hits.len(), pois.get(first.poi).level, nearest(&hits)));
            }
        }
        if !normalize(query.text).is_empty() && out.is_empty() {
            out.suggested_chips = QuickChip::ALL
                .into_iter()
                .filter(|&chip| {
                    let probe = SearchQuery { text: "", chip: Some(chip), category: None, limit: 1, ..query.clone() };
                    !self.search(pois, levels, &probe).is_empty()
                })
                .take(4)
                .collect();
        }
        out
    }

    /// Category and quick-chip completions for `text`, best first, only
    /// those with visible POIs.
    pub fn complete(&self, pois: &PoiTable, text: &str, limit: usize) -> Vec<Completion> {
        let plain = normalize(text);
        if plain.is_empty() {
            return Vec::new();
        }
        let romaji = if has_kana(&plain) { kana_to_romaji(&plain).map(|r| romaji_fold(&r)) } else { Some(romaji_fold(&plain)).filter(|f| f.is_ascii()) };
        let romaji_skel = romaji.as_deref().map(romaji_skeleton);
        let choseong_only = is_choseong_query(&plain);
        let jamo = (!choseong_only).then(|| hangul_to_jamo(&plain)).flatten();
        let quality = |term_plain: &str, term_romaji: Option<&str>, term_skel: Option<&str>, term_jamo: Option<&str>, term_cho: Option<&str>| {
            let mut q = term_quality(&plain, term_plain);
            if let (Some(qr), Some(tr)) = (&romaji, term_romaji) {
                q = q.max(term_quality(qr, tr) * WEIGHT_ROMAJI);
            }
            if let (Some(qs), Some(ts)) = (&romaji_skel, term_skel) {
                q = q.max(term_quality(qs, ts) * WEIGHT_SKELETON);
            }
            if choseong_only {
                if let Some(tc) = term_cho {
                    q = q.max(term_quality(&plain, tc) * WEIGHT_CHOSEONG);
                }
            } else if let (Some(qj), Some(tj)) = (&jamo, term_jamo) {
                q = q.max(term_quality(qj, tj) * WEIGHT_JAMO);
            }
            q
        };
        let mut by_category = [0.0f32; PoiCategory::ALL.len()];
        for term in self.category_terms.iter().filter(|t| !t.accessible_only) {
            if let Some(category) = term.category {
                let slot = &mut by_category[category as usize];
                *slot = slot.max(quality(&term.plain, term.romaji.as_deref(), term.romaji_skeleton.as_deref(), term.jamo.as_deref(), term.choseong.as_deref()));
            }
        }
        let mut out: Vec<Completion> = Vec::new();
        for chip in QuickChip::ALL {
            let (ja, en) = chip.label();
            let mut score = chip
                .needles()
                .iter()
                .chain([&ja, &en, &chip.id()])
                .map(|t| {
                    let norm = normalize(t);
                    let tj = hangul_to_jamo(&norm);
                    let tc = hangul_to_choseong(&norm);
                    quality(&norm, None, None, tj.as_deref(), tc.as_deref())
                })
                .fold(0.0, f32::max);
            if let Some(category) = chip.category() {
                score = score.max(by_category[category as usize]);
                by_category[category as usize] = 0.0;
            }
            if score > 0.0 {
                let count = pois.all().iter().filter(|p| !p.hidden && chip.matches(p)).count();
                out.push(Completion { chip: Some(chip), category: None, score, count });
            }
        }
        for category in PoiCategory::ALL {
            let score = by_category[category as usize];
            if score > 0.0 {
                let count = pois.all().iter().filter(|p| !p.hidden && p.category == category).count();
                out.push(Completion { chip: None, category: Some(category), score, count });
            }
        }
        out.retain(|c| c.count > 0);
        // Best score, then most places; chips before categories on a tie. A
        // few dozen candidates at most: an insertion sort keeps the Wasm small.
        let before = |a: &Completion, b: &Completion| (a.score, a.count, a.chip.is_some()) > (b.score, b.count, b.chip.is_some());
        for i in 1..out.len() {
            let mut j = i;
            while j > 0 && before(&out[j], &out[j - 1]) {
                out.swap(j, j - 1);
                j -= 1;
            }
        }
        out.truncate(limit);
        out
    }
}

#[inline(never)]
fn poi_has_any_tag(poi: &Poi, needles: &[&str]) -> bool {
    let has = |raw: &str| {
        if raw.is_empty() {
            return false;
        }
        let norm = normalize(raw);
        needles.iter().any(|n| norm.contains(n))
    };
    has(&poi.category_raw) || poi.icon_id.as_deref().is_some_and(has) || poi.keywords.iter().any(|k| has(k))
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
        && query.chip.is_none_or(|chip| poi.chip_mask & chip.bit() != 0)
        && (!query.step_free_only || poi.step_free_reachable)
        && (!query.accessible_only || poi.accessible)
        && query.zone.is_none_or(|z| poi.zone == z)
        && paid_ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osa_ed1_handles_substitution_insertion_deletion_and_transposition() {
        let ok = |a: &str, b: &str| {
            let ac: Vec<char> = a.chars().collect();
            let bc: Vec<char> = b.chars().collect();
            osa_ed_le_1(&ac, &bc)
        };
        // Exact, substitution, deletion, insertion, transposition
        assert!(ok("toilet", "toilet"));
        assert!(ok("toilat", "toilet"));
        assert!(ok("elevtor", "elevator"));
        assert!(ok("toillet", "toilet"));
        assert!(ok("toielt", "toilet"));
        assert!(ok("koinkoka", "koinroka"));
        assert!(ok("とれい", "といれ"));
        assert!(ok("화장살", "화장실"));
        // Edit distance >= 2 rejected
        assert!(!ok("zzzz", "toilet"));
        assert!(!ok("tloiet", "toilet"));
        assert!(!ok("abc", "abcde"));
    }

    #[test]
    fn vocab_build_deduplicates_postings_keeping_max_weight() {
        let vocab = VocabIndex::build(
            vec![
                ("cafe".into(), 5, 0.7),
                ("cafe".into(), 2, 0.5),
                ("cafe".into(), 5, 1.0),
                ("cafe".into(), 2, 0.4),
                ("cafe".into(), 5, 0.85),
                ("gate".into(), 1, 1.0),
            ],
            vec![("cafe".into(), Some(PoiCategory::Food), false)],
        );
        let cafe = vocab.entries.iter().find(|e| e.token.as_ref() == "cafe").expect("cafe entry");
        let start = cafe.posting_start as usize;
        let slice = &vocab.postings[start..start + cafe.posting_len as usize];
        assert_eq!(slice, &[(2, 0.5), (5, 1.0)]);
        assert_eq!(cafe.category, Some(PoiCategory::Food));
    }

    #[test]
    fn natural_sort_orders_numeric_runs_and_kana() {
        assert_eq!(cmp_natural("2番線", "10番線"), Ordering::Less);
        assert_eq!(cmp_natural("Platform 2", "Platform 10"), Ordering::Less);
        assert_eq!(cmp_natural("A2出口", "A10出口"), Ordering::Less);
        assert_eq!(cmp_natural("あおいかふぇ", "さくらしょてん"), Ordering::Less);
        assert_eq!(cmp_natural("アオイ", "さくら"), Ordering::Less);
    }

    #[test]
    fn post_2021_restroom_synonyms_resolve_without_fabricating_amenities() {
        use std::collections::BTreeSet;

        use crate::geo::{Anchor, EnuProjector, Frame};
        use crate::package::manifest::Manifest;
        use crate::routing::graph::{Graph, TimeModel};

        let manifest = Manifest::parse(
            br#"{"schema_version":"1.0","station_id":"synth","anchor":{"lon":139.7,"lat":35.6,"elev_m":0.0},
                "floors":[{"level_id":"1f","ordinal":0,"short_name":"1F","z_m":0.0,"glb_path":"f.glb"}],
                "entries":{"network_graph":"g.json","poi_index":"p.json"}}"#,
        )
        .unwrap();
        let projector = EnuProjector::new(Anchor { lon: 139.7, lat: 35.6, elev_m: 0.0 }, Frame::StationLocalTp);
        let graph_json = br#"{"schema_version":"1.0","nodes":[{"id":1,"level_id":"1f","lon":139.7,"lat":35.6,"z_m":0.0}],"edges":[]}"#;
        let mut warnings = Vec::new();
        let mut levels = Levels::from_floors(&manifest.floors).unwrap();
        let graph = Graph::build("g.json", graph_json, &projector, &mut levels, TimeModel::default(), &mut warnings).unwrap();
        let pois_json = r#"{"pois":[
            {"poi_id":"poi-wc-m","name":{"ja":"男性トイレ","en":"Men's Restroom"},"category":"restroom.male","level_id":"1f","nearest_node_id":1},
            {"poi_id":"poi-wc-acc","name":{"ja":"西トイレ","en":"West Restroom"},"category":"restroom.wheelchair","level_id":"1f","nearest_node_id":1},
            {"poi_id":"poi-wc-ost","name":{"ja":"東トイレ","en":"East Restroom"},"category":"restroom.wheelchair.ostomate","level_id":"1f","nearest_node_id":1},
            {"poi_id":"poi-wc-diaper","name":{"ja":"南トイレ","en":"South Restroom"},"category":"restroom.female","keywords":["diaper"],"level_id":"1f","nearest_node_id":1},
            {"poi_id":"poi-nursing","name":{"ja":"授乳室","en":"Nursing Room"},"category":"mothersroom","level_id":"1f","nearest_node_id":1},
            {"poi_id":"poi-ev","name":{"ja":"エレベーター","en":"Elevator"},"category":"elevator","accessible":true,"level_id":"1f","nearest_node_id":1}
        ]}"#
        .as_bytes();
        let pois = PoiTable::build("p.json", pois_json, &graph, &levels, &projector, &mut warnings).unwrap();
        let index = SearchIndex::build(&pois);

        let hit_ids =
            |q: &str| -> BTreeSet<String> { index.search(&pois, &levels, &SearchQuery::new(q)).into_iter().map(|h| pois.get(h.poi).id.clone()).collect() };

        // Post-2021 accessible restroom synonyms match accessible restrooms only.
        let accessible_wc: BTreeSet<String> = ["poi-wc-acc", "poi-wc-ost"].into_iter().map(str::to_owned).collect();
        for q in ["バリアフリートイレ", "車いすトイレ", "車椅子トイレ", "多目的トイレ"] {
            assert_eq!(hit_ids(q), accessible_wc, "{q:?} should resolve to accessible restrooms only");
        }

        // General barrier-free query matches accessible restrooms and accessible elevators.
        let all_accessible: BTreeSet<String> = ["poi-wc-acc", "poi-wc-ost", "poi-ev"].into_iter().map(str::to_owned).collect();
        assert_eq!(hit_ids("バリアフリー"), all_accessible);

        // Diaper/baby-changing queries match nursing room and explicitly diaper-tagged restroom,
        // NEVER a generic wheelchair stall.
        let diaper_hits: BTreeSet<String> = ["poi-nursing", "poi-wc-diaper"].into_iter().map(str::to_owned).collect();
        for q in ["おむつ替え", "ベビーシート", "diaper"] {
            let found = hit_ids(q);
            assert_eq!(found, diaper_hits, "{q:?} should match nursing room + diaper-tagged restroom only");
            assert!(!found.contains("poi-wc-acc"), "{q:?} must not falsely match generic wheelchair stall");
        }

        // Ostomate queries match ONLY the explicitly ostomate-tagged restroom,
        // NEVER a generic wheelchair stall.
        let ostomate_only: BTreeSet<String> = ["poi-wc-ost"].into_iter().map(str::to_owned).collect();
        for q in ["オストメイト", "ostomate"] {
            assert_eq!(hit_ids(q), ostomate_only, "{q:?} must not falsely match generic wheelchair stall");
        }
    }
}
