//! Signage-true label text shaping: compact, zero-dependency, zero-bloat.
//!
//! Rust never rasterises text (ADR-02). This module helps the host decide
//! *what* to draw: measuring em-widths so CJK and Latin labels share one
//! budget, shortening names for tight zoom levels, and line-breaking with
//! Japanese kinsoku rules.

/// Default em-width budget for a full POI label (`DegradeLevel::Full`).
pub const FULL_LABEL_MAX_CELLS: f32 = 10.0;
/// Compact em-width budget for a name-only POI label (`DegradeLevel::Name`).
pub const SHORT_LABEL_MAX_CELLS: f32 = 6.0;
/// Width of the horizontal ellipsis `'…'` in em-width cells.
const ELLIPSIS_CELLS: f32 = 1.0;

/// Returns `true` when `ch` is a zero-width combining mark, variation selector,
/// or joiner that attaches to the preceding base character.
fn is_combining_or_zero_width(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x200B..=0x200D
            | 0x20D0..=0x20FF
            | 0x3099..=0x309A
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0xFEFF
            | 0xE0100..=0xE01EF
    )
}

/// Returns `true` for half-width katakana (`U+FF61..=U+FF9F`).
fn is_halfwidth_katakana(ch: char) -> bool {
    matches!(ch as u32, 0xFF61..=0xFF9F)
}

/// A full-width CJK character (or horizontal ellipsis) occupies one cell; a
/// Latin letter, digit, or half-width katakana about half; combining marks,
/// variation selectors, and joiners occupy zero.
fn char_cells(ch: char) -> f32 {
    if is_combining_or_zero_width(ch) {
        0.0
    } else if ch == '…' {
        ELLIPSIS_CELLS
    } else if is_halfwidth_katakana(ch) {
        0.5
    } else if ch as u32 > 0x2E7F {
        1.0
    } else {
        0.5
    }
}

/// One grapheme cluster (base scalar + trailing combining marks, variation
/// selectors, and ZWJ-linked sequences) yielded with zero heap allocation.
#[derive(Debug, Clone, Copy)]
struct Cluster {
    start: usize,
    end: usize,
    first: char,
    cells: f32,
}

/// Zero-allocation iterator over grapheme clusters in a UTF-8 string slice.
struct Graphemes<'a> {
    text: &'a str,
    iter: std::iter::Peekable<std::str::CharIndices<'a>>,
}

impl<'a> Graphemes<'a> {
    fn new(text: &'a str) -> Self {
        Self { text, iter: text.char_indices().peekable() }
    }
}

impl Iterator for Graphemes<'_> {
    type Item = Cluster;

    fn next(&mut self) -> Option<Self::Item> {
        let (start, first) = self.iter.next()?;
        let mut end = start + first.len_utf8();
        let cells = char_cells(first);

        while let Some(&(idx, ch)) = self.iter.peek() {
            if ch == '\u{200D}' {
                // Consume ZWJ and keep the immediately following scalar (and its
                // own combining/VS tail) attached to this cluster.
                self.iter.next();
                end = idx + ch.len_utf8();
                if let Some((joined_idx, joined_ch)) = self.iter.next() {
                    end = joined_idx + joined_ch.len_utf8();
                }
            } else if is_combining_or_zero_width(ch) {
                self.iter.next();
                end = idx + ch.len_utf8();
            } else {
                break;
            }
        }
        debug_assert!(end <= self.text.len());
        Some(Cluster { start, end, first, cells })
    }
}

/// Measures `text` in em-width cells: a 6-character kanji name ≈ 6.0,
/// a 12-letter Latin name ≈ 6.0, half-width katakana = 0.5, combining marks = 0.0.
pub fn em_width(text: &str) -> f32 {
    Graphemes::new(text).map(|c| c.cells).sum()
}

/// Measures a label's display budget in em-width cells, capped at `max_cells`.
pub fn capped_em_width(text: &str, max_cells: f32) -> f32 {
    let w = em_width(text);
    if w <= max_cells {
        w
    } else {
        max_cells.max(0.0)
    }
}

