//! Five-language package text: [`Lang`], the UI languages a host shows,
//! and [`CompactL10n`], a schema 1.4 `LocalizedText` packed into one heap
//! allocation.
//!
//! A localized string carries `ja` (always), `en`, `zh-Hant`, `zh-Hans`,
//! `ko` and the `ja-Hira` reading, plus provenance: `_generic` (a label,
//! not a name), `_fallback: ["ja"]` (the `ja` text is not Japanese) and
//! `_machine` (which keys a machine wrote). [`CompactL10n::get`] is the one
//! place a display string is chosen for a language.

use serde::ser::SerializeMap;
use serde::{Deserialize, Serialize};

use super::manifest::{L10n, Locale};

/// A UI language, by its BCP-47 tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Lang {
    #[default]
    Ja,
    En,
    ZhHant,
    ZhHans,
    Ko,
}

impl Lang {
    pub const ALL: [Lang; 5] = [Lang::Ja, Lang::En, Lang::ZhHant, Lang::ZhHans, Lang::Ko];

    /// `ja`, `en`, `zh-Hant`, `zh-Hans`, `ko`.
    pub fn tag(self) -> &'static str {
        match self {
            Lang::Ja => "ja",
            Lang::En => "en",
            Lang::ZhHant => "zh-Hant",
            Lang::ZhHans => "zh-Hans",
            Lang::Ko => "ko",
        }
    }

    /// Reads a BCP-47 tag leniently: `zh-TW`, `zh-HK` and `zh-MO` are
    /// Traditional, any other `zh` Simplified. An empty tag is Japanese and
    /// a language the app does not ship is English.
    pub fn parse(tag: &str) -> Lang {
        let tag = tag.trim().to_ascii_lowercase();
        let mut parts = tag.split(['-', '_']);
        match parts.next().unwrap_or("") {
            "" | "ja" | "jpn" => Lang::Ja,
            "ko" | "kor" => Lang::Ko,
            "zh" | "zho" | "chi" => {
                if parts.any(|p| matches!(p, "hant" | "tw" | "hk" | "mo")) {
                    Lang::ZhHant
                } else {
                    Lang::ZhHans
                }
            }
            _ => Lang::En,
        }
    }

    /// The corresponding five-language guidance [`Locale`].
    pub fn locale(self) -> Locale {
        match self {
            Lang::Ja => Locale::Ja,
            Lang::En => Locale::En,
            Lang::ZhHant => Locale::ZhHant,
            Lang::ZhHans => Locale::ZhHans,
            Lang::Ko => Locale::Ko,
        }
    }

    fn slot(self) -> usize {
        self as usize
    }
}

impl From<Locale> for Lang {
    fn from(locale: Locale) -> Self {
        match locale {
            Locale::Ja => Lang::Ja,
            Locale::En => Lang::En,
            Locale::ZhHant => Lang::ZhHant,
            Locale::ZhHans => Lang::ZhHans,
            Locale::Ko => Lang::Ko,
        }
    }
}

impl From<Lang> for Locale {
    fn from(lang: Lang) -> Self {
        lang.locale()
    }
}

impl Serialize for Lang {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.tag())
    }
}

impl<'de> Deserialize<'de> for Lang {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let tag = std::borrow::Cow::<'de, str>::deserialize(deserializer)?;
        Ok(Lang::parse(&tag))
    }
}

/// Slots of a [`CompactL10n`], in wire order.
const SLOTS: usize = 6;
const SLOT_HIRA: usize = 5;
/// Wire keys of the slots.
pub(crate) const SLOT_KEYS: [&str; SLOTS] = ["ja", "en", "zh-Hant", "zh-Hans", "ko", "ja-Hira"];

const GENERIC: u8 = 1;
const JA_FALLBACK: u8 = 1 << 1;
/// Bit of slot `i` (1..6) machine-written: `1 << (i + 1)`.
const fn machine_bit(slot: usize) -> u8 {
    1 << (slot + 1)
}
/// Every non-`ja` slot machine-written.
pub(crate) const MACHINE_ALL: u8 = machine_bit(1) | machine_bit(2) | machine_bit(3) | machine_bit(4) | machine_bit(5);

/// The bit for wire key `key` in a `_machine` list; `0` for `ja` and unknown keys.
pub(crate) fn machine_bit_of(key: &str) -> u8 {
    SLOT_KEYS.iter().position(|k| *k == key).filter(|&i| i > 0).map_or(0, machine_bit)
}

