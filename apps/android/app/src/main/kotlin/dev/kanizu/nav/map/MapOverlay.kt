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
import kotlin.math.min

/**
 * What the library leaves to the platform: label text and the position dot,
 * drawn where the latest frame put them. Text is laid out once per label and
 * language and only moved afterwards.
 */
@Composable
fun MapOverlay(frame: MapFrame?, catalog: List<LabelInfo>, lang: Lang, modifier: Modifier = Modifier) {
    val measurer = rememberTextMeasurer(cacheSize = 256)
    val layouts = remember(catalog, lang) { HashMap<Int, Pair<TextLayoutResult, TextLayoutResult?>>() }
    Canvas(modifier) {
        frame ?: return@Canvas
        for (label in frame.labels.asReversed()) {
            val info = catalog.getOrNull(label.labelId) ?: continue
            val text = info.name?.get(lang)?.takeIf { it.isNotBlank() } ?: continue
            val (fill, halo) = layouts.getOrPut(label.labelId * 4 + (if (label.selected) 1 else 0) + (if (label.floorTag) 2 else 0)) {
                val style = styleFor(label)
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
            if (label.floorTag) {
                val pad = Offset(8.dp.toPx(), 3.dp.toPx())
                drawRoundRect(
                    color = SnColor.ink,
                    topLeft = topLeft - pad,
                    size = Size(fill.size.width + pad.x * 2, fill.size.height + pad.y * 2),
                    cornerRadius = CornerRadius(6.dp.toPx()),
                )
            }
            // The halo: the name in paper, nudged a point and a half round all eight ways.
            halo?.let { h ->
                val r = 1.5.dp.toPx()
                for ((dx, dy) in HALO) drawText(h, topLeft = topLeft + Offset(dx * r, dy * r))
            }
            drawText(fill, topLeft = topLeft)
        }
        frame.position?.let { drawPosition(it) }
    }
}

private val HALO = listOf(-1f to -1f, 0f to -1f, 1f to -1f, -1f to 0f, 1f to 0f, -1f to 1f, 0f to 1f, 1f to 1f)

private fun styleFor(label: MapFrame.LabelAnchor): TextStyle = when {
    label.floorTag -> TextStyle(fontSize = 12.sp, fontWeight = FontWeight.Bold)
    label.selected -> TextStyle(fontSize = 13.sp, fontWeight = FontWeight.Bold)
    label.tier == 0 -> TextStyle(fontSize = 13.sp, fontWeight = FontWeight.Bold)
    label.tier == 1 -> TextStyle(fontSize = 12.sp, fontWeight = FontWeight.Medium)
    else -> TextStyle(fontSize = 11.5.sp, fontWeight = FontWeight.Medium)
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