/// Estimates a POI label's horizontal collision box width in logical points
/// from its measured `em_cells`, reserving room for the icon tile when `with_icon`
/// is true and clamping within `[min_pt, max_pt]`.
pub fn estimate_box_width_pt(em_cells: f32, with_icon: bool, max_pt: f32) -> f32 {
    if !em_cells.is_finite() || em_cells <= 0.0 {
        return if with_icon { max_pt } else { (max_pt * 0.72).max(36.0) };
    }
    if with_icon {
        let cells = em_cells.min(FULL_LABEL_MAX_CELLS);
        // 26 pt icon + 6 pt gap + ~11.5 pt per em-cell + 6 pt tail air.
        let est = 38.0 + cells * 11.5;
        est.clamp(56.0_f32.min(max_pt), max_pt)
    } else {
        let cells = em_cells.min(SHORT_LABEL_MAX_CELLS);
        let cap = (max_pt * 0.72).max(36.0);
        // Compact name-only pill: ~11.0 pt per em-cell + 10 pt horizontal pad.
        let est = 10.0 + cells * 11.0;
        est.clamp(36.0_f32.min(cap), cap)
    }
}

/// Returns `text` unchanged when `em_width(text) <= max_cells`; otherwise
/// returns the longest grapheme-safe prefix (trimmed of trailing whitespace)
/// that leaves room for a 1.0-cell `'…'` ellipsis without exceeding `max_cells`.
///
/// Use [`cap_label_into`] to materialize the truncated string with `'…'` appended.
pub fn cap_label(text: &str, max_cells: f32) -> &str {
    if max_cells <= 0.0 || !max_cells.is_finite() {
        return "";
    }
    if em_width(text) <= max_cells {
        return text;
    }
    let budget = (max_cells - ELLIPSIS_CELLS).max(0.0);
    let mut used = 0.0f32;
    let mut cut = 0usize;
    for cluster in Graphemes::new(text) {
        if used + cluster.cells > budget + 1e-5 {
            break;
        }
        used += cluster.cells;
        cut = cluster.end;
    }
    text[..cut].trim_end()
}

/// Caps `text` at `max_cells` em-width cells into `buf`, appending `'…'` when
/// it overflows while guaranteeing `em_width(result) <= max_cells` (for
/// `max_cells >= 1.0`) and never splitting a grapheme cluster.
pub fn cap_label_into<'a>(text: &str, max_cells: f32, buf: &'a mut String) -> &'a str {
    buf.clear();
    if max_cells <= 0.0 || !max_cells.is_finite() {
        return buf.as_str();
    }
    if em_width(text) <= max_cells {
        buf.push_str(text);
        return buf.as_str();
    }
    if max_cells < ELLIPSIS_CELLS {
        return buf.as_str();
    }
    let prefix = cap_label(text, max_cells);
    buf.push_str(prefix);
    buf.push('…');
    buf.as_str()
}

/// BCP-47 language tag for Han glyph selection, aligned with the five
/// languages `PR-F6` (`knz_core::package::l10n::Lang`) supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HanLang {
    Ja,
    ZhHant,
    ZhHans,
    Ko,
    En,
}

impl HanLang {
    /// Parses a BCP-47 tag with zero heap allocations, matching
    /// `knz_core::package::l10n::Lang::parse`: `""` / `ja` / `jpn` → `Ja`,
    /// `ko` / `kor` → `Ko`, `zh` with `Hant`/`TW`/`HK`/`MO` → `ZhHant`,
    /// other `zh` → `ZhHans`, unknown → `En`.
    pub fn from_bcp47(tag: &str) -> Self {
        let mut parts = tag.trim().split(['-', '_']);
        let primary = parts.next().unwrap_or("");
        if primary.is_empty() || primary.eq_ignore_ascii_case("ja") || primary.eq_ignore_ascii_case("jpn") {
            Self::Ja
        } else if primary.eq_ignore_ascii_case("ko") || primary.eq_ignore_ascii_case("kor") {
            Self::Ko
        } else if primary.eq_ignore_ascii_case("zh") || primary.eq_ignore_ascii_case("zho") || primary.eq_ignore_ascii_case("chi") {
            if parts.any(|p| p.eq_ignore_ascii_case("hant") || p.eq_ignore_ascii_case("tw") || p.eq_ignore_ascii_case("hk") || p.eq_ignore_ascii_case("mo")) {
                Self::ZhHant
            } else {
                Self::ZhHans
            }
        } else {
            Self::En
        }
    }

    pub fn bcp47(self) -> &'static str {
        match self {
            Self::Ja => "ja",
            Self::ZhHant => "zh-Hant",
            Self::ZhHans => "zh-Hans",
            Self::Ko => "ko",
            Self::En => "en",
        }
    }

    pub fn is_cjk(self) -> bool {
        !matches!(self, Self::En)
    }
}

