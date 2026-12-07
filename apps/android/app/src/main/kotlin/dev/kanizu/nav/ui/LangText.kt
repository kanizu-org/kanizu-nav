package dev.kanizu.nav.ui

import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.intl.LocaleList
import androidx.compose.ui.text.style.TextOverflow
import dev.kanizu.nav.core.Lang

/** BCP-47 locale list for [Lang], so Han glyphs take their Japanese, Traditional, Simplified or Korean forms. */
fun Lang.localeList(): LocaleList = LocaleList(bcp47)

/** The Japanese physical-signage line is always set in Japanese glyphs, whatever the UI language. */
val JapaneseSignage: LocaleList = LocaleList("ja")

/** [this] style, shaped for [lang]'s Han glyphs. */
fun TextStyle.inLang(lang: Lang): TextStyle = copy(localeList = lang.localeList())

/** Test tag on the Japanese physical-signage second line. */
const val SIGNAGE_JA_TAG = "signage-ja"

/**
 * The Japanese physical-signage second line under a translated name: what the sign in front of
 * the visitor says, in Japanese glyphs.
 */
@Composable
fun SignageJa(text: String, style: TextStyle, color: androidx.compose.ui.graphics.Color, modifier: Modifier = Modifier) {
    Text(
        text,
        style = style.copy(localeList = JapaneseSignage),
        color = color,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
        modifier = modifier.testTag(SIGNAGE_JA_TAG),
    )
}
