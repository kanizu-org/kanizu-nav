//! Signage-true label text shaping: compact, zero-dependency, zero-bloat.
//!
//! Rust never rasterises text (ADR-02). This module helps the host decide
//! *what* to draw: measuring em-widths so CJK and Latin labels share one
//! budget, shortening names for tight zoom levels, and line-breaking with
//! Japanese kinsoku rules.

/// A full-width CJK character occupies one cell; a Latin letter or digit
/// about half. The threshold matches Unicode's East Asian Width property
/// for the characters station signs actually use.
fn char_cells(ch: char) -> f32 {
    if ch as u32 > 0x2E7F {
        1.0
    } else {
        0.5
    }
}

/// Measures `text` in em-width cells: a 6-character kanji name ≈ 6.0,
/// a 12-letter Latin name ≈ 6.0.
pub fn em_width(text: &str) -> f32 {
    text.chars().map(char_cells).sum()
}

/// Caps `text` at `max_cells` em-width cells, appending `…` when it
/// overflows. The cut respects `char` boundaries (never splits a
/// multi-byte character).
pub fn cap_label(text: &str, max_cells: f32) -> &str {
    let mut used = 0.0f32;
    for (i, ch) in text.char_indices() {
        used += char_cells(ch);
        if used > max_cells {
            return &text[..i];
        }
    }
    text
}

/// Caps `text` and appends an ellipsis into `buf` when it overflows.
/// Returns the resulting string slice.
pub fn cap_label_into<'a>(text: &str, max_cells: f32, buf: &'a mut String) -> &'a str {
    buf.clear();
    let mut used = 0.0f32;
    for ch in text.chars() {
        used += char_cells(ch);
        if used > max_cells {
            let trimmed = buf.trim_end();
            let len = trimmed.len();
            buf.truncate(len);
            buf.push('…');
            return buf.as_str();
        }
        buf.push(ch);
    }
    buf.as_str()
}

/// BCP-47 language tag for Han glyph selection, aligned with the five
/// languages `PR-F6` supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HanLang {
    Ja,
    ZhHant,
    ZhHans,
    Ko,
    En,
}

impl HanLang {
    /// Parses a BCP-47 tag the way `knz-core` does: `zh-TW` / `zh-HK` →
    /// `ZhHant`, other `zh` → `ZhHans`, unknown → `En`.
    pub fn from_bcp47(tag: &str) -> Self {
        let lower: Vec<u8> = tag.bytes().map(|b| b.to_ascii_lowercase()).collect();
        let s = std::str::from_utf8(&lower).unwrap_or("en");
        if s.starts_with("ja") {
            Self::Ja
        } else if s.starts_with("ko") {
            Self::Ko
        } else if s.starts_with("zh") {
            if s.contains("hant") || s.contains("tw") || s.contains("hk") {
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

/// Finds a kinsoku-safe line break position in `text` nearest to
/// `target_cells` em-width cells from the start. Returns `None` when the
/// text fits in one line or no safe break exists.
pub fn kinsoku_break(text: &str, target_cells: f32) -> Option<usize> {
    if em_width(text) <= target_cells {
        return None;
    }
    let mut used = 0.0f32;
    let mut best_break: Option<usize> = None;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    for (pos, &(byte_idx, ch)) in chars.iter().enumerate() {
        used += char_cells(ch);
        if used > target_cells && best_break.is_some() {
            return best_break;
        }
        // A break is allowed *after* this character (before the next)
        // if this character is not a no-end character and the next
        // character is not a no-start character.
        if pos + 1 < chars.len() {
            let next_ch = chars[pos + 1].1;
            let next_byte = chars[pos + 1].0;
            if !no_end(ch) && !no_start(next_ch) {
                best_break = Some(next_byte);
            }
        }
        // If we're past the target and found a break, use it.
        if used > target_cells {
            return best_break;
        }
        let _ = byte_idx; // used via chars[pos+1].0
    }
    best_break
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn em_width_cjk_and_latin() {
        assert!((em_width("新宿駅") - 3.0).abs() < 0.01);
        assert!((em_width("Shinjuku") - 4.0).abs() < 0.01);
        assert!((em_width("新宿Shinjuku") - 6.0).abs() < 0.01);
    }

    #[test]
    fn cap_label_respects_char_boundaries() {
        assert_eq!(cap_label("新宿駅西口", 3.0), "新宿駅");
        assert_eq!(cap_label("新宿駅西口", 4.5), "新宿駅西");
        assert_eq!(cap_label("Shinjuku", 3.0), "Shinju");
        assert_eq!(cap_label("新宿駅", 10.0), "新宿駅");
    }

    #[test]
    fn cap_label_into_appends_ellipsis() {
        let mut buf = String::new();
        assert_eq!(cap_label_into("新宿駅西口バスターミナル", 6.0, &mut buf), "新宿駅西口バ…");
        assert_eq!(cap_label_into("OK", 10.0, &mut buf), "OK");
    }

    #[test]
    fn han_lang_from_bcp47() {
        assert_eq!(HanLang::from_bcp47("ja"), HanLang::Ja);
        assert_eq!(HanLang::from_bcp47("zh-Hant"), HanLang::ZhHant);
        assert_eq!(HanLang::from_bcp47("zh-TW"), HanLang::ZhHant);
        assert_eq!(HanLang::from_bcp47("zh-HK"), HanLang::ZhHant);
        assert_eq!(HanLang::from_bcp47("zh-Hans"), HanLang::ZhHans);
        assert_eq!(HanLang::from_bcp47("zh-CN"), HanLang::ZhHans);
        assert_eq!(HanLang::from_bcp47("ko"), HanLang::Ko);
        assert_eq!(HanLang::from_bcp47("en"), HanLang::En);
        assert_eq!(HanLang::from_bcp47("fr"), HanLang::En);
    }

    #[test]
    fn kinsoku_never_breaks_before_closing_punctuation() {
        // 「新宿」 — must not break before 」
        let text = "「新宿」駅";
        let brk = kinsoku_break(text, 2.0);
        // Should not break between 宿 and 」; must break after 」 or before 「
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
    fn kinsoku_break_korean_station() {
        let text = "서울역광장출구";
        // 7 cells; break around 4
        let brk = kinsoku_break(text, 4.0);
        assert!(brk.is_some());
        let pos = brk.unwrap();
        assert!(pos > 0 && pos < text.len());
    }

    #[test]
    fn kinsoku_break_traditional_chinese() {
        let text = "台北車站東出口";
        let brk = kinsoku_break(text, 4.0);
        assert!(brk.is_some());
    }

    #[test]
    fn kinsoku_break_simplified_chinese() {
        let text = "上海虹桥站西广场";
        let brk = kinsoku_break(text, 4.0);
        assert!(brk.is_some());
    }

    #[test]
    fn kinsoku_break_english_fallback() {
        let text = "East Exit Platform 3";
        // 10 cells; break around 6
        let brk = kinsoku_break(text, 6.0);
        assert!(brk.is_some());
    }

    #[test]
    fn kinsoku_no_break_when_fits() {
        assert_eq!(kinsoku_break("新宿", 5.0), None);
    }
}
