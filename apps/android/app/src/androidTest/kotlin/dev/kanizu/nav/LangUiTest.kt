package dev.kanizu.nav

import androidx.compose.foundation.layout.Column
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.text.intl.LocaleList
import androidx.test.ext.junit.runners.AndroidJUnit4
import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.L10n
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.ui.BilingualTitle
import dev.kanizu.nav.ui.JapaneseSignage
import dev.kanizu.nav.ui.LangRow
import dev.kanizu.nav.ui.SIGNAGE_JA_TAG
import dev.kanizu.nav.ui.langRowTag
import dev.kanizu.nav.ui.localeList
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** The five-language picker and the Japanese physical-signage second line, on a device. */
@RunWith(AndroidJUnit4::class)
class LangUiTest {
    @get:Rule
    val compose = createComposeRule()

    private val gate = KnzJson.decodeFromString<L10n>(
        """{"ja":"中央改札","en":"Central Gate","zh-Hant":"中央改札","zh-Hans":"中央改札","ko":"Central Gate"}""",
    )

    @Test
    fun the_picker_lists_five_autonyms_and_switches_language() {
        var lang by mutableStateOf(Lang.Ja)
        compose.setContent {
            Column { for (option in Lang.entries) LangRow(option, option == lang) { lang = option } }
        }
        for (option in Lang.entries) compose.onNodeWithText(option.autonym).assertExists()
        compose.onNodeWithTag(langRowTag(Lang.Ja)).assertIsSelected()
        compose.onNodeWithTag(langRowTag(Lang.ZhHant)).performClick()
        compose.runOnIdle { assertEquals(Lang.ZhHant, lang) }
        compose.onNodeWithTag(langRowTag(Lang.ZhHant)).assertIsSelected()
        compose.onNodeWithTag(langRowTag(Lang.Ja)).assertIsNotSelected()
        compose.onNodeWithTag(langRowTag(Lang.Ko)).performClick()
        compose.runOnIdle { assertEquals(Lang.Ko, lang) }
    }

    @Test
    fun a_translated_name_carries_the_japanese_sign_as_its_second_line() {
        var lang by mutableStateOf(Lang.En)
        compose.setContent { BilingualTitle(gate, lang) }
        compose.onNodeWithText("Central Gate").assertExists()
        compose.onNodeWithTag(SIGNAGE_JA_TAG).assertExists()
        compose.onNodeWithText("中央改札").assertExists()

        // In Chinese the Kanji sign is the name itself: no second line.
        compose.runOnIdle { lang = Lang.ZhHant }
        compose.onAllNodesWithTag(SIGNAGE_JA_TAG).assertCountEquals(0)
        compose.onNodeWithText("中央改札").assertExists()

        compose.runOnIdle { lang = Lang.Ko }
        compose.onNodeWithTag(SIGNAGE_JA_TAG).assertExists()

        // In Japanese, English sits under the name instead.
        compose.runOnIdle { lang = Lang.Ja }
        compose.onAllNodesWithTag(SIGNAGE_JA_TAG).assertCountEquals(0)
        compose.onNodeWithText("Central Gate").assertExists()
    }

    @Test
    fun han_glyph_locales_follow_the_bcp47_tags() {
        assertEquals(LocaleList("zh-Hant"), Lang.ZhHant.localeList())
        assertEquals(LocaleList("zh-Hans"), Lang.ZhHans.localeList())
        assertEquals(LocaleList("ko"), Lang.Ko.localeList())
        assertEquals(LocaleList("ja"), JapaneseSignage)
    }
}
