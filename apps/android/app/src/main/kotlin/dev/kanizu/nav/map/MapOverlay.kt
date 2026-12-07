package dev.kanizu.nav.map

import androidx.compose.foundation.Canvas
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.LabelInfo
import dev.kanizu.nav.core.MapFrame
import dev.kanizu.nav.ui.SnColor
import kotlin.math.abs
import kotlin.math.min

/**
 * What the library leaves to the platform: label text and the position dot,
 * drawn where the latest frame put them. Text is laid out once per label and
 * language and only moved afterwards.
 */
@Composable
fun MapOverlay(frame: MapFrame?, catalog: List<LabelInfo>, lang: Lang, modifier: Modifier = Modifier) {
    val measurer = rememberTextMeasurer(cacheSize = 256)
    // Map labels follow the font scale, but no further than half again their size: the map stays legible.
    val scale = LocalDensity.current.fontScale.coerceAtMost(MAX_LABEL_SCALE)
    val layouts = remember(catalog, lang, scale) { HashMap<Int, Pair<TextLayoutResult, TextLayoutResult?>>() }
    Canvas(modifier) {
        frame ?: return@Canvas
        // Only a puck that is drawn at full strength pushes names aside: not one off screen or on another storey.
        val dot = frame.position?.takeIf { it.onScreen && it.floorShown }?.let { Offset(pt(it.xPt), pt(it.yPt)) }
        val dotClearance = DOT_CLEARANCE_PT.dp.toPx()
        for (label in frame.labels.asReversed()) {
            val info = catalog.getOrNull(label.labelId) ?: continue
            val text = info.name?.get(lang)?.takeIf { it.isNotBlank() } ?: continue
            val (fill, halo) = layouts.getOrPut(label.labelId * 4 + (if (label.selected) 1 else 0) + (if (label.floorTag) 2 else 0)) {
                // Han glyphs in the reading language's regional forms.
                val style = styleFor(label, scale / fontScale).copy(localeList = androidx.compose.ui.text.intl.LocaleList(lang.bcp47))
                if (label.floorTag) {
                    measurer.measure(text, style.copy(color = SnColor.onAccent)) to null
                } else {
                    val ink = if (label.selected) SnColor.brandInk else if (label.tier == 0) SnColor.ink else SnColor.ink2
                    // A paper halo keeps the name legible over any slab colour.
                    measurer.measure(text, style.copy(color = ink)) to
                        measurer.measure(text, style.copy(color = SnColor.paper))
                }
            }
            val at = Offset(pt(label.xPt), pt(label.yPt))
            val topLeft = Offset(at.x - fill.size.width / 2f, at.y - fill.size.height / 2f)
            // The drawn box: the floor tag's plate, or the text with its halo.
            val pad = if (label.floorTag) Offset(8.dp.toPx(), 3.dp.toPx()) else Offset(1.5.dp.toPx(), 1.5.dp.toPx())
            // The library places labels without knowing where the dot is: a name under the puck yields to it.
            // The selected name stays: it is the one the user picked, often the destination they are arriving at.
            if (dot != null && !label.selected && boxNearPoint(at.x, at.y, fill.size.width / 2f + pad.x, fill.size.height / 2f + pad.y, dot.x, dot.y, dotClearance)) continue
            if (label.floorTag) {
                drawRoundRect(
                    color = SnColor.ink,
                    topLeft = topLeft - pad,
                    size = Size(fill.size.width + pad.x * 2, fill.size.height + pad.y * 2),
                    cornerRadius = CornerRadius(6.dp.toPx()),
                    alpha = label.alpha,
                )
            }
            // The halo: the name in paper, nudged a point and a half round all eight ways.
            halo?.let { h ->
                val r = 1.5.dp.toPx()
                for ((dx, dy) in HALO) drawText(h, topLeft = topLeft + Offset(dx * r, dy * r), alpha = label.alpha)
            }
            drawText(fill, topLeft = topLeft, alpha = label.alpha)
        }
        frame.position?.let { drawPosition(it) }
    }
}

/** The puck's outer edge (its 11.5 pt shadow) plus a little air, in points. */
private const val DOT_CLEARANCE_PT = 15f

/**
 * True when the box centred on ([cx], [cy]) with half-extents [halfW] × [halfH]
 * comes within [radius] of ([px], [py]). Any one unit, as long as it is the same throughout.
 */
internal fun boxNearPoint(cx: Float, cy: Float, halfW: Float, halfH: Float, px: Float, py: Float, radius: Float): Boolean {
    val dx = (abs(px - cx) - halfW).coerceAtLeast(0f)
    val dy = (abs(py - cy) - halfH).coerceAtLeast(0f)
    return dx * dx + dy * dy < radius * radius
}

private val HALO = listOf(-1f to -1f, 0f to -1f, 1f to -1f, -1f to 0f, 1f to 0f, -1f to 1f, 0f to 1f, 1f to 1f)

private const val MAX_LABEL_SCALE = 1.5f

/** [capped] is what is left of the font scale after the cap: 1 up to a scale of 1.5, less above it. */
private fun styleFor(label: MapFrame.LabelAnchor, capped: Float): TextStyle = when {
    label.floorTag -> TextStyle(fontSize = 12.sp * capped, fontWeight = FontWeight.Bold)
    label.selected -> TextStyle(fontSize = 13.sp * capped, fontWeight = FontWeight.Bold)
    label.tier == 0 -> TextStyle(fontSize = 13.sp * capped, fontWeight = FontWeight.Bold)
    label.tier == 1 -> TextStyle(fontSize = 12.sp * capped, fontWeight = FontWeight.Medium)
    else -> TextStyle(fontSize = 11.5.sp * capped, fontWeight = FontWeight.Medium)
}

/** The you-are-here puck: accuracy disc, white ring, route-blue dot, and a heading cone when there is one. */
private fun DrawScope.drawPosition(p: MapFrame.PositionAnchor) {
    val c = Offset(pt(p.xPt), pt(p.yPt))
    val alpha = if (p.floorShown) 1f else 0.4f
    val accuracy = min(pt(p.accuracyRadiusPt), size.maxDimension)
    if (accuracy > 14.dp.toPx()) drawCircle(SnColor.route.copy(alpha = 0.14f * alpha), accuracy, c)
    p.headingScreenRad?.let { heading ->
        rotate(Math.toDegrees(heading.toDouble()).toFloat(), c) {
            val cone = Path().apply {
                moveTo(c.x, c.y)
                lineTo(c.x - 14.dp.toPx(), c.y - 30.dp.toPx())
                lineTo(c.x + 14.dp.toPx(), c.y - 30.dp.toPx())
                close()
            }
            drawPath(cone, SnColor.route.copy(alpha = 0.28f * alpha))
        }
    }
    drawCircle(SnColor.ink.copy(alpha = 0.18f * alpha), 11.5.dp.toPx(), c + Offset(0f, 1.dp.toPx()))
    drawCircle(SnColor.surface.copy(alpha = alpha), 10.dp.toPx(), c)
    drawCircle(SnColor.route.copy(alpha = alpha), 7.dp.toPx(), c)
}

/** Points to pixels: the map's logical points are Android's dp (the viewport's scale_factor is the density). */
private fun DrawScope.pt(v: Float) = v * density