/// A schema 1.4 localized string in one allocation: the six slot texts end
/// to end, their end offsets, and provenance bits.
///
/// `ja` is never empty once built from a package. An empty `en` means "the
/// same as `ja`"; other empty slots are absent.
#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub struct CompactL10n {
    text: Box<str>,
    ends: [u16; SLOTS],
    flags: u8,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<CompactL10n>() <= 32);
#[cfg(target_pointer_width = "32")]
const _: () = assert!(std::mem::size_of::<CompactL10n>() <= 24);

impl std::fmt::Debug for CompactL10n {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut map = f.debug_map();
        for (i, key) in SLOT_KEYS.iter().enumerate() {
            if !self.slot(i).is_empty() {
                map.entry(key, &self.slot(i));
            }
        }
        map.finish()
    }
}

/// Kanji, including the iteration and closing marks signs use (`々`, `〆`).
fn is_kanji(c: char) -> bool {
    matches!(c, '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}' | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{2FFFF}' | '々' | '〆')
}

/// True when `ja` reads as Japanese signage a Chinese reader can match: it
/// has Kanji, and its Latin letters and digits are only short codes (`A1`,
/// `NS`) of at most two characters a run. A Latin shop name with one Kanji
/// suffix is a name to translate, not a sign.
pub fn is_kanji_signage_ja(ja: &str) -> bool {
    let mut run = 0usize;
    let mut kanji = false;
    for c in ja.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, 'Ａ'..='Ｚ' | 'ａ'..='ｚ' | '０'..='９') {
            run += 1;
            if run > 2 {
                return false;
            }
        } else {
            run = 0;
            kanji |= is_kanji(c);
        }
    }
    kanji
}

impl CompactL10n {
    /// Packs `slots` (wire order: `ja`, `en`, `zh-Hant`, `zh-Hans`, `ko`,
    /// `ja-Hira`). A slot that would carry the text past 64 KiB is dropped.
    pub(crate) fn from_slots(slots: [&str; SLOTS], flags: u8) -> Self {
        let mut len = 0usize;
        let mut ends = [0u16; SLOTS];
        let mut keep = [false; SLOTS];
        for (i, s) in slots.iter().enumerate() {
            // `en` equal to `ja` is stored once.
            let s = if i == 1 && *s == slots[0] { "" } else { s };
            if len + s.len() <= usize::from(u16::MAX) {
                len += s.len();
                keep[i] = true;
            }
            ends[i] = len as u16;
        }
        let mut text = String::with_capacity(len);
        for (i, s) in slots.iter().enumerate() {
            if keep[i] && !(i == 1 && *s == slots[0]) {
                text.push_str(s);
            }
        }
        Self { text: text.into_boxed_str(), ends, flags }
    }

    /// `ja` and `en`, as [`L10n::new`].
    pub fn new(ja: &str, en: &str) -> Self {
        Self::from_slots([ja, en, "", "", "", ""], 0)
    }

    /// Packs all five languages plus an optional `ja-Hira` reading.
    pub fn with_all(ja: &str, en: &str, zh_hant: &str, zh_hans: &str, ko: &str, ja_hira: &str) -> Self {
        Self::from_slots([ja, en, zh_hant, zh_hans, ko, ja_hira], 0)
    }

    /// One text for every language.
    pub fn same(text: &str) -> Self {
        Self::new(text, text)
    }

    fn slot(&self, i: usize) -> &str {
        let start = if i == 0 { 0 } else { usize::from(self.ends[i - 1]) };
        &self.text[start..usize::from(self.ends[i])]
    }

    pub fn ja(&self) -> &str {
        self.slot(0)
    }

    /// English, or `ja` when the package gave none.
    pub fn en(&self) -> &str {
        Some(self.slot(1)).filter(|s| !s.is_empty()).unwrap_or(self.ja())
    }

    /// The hiragana reading (`ja-Hira`), a search and sort key only.
    pub fn reading(&self) -> Option<&str> {
        Some(self.slot(SLOT_HIRA)).filter(|s| !s.is_empty())
    }

    /// The text the package states for `lang` itself, if any.
    pub fn authored(&self, lang: Lang) -> Option<&str> {
        Some(self.slot(lang.slot())).filter(|s| !s.is_empty())
    }

    /// `ja` is the Japanese name on the sign (not a generic label, not
    /// another language standing in for it).
    pub fn ja_is_signage(&self) -> bool {
        self.flags & (GENERIC | JA_FALLBACK) == 0
    }

    pub fn is_generic(&self) -> bool {
        self.flags & GENERIC != 0
    }

    /// Marks the text as a generic label, not a name on a sign.
    pub(crate) fn mark_generic(&mut self) {
        self.flags |= GENERIC;
    }

