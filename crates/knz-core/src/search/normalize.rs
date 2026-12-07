//! Five-language text folding for station search (`ja`, `en`, `zh-Hant`,
//! `zh-Hans`, `ko`).
//!
//! - [`normalize`]: NFKC (width & compatibility digits), lowercase, katakana →
//!   hiragana, curated BMP [`super::han_fold::fold_han_char`] (Traditional ↔
//!   Simplified ↔ Shinjitai), and separator stripping **preserving digit
//!   boundaries** (`"3・4番線"` → `"3 4番线"`, never `"34番线"`).
//! - [`kana_to_romaji`] + [`romaji_fold`] + [`romaji_skeleton`]: dual romaji
//!   streams so primary romaji preserves consonant gemination (`kitte` ≠
//!   `kite`, `"access"` stays `"access"`) while `romaji_skeleton` degeminates
//!   kana-derived romaji (`"koinroka"` matches コインロッカー).
//! - [`hangul_to_jamo`] + [`hangul_to_choseong`]: full Korean Hangul Jamo
//!   decomposition (including compound vowels & compound codas) plus initial
//!   consonant Choseong extraction (`"ㅎㅈㅅ"` → `화장실`, `"ㅇㄹㅂㅇㅌ"` →
//!   `엘리베이터`).

use unicode_normalization::UnicodeNormalization;

use super::han_fold::fold_han_char;

/// Characters that carry no search signal. Mirrors the web prototype's set
/// (including the prolonged-sound mark, so コーヒー and コーヒ agree).
fn is_separator(c: char) -> bool {
    c.is_whitespace() || is_token_delimiter(c) || c == 'ー'
}

/// Token delimiters (excludes `ー`, which is part of katakana words).
fn is_token_delimiter(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '・' | '-'
                | '‐'
                | '‑'
                | '‒'
                | '–'
                | '—'
                | '―'
                | '_'
                | '.'
                | ','
                | '、'
                | '。'
                | '('
                | ')'
                | '['
                | ']'
                | '「'
                | '」'
                | '『'
                | '』'
                | '【'
                | '】'
                | '/'
                | '\''
                | '’'
                | '"'
                | '&'
                | '~'
                | '〜'
                | ':'
                | '：'
                | '·'
        )
}

/// Conjoining Jungseong `U+1161..=U+1175` -> Compatibility Jamo `U+314F..=U+3163`.
const COMPAT_VOWEL: [char; 21] = ['ㅏ', 'ㅐ', 'ㅑ', 'ㅒ', 'ㅓ', 'ㅔ', 'ㅕ', 'ㅖ', 'ㅗ', 'ㅘ', 'ㅙ', 'ㅚ', 'ㅛ', 'ㅜ', 'ㅝ', 'ㅞ', 'ㅟ', 'ㅠ', 'ㅡ', 'ㅢ', 'ㅣ'];

/// Conjoining Jongseong `U+11A8..=U+11C2` -> Compatibility Jamo.
const COMPAT_CODA: [char; 27] = [
    'ㄱ', 'ㄲ', 'ㄳ', 'ㄴ', 'ㄵ', 'ㄶ', 'ㄷ', 'ㄹ', 'ㄺ', 'ㄻ', 'ㄼ', 'ㄽ', 'ㄾ', 'ㄿ', 'ㅀ', 'ㅁ', 'ㅂ', 'ㅄ', 'ㅅ', 'ㅆ', 'ㅇ', 'ㅈ', 'ㅊ', 'ㅋ', 'ㅌ', 'ㅍ',
    'ㅎ',
];

#[inline]
fn fold_char(c: char) -> char {
    match c {
        // Katakana ァ..ヶ and the iteration marks ヽヾ sit 0x60 above hiragana.
        'ァ'..='ヶ' | 'ヽ' | 'ヾ' => char::from_u32(c as u32 - 0x60).unwrap_or(c),
        // NFKC decomposes Hangul Compatibility Jamo (U+3131..U+3163) into
        // Conjoining Jamo (U+1100..U+11FF); map them back to Compatibility
        // Jamo so Choseong (`ㅎㅈㅅ`) and partial IME Jamo (`화장ㅅ`) stay canonical.
        '\u{1100}'..='\u{1112}' => CHOSEONG[(c as u32 - 0x1100) as usize],
        '\u{1161}'..='\u{1175}' => COMPAT_VOWEL[(c as u32 - 0x1161) as usize],
        '\u{11A8}'..='\u{11C2}' => COMPAT_CODA[(c as u32 - 0x11A8) as usize],
        other => fold_han_char(other),
    }
}