/// Characters that must not start a line (Japanese kinsoku shori: closing
/// brackets, comma, period, middle dot, and their full-width equivalents).
const KINSOKU_NO_START: &[char] = &['」', '』', '）', '】', '、', '。', '・', ')', ']', '}', ',', '.', ':', ';', '!', '?', 'ー', '〕', '〉', '》'];

/// Characters that must not end a line (opening brackets).
const KINSOKU_NO_END: &[char] = &['「', '『', '（', '【', '(', '[', '{', '〔', '〈', '《'];

/// Returns `true` if `ch` must not start a line (kinsoku).
fn no_start(ch: char) -> bool {
    KINSOKU_NO_START.contains(&ch)
}

/// Returns `true` if `ch` must not end a line (kinsoku).
fn no_end(ch: char) -> bool {
    KINSOKU_NO_END.contains(&ch)
}

/// Finds a kinsoku-safe, grapheme-safe line break byte offset in `text`
/// nearest to `target_cells` em-width cells from the start, with zero heap
/// allocations. Returns `None` when the text fits in one line or no safe
/// break exists.
pub fn kinsoku_break(text: &str, target_cells: f32) -> Option<usize> {
    if em_width(text) <= target_cells {
        return None;
    }
    let mut used = 0.0f32;
    let mut best_break: Option<usize> = None;
    let mut iter = Graphemes::new(text).peekable();
    while let Some(cluster) = iter.next() {
        used += cluster.cells;
        if used > target_cells && best_break.is_some() {
            return best_break;
        }
        // A break is allowed *after* this grapheme cluster (before the next)
        // if this cluster's base char is not a no-end character and the next
        // cluster's base char is not a no-start character.
        if let Some(next) = iter.peek() {
            if !no_end(cluster.first) && !no_start(next.first) {
                best_break = Some(next.start);
            }
        }
        if used > target_cells && best_break.is_some() {
            return best_break;
        }
    }
    best_break
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn em_width_cjk_latin_halfwidth_and_combining() {
        assert!((em_width("桜町駅") - 3.0).abs() < 0.01);
        assert!((em_width("Sakuramachi") - 5.5).abs() < 0.01);
        assert!((em_width("桜町Sakuramachi") - 7.5).abs() < 0.01);
        // Half-width katakana counts as 0.5 cells each.
        assert!((em_width("ｶﾀｶﾅ") - 2.0).abs() < 0.01);
        // Combining marks and variation selectors count as 0.0 cells.
        assert!((em_width("e\u{0301}") - 0.5).abs() < 0.01);
        assert!((em_width("カ\u{3099}") - 1.0).abs() < 0.01);
        assert!((em_width("葛\u{E0100}") - 1.0).abs() < 0.01);
        assert!((em_width("♿\u{FE0F}") - 0.5).abs() < 0.01);
        assert!((em_width("👩\u{200D}🦽") - 1.0).abs() < 0.01);
    }

    #[test]
    fn cap_label_reserves_ellipsis_and_preserves_graphemes() {
        // Fits without truncation: returned unchanged.
        assert_eq!(cap_label("桜町駅", 10.0), "桜町駅");
        assert_eq!(cap_label("桜町駅", 3.0), "桜町駅");
        // Overflows: reserves 1.0 cell for '…' so prefix + '…' <= max_cells.
        assert_eq!(cap_label("桜町駅西口", 3.0), "桜町");
        assert_eq!(cap_label("桜町駅西口", 4.5), "桜町駅");
        assert_eq!(cap_label("Sakuramachi", 3.0), "Saku");
        // Never splits combining marks, variation selectors, or ZWJ clusters.
        assert_eq!(cap_label("カ\u{3099}フェテリア", 2.0), "カ\u{3099}");
        assert_eq!(cap_label("e\u{0301}xpress", 2.0), "e\u{0301}x");
        assert_eq!(cap_label("葛\u{E0100}葉中央口", 2.0), "葛\u{E0100}");
        assert_eq!(cap_label("👩\u{200D}🦽入口案内所", 2.0), "👩\u{200D}🦽");
    }

    #[test]
    fn cap_label_into_never_exceeds_max_cells() {
        let mut buf = String::new();
        let out = cap_label_into("桜町駅西口バスターミナル", 6.0, &mut buf);
        assert_eq!(out, "桜町駅西口…");
        assert!(em_width(out) <= 6.0 + 1e-5, "width {} > 6.0", em_width(out));

        let out2 = cap_label_into("OK", 10.0, &mut buf);
        assert_eq!(out2, "OK");

        let out3 = cap_label_into("カ\u{3099}フェテリア", 2.0, &mut buf);
        assert_eq!(out3, "カ\u{3099}…");
        assert!(em_width(out3) <= 2.0 + 1e-5);

        let out4 = cap_label_into("Sakuramachi Station West Exit", 5.0, &mut buf);
        assert!(out4.ends_with('…'));
        assert!(em_width(out4) <= 5.0 + 1e-5, "{out4} width {}", em_width(out4));
    }

    #[test]
    fn han_lang_from_bcp47_matches_core_lang_parse() {
        assert_eq!(HanLang::from_bcp47(""), HanLang::Ja);
        assert_eq!(HanLang::from_bcp47("ja"), HanLang::Ja);
        assert_eq!(HanLang::from_bcp47("JA-jp"), HanLang::Ja);
        assert_eq!(HanLang::from_bcp47("jpn"), HanLang::Ja);
        assert_eq!(HanLang::from_bcp47("zh-Hant"), HanLang::ZhHant);
        assert_eq!(HanLang::from_bcp47("zh-TW"), HanLang::ZhHant);
        assert_eq!(HanLang::from_bcp47("zh-HK"), HanLang::ZhHant);
        assert_eq!(HanLang::from_bcp47("zh-MO"), HanLang::ZhHant);
        assert_eq!(HanLang::from_bcp47("ZH_mo"), HanLang::ZhHant);
        assert_eq!(HanLang::from_bcp47("zh-Hans"), HanLang::ZhHans);
        assert_eq!(HanLang::from_bcp47("zh-CN"), HanLang::ZhHans);
        assert_eq!(HanLang::from_bcp47("zh"), HanLang::ZhHans);
        assert_eq!(HanLang::from_bcp47("ko"), HanLang::Ko);
        assert_eq!(HanLang::from_bcp47("kor"), HanLang::Ko);
        assert_eq!(HanLang::from_bcp47("en"), HanLang::En);
        assert_eq!(HanLang::from_bcp47("fr"), HanLang::En);
    }

    #[test]
    fn kinsoku_never_breaks_before_closing_punctuation() {
        let text = "「桜町」駅";
        let brk = kinsoku_break(text, 2.0);
        if let Some(pos) = brk {
            let after = &text[pos..];
            let first = after.chars().next().unwrap();
            assert!(!no_start(first), "broke before kinsoku-forbidden char: {first}");
        }
    }

    #[test]
    fn kinsoku_never_breaks_after_opening_punctuation() {
        let text = "西口（バス）";
        let brk = kinsoku_break(text, 3.0);
        if let Some(pos) = brk {
            let before = &text[..pos];
            let last = before.chars().next_back().unwrap();
            assert!(!no_end(last), "broke after kinsoku-forbidden char: {last}");
        }
    }

    #[test]
    fn kinsoku_never_splits_grapheme_cluster() {
        let text = "カ\u{3099}フェ案内";
        let brk = kinsoku_break(text, 1.0).expect("should break");
        assert!(text.is_char_boundary(brk));
        assert!(!is_combining_or_zero_width(text[brk..].chars().next().unwrap()));
    }

    #[test]
    fn kinsoku_break_korean_station() {
        let text = "푸른역광장출구";
        let brk = kinsoku_break(text, 4.0);
        assert!(brk.is_some());
        let pos = brk.unwrap();
        assert!(pos > 0 && pos < text.len());
    }

    #[test]
    fn kinsoku_break_traditional_chinese() {
        let text = "櫻町車站東出口";
        let brk = kinsoku_break(text, 4.0);
        assert!(brk.is_some());
    }

    #[test]
    fn kinsoku_break_simplified_chinese() {
        let text = "樱町中央站西广场";
        let brk = kinsoku_break(text, 4.0);
        assert!(brk.is_some());
    }

    #[test]
    fn kinsoku_break_english_fallback() {
        let text = "East Exit Platform 3";
        let brk = kinsoku_break(text, 6.0);
        assert!(brk.is_some());
    }

    #[test]
    fn kinsoku_no_break_when_fits() {
        assert_eq!(kinsoku_break("桜町中央", 5.0), None);
    }
}
