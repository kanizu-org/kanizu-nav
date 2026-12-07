package dev.kanizu.nav.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.state.ContentRecord
import dev.kanizu.nav.state.PlaceContent
import dev.kanizu.nav.state.PlaceContentStrings
import dev.kanizu.nav.state.StoreSections
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * The hero photo of [poiId] from the sidecar: from [cache], else read with [read] and decoded
 * off the main thread. Null while it loads, and for a place without one.
 */
@Composable
fun rememberHeroPhoto(cache: HeroPhotoCache, content: PlaceContent, poiId: String, read: (String) -> ByteArray?): ImageBitmap? {
    val hasHero = StoreSections.of(content[poiId]).hero
    val key = content.heroKey(poiId)
    val photo by produceState(if (hasHero) cache[key]?.image else null, key, hasHero) {
        value = if (hasHero) withContext(Dispatchers.IO) { cache.load(key) { read(poiId) } }?.image else null
    }
    return photo
}

/** The one-line digest a result row shows under its name: the summary, then up to three badges. */
fun contentLine(record: ContentRecord?, lang: Lang): String? {
    if (record == null) return null
    val parts = listOfNotNull(record.summary?.takeIf { it.isNotBlank() }) + record.contentBadges.take(3).map { it.label.get(lang) }
    return parts.takeIf { it.isNotEmpty() }?.joinToString(" · ")
}

/** A 16:9 hero photo, cropped to fill. */
@Composable
internal fun HeroPhoto(image: ImageBitmap, label: String, modifier: Modifier = Modifier) {
    Image(
        bitmap = image,
        contentDescription = label,
        contentScale = ContentScale.Crop,
        modifier = modifier.fillMaxWidth().aspectRatio(16f / 9f).clip(RoundedCornerShape(SnRadius.md)).testTag("content.hero"),
    )
}

/** The rich sections of a place's detail sheet, each only when its data is there. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun PlaceContentSections(record: ContentRecord, hero: ImageBitmap?, title: String, lang: Lang) {
    val sections = StoreSections.of(record)
    if (!sections.any) return
    val uri = LocalUriHandler.current
    Column(Modifier.padding(horizontal = SnSpace.s4), verticalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
        if (sections.hero && hero != null) HeroPhoto(hero, title)
        if (sections.summary) {
            Text(record.summary.orEmpty(), style = SnText.callout, color = SnColor.ink, modifier = Modifier.testTag("content.summary"))
        }
        if (sections.badges) {
            FlowRow(Modifier.testTag("content.badges"), horizontalArrangement = Arrangement.spacedBy(SnSpace.s1), verticalArrangement = Arrangement.spacedBy(SnSpace.s1)) {
                for (badge in record.contentBadges) Tag(badge.label.get(lang), bg = SnColor.brandSoft, fg = SnColor.brandInk)
            }
        }
        if (sections.hours) {
            Row(Modifier.testTag("content.hours"), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
                Text(PlaceContentStrings.hours.get(lang), style = SnText.footnote.copy(fontWeight = FontWeight.SemiBold), color = SnColor.ink2)
                Text(record.hours.orEmpty(), style = SnText.footnote, color = SnColor.ink2)
            }
        }
        if (sections.description) {
            Text(record.description.orEmpty(), style = SnText.footnote, color = SnColor.ink2, modifier = Modifier.testTag("content.description"))
        }
        if (sections.contact) {
            Row(Modifier.testTag("content.contact"), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
                record.phone?.takeIf { it.isNotBlank() }?.let { phone ->
                    SnButton("${PlaceContentStrings.call.get(lang)} $phone", ButtonKind.Soft, small = true, onClick = { runCatching { uri.openUri("tel:${phone.filter { it.isDigit() || it == '+' }}") } })
                }
                record.url?.takeIf { it.startsWith("https://") }?.let { url ->
                    SnButton(PlaceContentStrings.website.get(lang), ButtonKind.Soft, small = true, onClick = { runCatching { uri.openUri(url) } })
                }
            }
        }
    }
}

/** The second line of a result card: the [contentLine] when the place has rich content. */
@Composable
internal fun ContentLine(record: ContentRecord?, lang: Lang) {
    val line = contentLine(record, lang) ?: return
    Text(line, style = SnText.caption, color = SnColor.ink2, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.testTag("content.line"))
}