/// Normalises `text` for substring/prefix/exact search, preserving a single
/// space between separated ASCII digits (`"3・4番線"` → `"3 4番线"`).
pub fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_digit = false;
    let mut pending_sep = false;
    for c in text.nfkc() {
        for lower in c.to_lowercase() {
            if is_separator(lower) {
                if prev_digit {
                    pending_sep = true;
                }
                continue;
            }
            let folded = fold_char(lower);
            let is_digit = folded.is_ascii_digit();
            if pending_sep && prev_digit && is_digit {
                out.push(' ');
            }
            pending_sep = false;
            prev_digit = is_digit;
            out.push(folded);
        }
    }
    out
}

/// Splits `text` on word/punctuation delimiters and normalises each non-empty
/// token (prolonged-sound marks `ー` stay inside tokens, so `コインロッカー`
/// remains one token `こいんろっか`).
pub fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    for c in text.nfkc() {
        for lower in c.to_lowercase() {
            if is_token_delimiter(lower) {
                if !cur.is_empty() {
                    tokens.push(std::mem::take(&mut cur));
                }
                continue;
            }
            if lower == 'ー' {
                continue;
            }
            cur.push(fold_char(lower));
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn is_hiragana(c: char) -> bool {
    ('ぁ'..='ゖ').contains(&c)
}

pub fn has_kana(normalized: &str) -> bool {
    normalized.chars().any(is_hiragana)
}

fn base_romaji(c: char) -> Option<&'static str> {
    Some(match c {
        'あ' => "a",
        'い' => "i",
        'う' => "u",
        'え' => "e",
        'お' => "o",
        'か' => "ka",
        'き' => "ki",
        'く' => "ku",
        'け' => "ke",
        'こ' => "ko",
        'さ' => "sa",
        'し' => "shi",
        'す' => "su",
        'せ' => "se",
        'そ' => "so",
        'た' => "ta",
        'ち' => "chi",
        'つ' => "tsu",
        'て' => "te",
        'と' => "to",
        'な' => "na",
        'に' => "ni",
        'ぬ' => "nu",
        'ね' => "ne",
        'の' => "no",
        'は' => "ha",
        'ひ' => "hi",
        'ふ' => "fu",
        'へ' => "he",
        'ほ' => "ho",
        'ま' => "ma",
        'み' => "mi",
        'む' => "mu",
        'め' => "me",
        'も' => "mo",
        'や' => "ya",
        'ゆ' => "yu",
        'よ' => "yo",
        'ら' => "ra",
        'り' => "ri",
        'る' => "ru",
        'れ' => "re",
        'ろ' => "ro",
        'わ' => "wa",
        'ゐ' => "i",
        'ゑ' => "e",
        'を' => "o",
        'ん' => "n",
        'が' => "ga",
        'ぎ' => "gi",
        'ぐ' => "gu",
        'げ' => "ge",
        'ご' => "go",
        'ざ' => "za",
        'じ' | 'ぢ' => "ji",
        'ず' | 'づ' => "zu",
        'ぜ' => "ze",
        'ぞ' => "zo",
        'だ' => "da",
        'で' => "de",
        'ど' => "do",
        'ば' => "ba",
        'び' => "bi",
        'ぶ' => "bu",
        'べ' => "be",
        'ぼ' => "bo",
        'ぱ' => "pa",
        'ぴ' => "pi",
        'ぷ' => "pu",
        'ぺ' => "pe",
        'ぽ' => "po",
        'ゔ' => "vu",
        'ぁ' => "a",
        'ぃ' => "i",
        'ぅ' => "u",
        'ぇ' => "e",
        'ぉ' => "o",
        'ゃ' => "ya",
        'ゅ' => "yu",
        'ょ' => "yo",
        'ゎ' => "wa",
        _ => return None,
    })
}

/// Hepburn romanisation of the kana in an already-[`normalize`]d string.
/// Non-kana characters (kanji, Latin, digits) pass through unchanged.
/// Returns `None` when the text has no kana to romanise.
pub fn kana_to_romaji(normalized: &str) -> Option<String> {
    if !has_kana(normalized) {
        return None;
    }
    let chars: Vec<char> = normalized.chars().collect();
    let mut out = String::with_capacity(normalized.len());
    let mut geminate = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == 'っ' {
            geminate = true;
            i += 1;
            continue;
        }
        let Some(base) = base_romaji(c) else {
            geminate = false;
            out.push(c);
            i += 1;
            continue;
        };
        let mut mora = base.to_owned();
        match chars.get(i + 1) {
            // きゃ → kya, しゃ → sha, じょ → jo.
            Some(&small @ ('ゃ' | 'ゅ' | 'ょ')) if base.len() >= 2 && base.ends_with('i') => {
                let glide = base_romaji(small).unwrap_or("");
                mora.pop();
                mora.push_str(if matches!(base, "shi" | "chi" | "ji") { &glide[1..] } else { glide });
                i += 1;
            }
            // Loanword kana: ふぁ → fa, てぃ → ti, うぃ → wi.
            Some(&small @ ('ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ')) if !matches!(c, 'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'ん') => {
                let vowel = base_romaji(small).unwrap_or("");
                if base == "u" {
                    mora = format!("w{vowel}");
                } else if base.len() >= 2 {
                    mora.pop();
                    mora.push_str(vowel);
                } else {
                    mora.push_str(vowel);
                }
                i += 1;
            }
            _ => {}
        }
        if geminate {
            if let Some(first) = mora.chars().next().filter(|f| !matches!(f, 'a' | 'i' | 'u' | 'e' | 'o' | 'n')) {
                out.push(first);
            }
            geminate = false;
        }
        out.push_str(&mora);
        i += 1;
    }
    Some(out)
}