    pub fn is_ja_fallback(&self) -> bool {
        self.flags & JA_FALLBACK != 0
    }

    /// Which slot [`get`](Self::get) reads for `lang`.
    fn resolved_slot(&self, lang: Lang) -> usize {
        if self.authored(lang).is_some() {
            return lang.slot();
        }
        match lang {
            // Han readers can read a Japanese sign's Kanji; nothing else of it.
            Lang::ZhHant | Lang::ZhHans if self.ja_is_signage() && is_kanji_signage_ja(self.ja()) => 0,
            Lang::Ja => 0,
            _ if self.authored(Lang::En).is_some() => 1,
            _ => 0,
        }
    }

    /// The display text for `lang`: its own text, then for Chinese the
    /// Japanese sign when it is Kanji signage, then English, then `ja`.
    pub fn get(&self, lang: Lang) -> &str {
        self.slot(self.resolved_slot(lang))
    }

    /// Any text a machine wrote for `lang`'s display string.
    pub fn is_machine(&self, lang: Lang) -> bool {
        let slot = self.resolved_slot(lang);
        slot > 0 && self.flags & machine_bit(slot) != 0
    }

    /// The Japanese physical-signage second line: `ja` when the UI is not
    /// Japanese and the display text differs from the sign, so a visitor
    /// can match the sign in front of them.
    pub fn secondary_ja(&self, lang: Lang) -> Option<&str> {
        let display = self.get(lang);
        (lang != Lang::Ja && self.ja_is_signage() && !self.ja().is_empty() && display != self.ja()).then(|| self.ja())
    }

    /// Every distinct text, for search indexing: the five languages, then the reading.
    pub fn texts(&self) -> impl Iterator<Item = &str> {
        (0..SLOTS).map(|i| self.slot(i)).enumerate().filter(move |&(i, s)| !s.is_empty() && (0..i).all(|j| self.slot(j) != s)).map(|(_, s)| s)
    }

    /// The Japanese and English texts, for bilingual generated copy.
    pub fn to_l10n(&self) -> L10n {
        L10n::new(self.ja(), self.en())
    }
}

impl From<&L10n> for CompactL10n {
    fn from(l: &L10n) -> Self {
        Self::new(&l.ja, &l.en)
    }
}

/// `{ja, en, zh-Hant, zh-Hans, ko}` resolved for display (so hosts that
/// only know `ja` / `en` read exactly what they did before), plus `ja-Hira`
/// when the package has a reading and `_generic` / `_fallback` when `ja` is
/// not the sign's text.
impl Serialize for CompactL10n {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        for lang in Lang::ALL {
            map.serialize_entry(lang.tag(), self.get(lang))?;
        }
        if let Some(reading) = self.reading() {
            map.serialize_entry(SLOT_KEYS[SLOT_HIRA], reading)?;
        }
        // Provenance, as on the wire: `ja` is no sign to show as a second line.
        if self.is_generic() {
            map.serialize_entry("_generic", &true)?;
        }
        if self.is_ja_fallback() {
            map.serialize_entry("_fallback", &["ja"])?;
        }
        map.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full(ja: &str, en: &str, hant: &str, hans: &str, ko: &str) -> CompactL10n {
        CompactL10n::from_slots([ja, en, hant, hans, ko, ""], 0)
    }

    #[test]
    fn size_and_one_allocation() {
        assert!(std::mem::size_of::<CompactL10n>() <= 32);
        let l = full("中央口", "Central Exit", "中央口", "中央口", "중앙 출구");
        assert_eq!(l.text.len(), "中央口".len() * 3 + "Central Exit".len() + "중앙 출구".len());
        assert_eq!(CompactL10n::default().text.len(), 0);
    }

    #[test]
    fn bcp47_tags() {
        for (tag, lang) in [
            ("ja", Lang::Ja),
            ("ja-JP", Lang::Ja),
            ("", Lang::Ja),
            ("en", Lang::En),
            ("en-GB", Lang::En),
            ("fr", Lang::En),
            ("zh-Hant", Lang::ZhHant),
            ("zh-TW", Lang::ZhHant),
            ("zh_HK", Lang::ZhHant),
            ("zh-Hant-TW", Lang::ZhHant),
            ("zh-Hans", Lang::ZhHans),
            ("zh-CN", Lang::ZhHans),
            ("zh-SG", Lang::ZhHans),
            ("zh", Lang::ZhHans),
            ("ko", Lang::Ko),
            ("ko-KR", Lang::Ko),
        ] {
            assert_eq!(Lang::parse(tag), lang, "{tag}");
        }
        for lang in Lang::ALL {
            assert_eq!(Lang::parse(lang.tag()), lang);
        }
        assert_eq!(Lang::Ko.locale(), Locale::Ko);
        assert_eq!(Lang::ZhHant.locale(), Locale::ZhHant);
        assert_eq!(Lang::ZhHans.locale(), Locale::ZhHans);
        for locale in Locale::ALL {
            assert_eq!(Locale::parse(locale.tag()), locale);
            assert_eq!(Lang::from(locale).locale(), locale);
        }
    }

