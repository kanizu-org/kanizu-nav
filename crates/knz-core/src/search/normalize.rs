//! Text folding for bilingual search.
//!
//! [`normalize`] makes 「といれ」「トイレ」「ﾄｲﾚ」 and `ＴＯＩＬＥＴ`/`toilet` compare
//! equal to their plain forms: NFKC (full/half width, composed dakuten),
//! lowercase, katakana → hiragana, separators dropped.
//!
//! [`kana_to_romaji`] + [`romaji_fold`] bridge kana and Latin input: both
//! sides are reduced to one canonical Hepburn-like spelling, so `toire`,
//! `shinbun`/`shimbun`, `sinzyu`/`shinju` and `kōen`/`kouen`/`koen`
//! all meet in the middle.

use unicode_normalization::UnicodeNormalization;

/// Characters that carry no search signal. Mirrors the web prototype's set
/// (including the prolonged-sound mark, so コーヒー and コーヒ agree).
fn is_separator(c: char) -> bool {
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
                | 'ー'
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
        )
}

pub fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.nfkc() {
        for lower in c.to_lowercase() {
            let folded = match lower {
                // Katakana ァ..ヶ and the iteration marks ヽヾ sit 0x60 above hiragana.
                'ァ'..='ヶ' | 'ヽ' | 'ヾ' => char::from_u32(lower as u32 - 0x60).unwrap_or(lower),
                other => other,
            };
            if !is_separator(folded) {
                out.push(folded);
            }
        }
    }
    out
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

/// Canonical spelling for romaji comparison. Applied to romanised kana and
/// to Latin queries alike, so only consistency matters, not reversibility.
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
        // Kanji pass through untouched.
        assert_eq!(normalize("東口　改札"), "東口改札");
        // Compatibility forms unify: circled digit, full-width digit.
        assert_eq!(normalize("①番"), "1番");
        assert_eq!(normalize("１２番線"), "12番線");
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
    fn romaji_spellings_converge() {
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
}