/// Primary canonical spelling for romaji comparison. Preserves consonant
/// gemination (`kitte` ≠ `kite`, `"access"` stays `"access"`).
pub fn romaji_fold(latin: &str) -> String {
    let plain: Vec<char> = latin
        .chars()
        .map(|c| match c {
            'ā' | 'â' | 'á' | 'à' => 'a',
            'ī' | 'î' | 'í' | 'ì' => 'i',
            'ū' | 'û' | 'ú' | 'ù' => 'u',
            'ē' | 'ê' | 'é' | 'è' => 'e',
            'ō' | 'ô' | 'ó' | 'ò' => 'o',
            other => other,
        })
        .collect();

    // Kunrei / Nihon-shiki spellings → Hepburn. Scanned left to right so the
    // `h` of an existing `sh`/`ch` is never mistaken for the start of `hu`.
    let mut hepburn = String::with_capacity(plain.len() + 4);
    let mut i = 0;
    while i < plain.len() {
        let rest = &plain[i..];
        let starts = |pattern: &str| rest.len() >= pattern.len() && pattern.chars().zip(rest).all(|(p, &c)| p == c);
        let (emit, consumed): (&str, usize) = if starts("tch") {
            ("cch", 3)
        } else if starts("sh") {
            ("sh", 2)
        } else if starts("ch") {
            ("ch", 2)
        } else if starts("ts") {
            ("ts", 2)
        } else if starts("sy") {
            ("sh", 2)
        } else if starts("ty") {
            ("ch", 2)
        } else if starts("zy") || starts("jy") {
            ("j", 2)
        } else if starts("si") {
            ("shi", 2)
        } else if starts("ti") {
            ("chi", 2)
        } else if starts("tu") {
            ("tsu", 2)
        } else if starts("hu") {
            ("fu", 2)
        } else if starts("zi") {
            ("ji", 2)
        } else if rest[0] == 'm' && matches!(rest.get(1), Some('b' | 'p' | 'm')) {
            // shimbun / shinbun.
            ("n", 1)
        } else {
            hepburn.push(rest[0]);
            i += 1;
            continue;
        };
        hepburn.push_str(emit);
        i += consumed;
    }

    // Long vowels: ou → o, and doubled vowels collapse.
    let mut out = String::with_capacity(hepburn.len());
    let mut previous = '\0';
    for c in hepburn.chars() {
        let lengthens = matches!(c, 'a' | 'i' | 'u' | 'e' | 'o') && (c == previous || (c == 'u' && previous == 'o'));
        if !lengthens {
            out.push(c);
            previous = c;
        }
    }
    out
}

/// Secondary degeminated romaji skeleton: collapses doubled ASCII consonants
/// (`koinrokka` → `koinroka`, `kippu` → `kipu`) for loose romaji fallback
/// without touching primary `romaji` or English `"access"`.
pub fn romaji_skeleton(folded_romaji: &str) -> String {
    let mut out = String::with_capacity(folded_romaji.len());
    let mut prev = '\0';
    for c in folded_romaji.chars() {
        let is_consonant = c.is_ascii_alphabetic() && !matches!(c, 'a' | 'e' | 'i' | 'o' | 'u');
        if is_consonant && c == prev {
            continue;
        }
        out.push(c);
        prev = c;
    }
    out
}