    #[test]
    fn kanji_signage_rule() {
        assert!(is_kanji_signage_ja("中央改札"));
        assert!(is_kanji_signage_ja("A1出口"));
        assert!(is_kanji_signage_ja("NS東口"));
        assert!(is_kanji_signage_ja("3・4番線"));
        assert!(!is_kanji_signage_ja("Bloom Cafe"));
        assert!(!is_kanji_signage_ja("Bloom 東"));
        assert!(!is_kanji_signage_ja("ＢＬＯＯＭ東"));
        assert!(!is_kanji_signage_ja("トイレ"));
        assert!(!is_kanji_signage_ja("123番線"));
    }

    #[test]
    fn resolution_chain_and_second_line() {
        let gate = CompactL10n::new("中央改札", "Central Gate");
        assert_eq!(gate.get(Lang::Ja), "中央改札");
        assert_eq!(gate.get(Lang::En), "Central Gate");
        assert_eq!(gate.get(Lang::ZhHant), "中央改札", "Kanji signage reads in Chinese");
        assert_eq!(gate.get(Lang::Ko), "Central Gate");
        assert_eq!(gate.secondary_ja(Lang::En), Some("中央改札"));
        assert_eq!(gate.secondary_ja(Lang::ZhHans), None, "already the sign");
        assert_eq!(gate.secondary_ja(Lang::Ja), None);

        let shop = CompactL10n::new("Bloom Cafe", "Bloom Cafe");
        assert_eq!(shop.get(Lang::ZhHant), "Bloom Cafe");
        assert_eq!(shop.secondary_ja(Lang::En), None);

        let kana = CompactL10n::new("トイレ", "Restroom");
        assert_eq!(kana.get(Lang::ZhHans), "Restroom", "kana is not readable signage");
        assert_eq!(kana.secondary_ja(Lang::ZhHans), Some("トイレ"));

        let all = full("北口", "North Exit", "北口", "北口", "북쪽 출구");
        assert_eq!(all.get(Lang::Ko), "북쪽 출구");
        assert_eq!(all.secondary_ja(Lang::Ko), Some("北口"));
        assert_eq!(CompactL10n::new("東口", "").en(), "東口");
    }

    #[test]
    fn provenance() {
        let generic = CompactL10n::from_slots(["店舗", "Shop", "", "", "", ""], GENERIC);
        assert_eq!(generic.secondary_ja(Lang::En), None, "a label is not a sign");
        let fallback = CompactL10n::from_slots(["Main Hall", "Main Hall", "", "", "", ""], JA_FALLBACK);
        assert_eq!(fallback.secondary_ja(Lang::En), None);
        let machine = CompactL10n::from_slots(["北口", "North Exit", "", "", "북쪽 출구", ""], machine_bit(4));
        assert!(machine.is_machine(Lang::Ko));
        assert!(!machine.is_machine(Lang::En));
        assert!(!machine.is_machine(Lang::ZhHant), "the sign itself");
    }

    #[test]
    fn serializes_resolved_languages() {
        let l = CompactL10n::from_slots(["北口", "North Exit", "", "", "", "きたぐち"], 0);
        let json = serde_json::to_value(&l).unwrap();
        assert_eq!(json, serde_json::json!({"ja":"北口","en":"North Exit","zh-Hant":"北口","zh-Hans":"北口","ko":"North Exit","ja-Hira":"きたぐち"}));
        assert_eq!(l.texts().collect::<Vec<_>>(), ["北口", "North Exit", "きたぐち"]);
        let generic = serde_json::to_value(CompactL10n::from_slots(["店舗", "Shop", "", "", "", ""], GENERIC)).unwrap();
        assert_eq!(generic["_generic"], true);
        let fallback = serde_json::to_value(CompactL10n::from_slots(["Hall", "", "", "", "", ""], JA_FALLBACK)).unwrap();
        assert_eq!(fallback["_fallback"], serde_json::json!(["ja"]));
    }
}
