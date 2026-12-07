package dev.kanizu.nav.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import java.util.Locale

/** Five UI languages, their BCP-47 tags, and how a Rust-resolved name reads in each. */
class LangTest {
    /** A name as the Rust core serialises it: every language resolved, plus the reading. */
    private val gate = KnzJson.decodeFromString<L10n>(
        """{"ja":"中央改札","en":"Central Gate","zh-Hant":"中央改札","zh-Hans":"中央改札","ko":"Central Gate","ja-Hira":"ちゅうおうかいさつ"}""",
    )

    @Test
    fun five_languages_with_their_tags_and_autonyms_in_picker_order() {
        assertEquals(listOf("ja", "en", "zh-Hant", "zh-Hans", "ko"), Lang.entries.map { it.bcp47 })
        assertEquals(listOf("日本語", "English", "繁體中文", "简体中文", "한국어"), Lang.entries.map { it.autonym })
        assertEquals(listOf(Lang.Ja, Lang.En, Lang.En, Lang.En, Lang.En), Lang.entries.map { it.ui })
    }

    @Test
    fun bcp47_tags_parse_as_the_rust_core_reads_them() {
        val cases = mapOf(
            "ja" to Lang.Ja, "ja-JP" to Lang.Ja, "" to Lang.Ja,
            "en" to Lang.En, "en-GB" to Lang.En, "fr" to Lang.En,
            "zh-Hant" to Lang.ZhHant, "zh-TW" to Lang.ZhHant, "zh_HK" to Lang.ZhHant, "zh-Hant-TW" to Lang.ZhHant,
            "zh-Hans" to Lang.ZhHans, "zh-CN" to Lang.ZhHans, "zh-SG" to Lang.ZhHans, "zh" to Lang.ZhHans,
            "ko" to Lang.Ko, "ko-KR" to Lang.Ko,
        )
        for ((tag, lang) in cases) assertEquals(tag, lang, Lang.parse(tag))
        assertEquals(Lang.ZhHant, Lang.of(Locale.TRADITIONAL_CHINESE))
        assertEquals(Lang.ZhHant, Lang.of(Locale.forLanguageTag("zh-Hant-HK")))
        assertEquals(Lang.ZhHans, Lang.of(Locale.SIMPLIFIED_CHINESE))
        assertEquals(Lang.Ko, Lang.of(Locale.KOREA))
        assertEquals(Lang.Ja, Lang.of(Locale.JAPAN))
    }

    @Test
    fun rust_resolved_names_read_in_every_language_with_the_japanese_sign_under_them() {
        assertEquals("中央改札", gate.get(Lang.ZhHant))
        assertEquals("Central Gate", gate.get(Lang.Ko))
        assertEquals("ちゅうおうかいさつ", gate.jaHira)
        assertNull("already the sign", gate.secondaryJa(Lang.ZhHans))
        assertEquals("中央改札", gate.secondaryJa(Lang.En))
        assertEquals("中央改札", gate.secondaryJa(Lang.Ko))
        assertNull(gate.secondaryJa(Lang.Ja))
        assertEquals("Central Gate", gate.other(Lang.Ja))
        assertEquals("中央改札", gate.other(Lang.Ko))
    }

    @Test
    fun a_generic_label_or_a_stand_in_ja_is_never_a_sign() {
        val generic = KnzJson.decodeFromString<L10n>("""{"ja":"店舗","en":"Shop","_generic":true}""")
        assertNull(generic.secondaryJa(Lang.En))
        val fallback = KnzJson.decodeFromString<L10n>("""{"ja":"Main Hall","en":"Main Hall","_fallback":["ja"]}""")
        assertNull(fallback.secondaryJa(Lang.Ko))
    }

    @Test
    fun ui_copy_without_chinese_or_korean_falls_back_to_english() {
        val back = L10n("戻る", "Back")
        assertEquals("Back", back.get(Lang.ZhHant))
        assertEquals("Back", back.get(Lang.Ko))
        assertEquals("戻る", back.get(Lang.Ja))
    }
}