// ---- Korean Hangul Jamo & Choseong decomposition ---------------------------

const CHOSEONG: [char; 19] = ['ㄱ', 'ㄲ', 'ㄴ', 'ㄷ', 'ㄸ', 'ㄹ', 'ㅁ', 'ㅂ', 'ㅃ', 'ㅅ', 'ㅆ', 'ㅇ', 'ㅈ', 'ㅉ', 'ㅊ', 'ㅋ', 'ㅌ', 'ㅍ', 'ㅎ'];

/// Jungseong (21 vowels), expanding compound diphthongs into base jamo.
const JUNGSEONG: [&str; 21] =
    ["ㅏ", "ㅐ", "ㅑ", "ㅒ", "ㅓ", "ㅔ", "ㅕ", "ㅖ", "ㅗ", "ㅗㅏ", "ㅗㅐ", "ㅗㅣ", "ㅛ", "ㅜ", "ㅜㅓ", "ㅜㅔ", "ㅜㅣ", "ㅠ", "ㅡ", "ㅡㅣ", "ㅣ"];

/// Jongseong (0 = none, 1..=27), expanding compound codas into base jamo.
const JONGSEONG: [&str; 28] = [
    "", "ㄱ", "ㄲ", "ㄱㅅ", "ㄴ", "ㄴㅈ", "ㄴㅎ", "ㄷ", "ㄹ", "ㄹㄱ", "ㄹㅁ", "ㄹㅂ", "ㄹㅅ", "ㄹㅌ", "ㄹㅍ", "ㄹㅎ", "ㅁ", "ㅂ", "ㅂㅅ", "ㅅ", "ㅆ", "ㅇ",
    "ㅈ", "ㅊ", "ㅋ", "ㅌ", "ㅍ", "ㅎ",
];

#[inline]
fn is_hangul_syllable(c: char) -> bool {
    ('\u{AC00}'..='\u{D7A3}').contains(&c)
}

#[inline]
fn is_compat_consonant(c: char) -> bool {
    ('\u{3131}'..='\u{314E}').contains(&c)
}

#[inline]
fn is_compat_jamo(c: char) -> bool {
    ('\u{3131}'..='\u{3163}').contains(&c)
}

pub fn has_hangul(text: &str) -> bool {
    text.chars().any(|c| is_hangul_syllable(c) || is_compat_jamo(c))
}

/// True when `text` is a pure Hangul initial-consonant (Choseong) query of at
/// least two consonants (e.g., `"ㅎㅈㅅ"`, `"ㅇㄹㅂㅇㅌ"`).
pub fn is_choseong_query(text: &str) -> bool {
    let mut count = 0usize;
    for c in text.chars() {
        if !is_compat_consonant(c) {
            return false;
        }
        count += 1;
    }
    count >= 2
}

fn expand_compat_jamo(c: char) -> &'static str {
    match c {
        // Compound codas
        'ㄳ' => "ㄱㅅ",
        'ㄵ' => "ㄴㅈ",
        'ㄶ' => "ㄴㅎ",
        'ㄺ' => "ㄹㄱ",
        'ㄻ' => "ㄹㅁ",
        'ㄼ' => "ㄹㅂ",
        'ㄽ' => "ㄹㅅ",
        'ㄾ' => "ㄹㅌ",
        'ㄿ' => "ㄹㅍ",
        'ㅀ' => "ㄹㅎ",
        'ㅄ' => "ㅂㅅ",
        // Compound vowels
        'ㅘ' => "ㅗㅏ",
        'ㅙ' => "ㅗㅐ",
        'ㅚ' => "ㅗㅣ",
        'ㅝ' => "ㅜㅓ",
        'ㅞ' => "ㅜㅔ",
        'ㅟ' => "ㅜㅣ",
        'ㅢ' => "ㅡㅣ",
        _ => "",
    }
}

/// Full Hangul Jamo decomposition (including compound vowels & compound codas)
/// of an already-[`normalize`]d string. Returns `None` when no Hangul is present.
pub fn hangul_to_jamo(normalized: &str) -> Option<String> {
    if !has_hangul(normalized) {
        return None;
    }
    let mut out = String::with_capacity(normalized.len() * 2);
    for c in normalized.chars() {
        if is_hangul_syllable(c) {
            let idx = (c as u32 - 0xAC00) as usize;
            let l = idx / 588;
            let v = (idx % 588) / 28;
            let t = idx % 28;
            out.push(CHOSEONG[l]);
            out.push_str(JUNGSEONG[v]);
            out.push_str(JONGSEONG[t]);
        } else if is_compat_jamo(c) {
            let expanded = expand_compat_jamo(c);
            if expanded.is_empty() {
                out.push(c);
            } else {
                out.push_str(expanded);
            }
        } else {
            out.push(c);
        }
    }
    Some(out)
}

/// Choseong (initial consonant) extraction for Hangul syllables (e.g. `"화장실"`
/// → `"ㅎㅈㅅ"`, `"엘리베이터"` → `"ㅇㄹㅂㅇㅌ"`). Non-Hangul characters pass
/// through unchanged. Returns `None` when no Hangul is present.
pub fn hangul_to_choseong(normalized: &str) -> Option<String> {
    if !has_hangul(normalized) {
        return None;
    }
    let mut out = String::with_capacity(normalized.len());
    for c in normalized.chars() {
        if is_hangul_syllable(c) {
            let l = ((c as u32 - 0xAC00) / 588) as usize;
            out.push(CHOSEONG[l]);
        } else if is_compat_consonant(c) || !is_compat_jamo(c) {
            out.push(c);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_case_and_kana_fold_together() {
        let target = normalize("といれ");
        for variant in ["トイレ", "ﾄｲﾚ", "ト イ レ", "ト・イ・レ"] {
            assert_eq!(normalize(variant), target, "{variant}");
        }
        assert_eq!(normalize("ＴＯＩＬＥＴ"), "toilet");
        assert_eq!(normalize("Coin-Locker (B1F)"), "coinlockerb1f");
        // Half-width katakana with a separate voicing mark composes: ｶﾞ → が.
        assert_eq!(normalize("ｶﾞｲﾄﾞ"), normalize("がいど"));
        assert_eq!(normalize("ﾊﾟﾝ"), "ぱん");
        // The prolonged-sound mark is noise for matching purposes.
        assert_eq!(normalize("コーヒー"), normalize("こひ"));
        // Kanji fold Traditional ↔ Simplified ↔ Shinjitai cleanly.
        assert_eq!(normalize("東口　改札"), normalize("东口改札"));
        assert_eq!(normalize("中央駅"), normalize("中央站"));
        // Compatibility forms unify: circled digit, full-width digit.
        assert_eq!(normalize("①番"), "1番");
        assert_eq!(normalize("１２番線"), "12番线");
    }

    #[test]
    fn digit_boundaries_are_preserved_across_separators() {
        // "3・4番線" MUST NOT collapse into "34番線"!
        assert_eq!(normalize("3・4番線"), "3 4番线");
        assert_eq!(normalize("３・４番線"), "3 4番线");
        assert_eq!(normalize("1-2-3番線"), "1 2 3番线");
        assert_eq!(normalize("①・②番線"), "1 2番线");
        assert_ne!(normalize("3・4番線"), normalize("34番線"));
        // Adjacent digits without a separator remain one number.
        assert_eq!(normalize("12番線"), "12番线");
        assert_eq!(normalize("34番線"), "34番线");
    }

    #[test]
    fn romanises_kana() {
        let r = |s: &str| kana_to_romaji(&normalize(s)).unwrap();
        assert_eq!(r("といれ"), "toire");
        assert_eq!(r("しんじゅ"), "shinju");
        assert_eq!(r("きっぷ"), "kippu");
        assert_eq!(r("ちゃや"), "chaya");
        assert_eq!(r("きょうしつ"), "kyoushitsu");
        assert_eq!(r("ファミリー"), "famiri");
        assert_eq!(r("ウィング"), "wingu");
        assert_eq!(r("まっちゃ"), "maccha");
        // Kanji stay in place between romanised kana.
        assert_eq!(r("女子トイレ"), "女子toire");
        assert_eq!(kana_to_romaji("東口"), None);
        assert_eq!(kana_to_romaji("exit"), None);
    }

    #[test]
    fn romaji_spellings_converge_and_skeleton_separates_gemination() {
        let groups: [&[&str]; 6] = [
            &["shinju", "sinzyu", "shinjyu"],
            &["shimbun", "shinbun", "sinbun"],
            &["kouen", "kōen", "koen", "kooen"],
            &["tsuji", "tuzi"],
            &["matcha", "maccha"],
            &["fujin", "huzin"],
        ];
        for group in groups {
            let folded: Vec<String> = group.iter().map(|s| romaji_fold(s)).collect();
            assert!(folded.windows(2).all(|w| w[0] == w[1]), "{group:?} → {folded:?}");
        }
        // `sh` / `ch` are not rewritten through their `h`.
        assert_eq!(romaji_fold("shu"), "shu");
        assert_eq!(romaji_fold("chu"), "chu");

        // Primary romaji keeps きって != きて and never mangles English "access".
        let kitte = romaji_fold(&kana_to_romaji(&normalize("きって")).unwrap());
        let kite = romaji_fold(&kana_to_romaji(&normalize("きて")).unwrap());
        assert_eq!(kitte, "kitte");
        assert_eq!(kite, "kite");
        assert_ne!(kitte, kite);
        assert_eq!(romaji_fold("access"), "access");

        // Degeminated skeleton bridges loose romaji ("koinroka" == コインロッカー).
        let locker = romaji_fold(&kana_to_romaji(&normalize("コインロッカー")).unwrap());
        assert_eq!(locker, "koinrokka");
        assert_eq!(romaji_skeleton(&locker), "koinroka");
        assert_eq!(romaji_skeleton("kippu"), "kipu");
    }

    #[test]
    fn kana_and_latin_meet() {
        let via_kana = |s: &str| romaji_fold(&kana_to_romaji(&normalize(s)).unwrap());
        let via_latin = |s: &str| romaji_fold(&normalize(s));
        assert_eq!(via_kana("トイレ"), via_latin("Toire"));
        assert_eq!(via_kana("しんぶん"), via_latin("Shimbun"));
        assert_eq!(via_kana("コインロッカー"), via_latin("koin rokka"));
        assert_eq!(via_kana("きょうしつ"), via_latin("Kyōshitsu"));
    }

    #[test]
    fn hangul_jamo_compound_vowels_codas_and_choseong() {
        // Compound vowel ㅘ -> ㅗㅏ
        assert_eq!(hangul_to_jamo("화장실").as_deref(), Some("ㅎㅗㅏㅈㅏㅇㅅㅣㄹ"));
        // Partial syllable typing prefix matches full Jamo!
        assert!(hangul_to_jamo("화장실").unwrap().starts_with(&hangul_to_jamo("화장ㅅ").unwrap()));
        // Compound vowel ㅞ / ㅢ and compound coda ㄺ / ㅄ
        assert_eq!(hangul_to_jamo("닭").as_deref(), Some("ㄷㅏㄹㄱ"));
        assert_eq!(hangul_to_jamo("값").as_deref(), Some("ㄱㅏㅂㅅ"));
        assert_eq!(hangul_to_jamo("의자").as_deref(), Some("ㅇㅡㅣㅈㅏ"));
        assert_eq!(hangul_to_jamo("원").as_deref(), Some("ㅇㅜㅓㄴ"));
        assert_eq!(hangul_to_jamo("화").as_deref(), Some("ㅎㅗㅏ"));
        assert_eq!(hangul_to_jamo("toilet"), None);

        // Choseong extraction
        assert_eq!(hangul_to_choseong("화장실").as_deref(), Some("ㅎㅈㅅ"));
        assert_eq!(hangul_to_choseong("엘리베이터").as_deref(), Some("ㅇㄹㅂㅇㅌ"));
        assert_eq!(hangul_to_choseong("물품보관함").as_deref(), Some("ㅁㅍㅂㄱㅎ"));
        assert_eq!(hangul_to_choseong("toilet"), None);

        assert!(is_choseong_query(&normalize("ㅎㅈㅅ")));
        assert!(is_choseong_query(&normalize("ㅇㄹㅂㅇㅌ")));
        assert_eq!(normalize("ㅎㅈㅅ"), "ㅎㅈㅅ");
        assert_eq!(normalize("화장ㅅ"), "화장ㅅ");
        assert!(is_choseong_query("ㅎㅈㅅ"));
        assert!(is_choseong_query("ㅇㄹㅂㅇㅌ"));
        assert!(!is_choseong_query("ㅎ")); // too short (single consonant)
        assert!(!is_choseong_query("화장실")); // full syllables, not choseong-only
        assert!(!is_choseong_query("abc"));
    }
}
