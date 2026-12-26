package dev.kanizu.nav.map

import android.graphics.Bitmap
import android.graphics.Canvas as AndroidCanvas
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.Typeface
import android.os.LocaleList
import android.provider.Settings
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import dev.kanizu.nav.core.LabelInfo
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.MapFrame
import dev.kanizu.nav.ui.SnColor
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * What the library leaves to the platform: cached haloed label bitmaps,
 * 4-level degradation cascade (Full / Name / Icon / Dot), 3D floor tags with
 * route-floor accent rings, and the position dot. Each haloed label is
 * rasterized once into [LabelBitmapCache] (<= 4 MiB) and blitted per frame.
 */
@Composable
fun MapOverlay(
    frame: MapFrame?,
    catalog: List<LabelInfo>,
    lang: Lang,
    modifier: Modifier = Modifier,
    relocatedSeq: Int = 0,
    bitmapCache: LabelBitmapCache = remember { LabelBitmapCache() },
    buildingLogos: Map<String, Bitmap> = emptyMap(),
) {
    val densityObj = LocalDensity.current
    val context = LocalContext.current
    // Map labels follow the font scale, but no further than half again their size: the map stays legible.
    val scale = densityObj.fontScale.coerceAtMost(MAX_LABEL_SCALE)
    val darkTheme = isSystemInDarkTheme()
    val themeKey = if (darkTheme) 1 else 0
    val dprKey = (densityObj.density * 100f).roundToInt()
    val reducedMotion = remember(context) {
        try {
            Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
        } catch (_: Throwable) {
            false
        }
    }
    val relocateAlpha = remember { Animatable(1f) }
    LaunchedEffect(relocatedSeq) {
        if (relocatedSeq > 0 && !reducedMotion) {
            relocateAlpha.snapTo(0.15f)
            relocateAlpha.animateTo(1f, animationSpec = tween(durationMillis = 320))
        } else {
            relocateAlpha.snapTo(1f)
        }
    }

    DisposableEffect(bitmapCache) {
        onDispose { bitmapCache.clear() }
    }

    Canvas(modifier) {
        frame ?: return@Canvas
        bitmapCache.invalidateIfNeeded(frame.packageGeneration, themeKey, lang.ordinal, dprKey)

        // Only a puck that is drawn at full strength pushes names aside: not one off screen or on another storey.
        val dot = frame.position?.takeIf { it.onScreen && it.floorShown }?.let { Offset(pt(it.xPt), pt(it.yPt)) }
        val dotClearance = DOT_CLEARANCE_PT.dp.toPx()

        for (label in frame.labels.asReversed()) {
            val info = catalog.getOrNull(label.labelId) ?: continue
            val at = Offset(pt(label.xPt), pt(label.yPt))
            val effectiveAlpha = (if (label.leaving) label.alpha * LEAVING_ALPHA_SCALE else label.alpha).coerceIn(0f, 1f)
            if (effectiveAlpha <= 0.005f) continue

            val degrade = if (label.floorTag) MapFrame.DEGRADE_FULL else label.degradeLevel

            // Level 3: non-blue category dot (no bitmap needed).
            if (!label.floorTag && degrade == MapFrame.DEGRADE_DOT) {
                val dotR = 4.dp.toPx()
                if (dot != null && !label.selected && boxNearPoint(at.x, at.y, dotR, dotR, dot.x, dot.y, dotClearance)) continue
                val fill = Color(DotPalette.colorFor(info.category))
                drawCircle(SnColor.surface.copy(alpha = effectiveAlpha), radius = dotR + 1.5.dp.toPx(), center = at)
                drawCircle(fill.copy(alpha = effectiveAlpha), radius = dotR, center = at)
                continue
            }

            val text = info.name?.get(lang)?.takeIf { it.isNotBlank() }
            if (text == null && degrade != MapFrame.DEGRADE_ICON) continue

            val logo = if (info.isBuilding && !label.floorTag && degrade != MapFrame.DEGRADE_ICON) {
                info.logo?.let { buildingLogos[it] }
            } else {
                null
            }
            val key = LabelBitmapCache.Key(
                labelId = label.labelId,
                degrade = degrade,
                routeFloor = label.routeFloor,
                selected = label.selected,
                fontScale = scale,
                hasLogo = logo != null,
            )
            val entry = bitmapCache[key] ?: run {
                val bmp = rasterizeLabelBitmap(
                    label = label,
                    info = info,
                    text = text.orEmpty(),
                    lang = lang,
                    degrade = degrade,
                    density = density,
                    fontScale = scale,
                    logo = logo,
                )
                bitmapCache.putBitmap(key, bmp)
            }
            val img = entry.imageBitmap ?: continue

            val halfW = entry.widthPx / 2f
            val halfH = entry.heightPx / 2f
            val center = if (info.isBuilding) at else sideAdjustedCenter(at, entry.widthPx.toFloat(), entry.heightPx.toFloat(), label, degrade, density)
            if (dot != null && !label.selected && boxNearPoint(center.x, center.y, halfW, halfH, dot.x, dot.y, dotClearance)) continue

            val topLeft = IntOffset((center.x - halfW).roundToInt(), (center.y - halfH).roundToInt())
            drawImage(image = img, dstOffset = topLeft, alpha = effectiveAlpha)
        }
        frame.position?.let { drawPosition(it, relocateAlpha.value) }
    }
}

/** Shifts a text label bitmap according to the library's 4 sticky placement sides (`Right`/`Left`/`Top`/`Bottom`). */
private fun sideAdjustedCenter(
    anchor: Offset,
    widthPx: Float,
    heightPx: Float,
    label: MapFrame.LabelAnchor,
    degrade: Int,
    density: Float,
): Offset {
    if (label.floorTag || degrade >= MapFrame.DEGRADE_ICON) return anchor
    val anchorPad = min(widthPx * 0.5f, 14f * density)
    val vPad = min(heightPx * 0.5f, 6f * density)
    return when (label.stickySide) {
        MapFrame.SIDE_LEFT -> Offset(anchor.x + anchorPad - widthPx * 0.5f, anchor.y)
        MapFrame.SIDE_TOP -> Offset(anchor.x, anchor.y + vPad - heightPx * 0.5f)
        MapFrame.SIDE_BOTTOM -> Offset(anchor.x, anchor.y - vPad + heightPx * 0.5f)
        else -> Offset(anchor.x - anchorPad + widthPx * 0.5f, anchor.y)
    }
}

/** Rasterizes one label (floor tag, icon pill, compact name, or full haloed label) into a cached ARGB_8888 bitmap. */
private fun rasterizeLabelBitmap(
    label: MapFrame.LabelAnchor,
    info: LabelInfo,
    text: String,
    lang: Lang,
    degrade: Int,
    density: Float,
    fontScale: Float,
    logo: Bitmap? = null,
): Bitmap {
    val tier = label.stickyTier
    if (!label.floorTag && degrade == MapFrame.DEGRADE_ICON) {
        val sizePx = ceil(26f * density).toInt().coerceAtLeast(1)
        val bmp = Bitmap.createBitmap(sizePx, sizePx, Bitmap.Config.ARGB_8888)
        val canvas = AndroidCanvas(bmp)
        val cx = sizePx / 2f
        val cy = sizePx / 2f
        val r = 10f * density
        val borderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = SnColor.surface.toArgb()
            style = Paint.Style.FILL
        }
        val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = if (label.selected) SnColor.brand.toArgb() else DotPalette.colorFor(info.category)
            style = Paint.Style.FILL
        }
        canvas.drawCircle(cx, cy, r + 2f * density, borderPaint)
        canvas.drawCircle(cx, cy, r, fillPaint)
        val glyph = (text.firstOrNull() ?: '•').uppercaseChar().toString()
        val glyphPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = SnColor.onAccent.toArgb()
            textSize = 11f * density * fontScale
            typeface = Typeface.DEFAULT_BOLD
            textAlign = Paint.Align.CENTER
            textLocales = LocaleList.forLanguageTags(lang.bcp47)
        }
        val fm = glyphPaint.fontMetrics
        canvas.drawText(glyph, cx, cy - (fm.ascent + fm.descent) / 2f, glyphPaint)
        return bmp
    }

    val spSize = when {
        label.floorTag -> 12f
        label.selected || tier == 0 -> 13f
        tier == 1 -> 12f
        else -> 11.5f
    }
    val bold = label.floorTag || label.selected || tier == 0
    val displayText = if (!label.floorTag && degrade == MapFrame.DEGRADE_NAME && text.length > 10) {
        text.take(9).trimEnd() + "…"
    } else {
        text
    }

    val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        textSize = spSize * density * fontScale
        typeface = if (bold) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
        textLocales = LocaleList.forLanguageTags(lang.bcp47)
        color = when {
            label.floorTag -> SnColor.onAccent.toArgb()
            label.selected -> SnColor.brandInk.toArgb()
            tier == 0 -> SnColor.ink.toArgb()
            else -> SnColor.ink2.toArgb()
        }
    }
    val fm = fillPaint.fontMetrics
    val textW = fillPaint.measureText(displayText)
    val textH = fm.descent - fm.ascent

    if (label.floorTag) {
        val ringExtra = if (label.routeFloor) 2.5f * density else 0f
        val padX = 8f * density
        val padY = 3f * density
        val w = ceil(textW + (padX + ringExtra) * 2f).toInt().coerceAtLeast(1)
        val h = ceil(textH + (padY + ringExtra) * 2f).toInt().coerceAtLeast(1)
        val bmp = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
        val canvas = AndroidCanvas(bmp)
        val plate = RectF(ringExtra, ringExtra, w - ringExtra, h - ringExtra)
        val radius = 6f * density
        val platePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = SnColor.ink.toArgb()
            style = Paint.Style.FILL
        }
        canvas.drawRoundRect(plate, radius, radius, platePaint)
        if (label.routeFloor) {
            val ringPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                color = SnColor.route.toArgb()
                style = Paint.Style.STROKE
                strokeWidth = 2f * density
            }
            val ringRect = RectF(1f * density, 1f * density, w - 1f * density, h - 1f * density)
            canvas.drawRoundRect(ringRect, radius + 1.5f * density, radius + 1.5f * density, ringPaint)
        }
        val baseline = ringExtra + padY - fm.ascent
        canvas.drawText(displayText, ringExtra + padX, baseline, fillPaint)
        return bmp
    }

    val haloStroke = 3f * density
    val haloPad = haloStroke
    val poiDot = degrade == MapFrame.DEGRADE_FULL && !info.isBuilding
    val activeLogo = if (info.isBuilding) logo else null
    val hasLogo = activeLogo != null
    val sprite = computeLabelSpriteSize(
        textWidthPx = textW,
        textHeightPx = textH,
        haloPadPx = haloPad,
        density = density,
        poiDot = poiDot,
        hasLogo = hasLogo,
    )
    val w = sprite.widthPx
    val h = sprite.heightPx
    val bmp = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
    val canvas = AndroidCanvas(bmp)
    val baseline = if (hasLogo) (h - textH) * 0.5f - fm.ascent else haloPad - fm.ascent
    val textX = haloPad + sprite.leadPx

    if (activeLogo != null) {
        val fit = fitLogoBox(activeLogo.width.toFloat(), activeLogo.height.toFloat(), sprite.logoBoxPx)
        val logoLeft = haloPad + fit.x
        val logoTop = (h - sprite.logoBoxPx) * 0.5f + fit.y
        val dst = RectF(logoLeft, logoTop, logoLeft + fit.w, logoTop + fit.h)
        val logoPaint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
        canvas.drawBitmap(activeLogo, null, dst, logoPaint)
    } else if (poiDot) {
        val dotCy = h / 2f
        val dotCx = haloPad + 4f * density
        val dotR = 3.5f * density
        val ringPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = SnColor.paper.toArgb()
            style = Paint.Style.FILL
        }
        val dotPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = if (label.selected) SnColor.brand.toArgb() else DotPalette.colorFor(info.category)
            style = Paint.Style.FILL
        }
        canvas.drawCircle(dotCx, dotCy, dotR + 1.5f * density, ringPaint)
        canvas.drawCircle(dotCx, dotCy, dotR, dotPaint)
    }

    // Single stroked paper halo pass baked once into the cached bitmap.
    val haloPaint = Paint(fillPaint).apply {
        color = SnColor.paper.toArgb()
        style = Paint.Style.STROKE
        strokeWidth = haloStroke
        strokeJoin = Paint.Join.ROUND
        strokeCap = Paint.Cap.ROUND
    }
    canvas.drawText(displayText, textX, baseline, haloPaint)
    canvas.drawText(displayText, textX, baseline, fillPaint)
    return bmp
}

/** The puck's outer edge (its 11.5 pt shadow) plus a little air, in points. */
private const val DOT_CLEARANCE_PT = 15f

/** Opacity multiplier applied when a label carries `KNZ_LABEL_LEAVING`. */
private const val LEAVING_ALPHA_SCALE = 0.45f

/**
 * True when the box centred on ([cx], [cy]) with half-extents [halfW] × [halfH]
 * comes within [radius] of ([px], [py]). Any one unit, as long as it is the same throughout.
 */
internal fun boxNearPoint(cx: Float, cy: Float, halfW: Float, halfH: Float, px: Float, py: Float, radius: Float): Boolean {
    val dx = (abs(px - cx) - halfW).coerceAtLeast(0f)
    val dy = (abs(py - cy) - halfH).coerceAtLeast(0f)
    return dx * dx + dy * dy < radius * radius
}

private const val MAX_LABEL_SCALE = 1.5f

/** The you-are-here puck: accuracy disc, white ring, route-blue (or muted slate when stale) dot, and a heading cone when fresh. */
private fun DrawScope.drawPosition(p: MapFrame.PositionAnchor, fadeScale: Float = 1f) {
    val c = Offset(pt(p.xPt), pt(p.yPt))
    val alpha = (if (p.floorShown) 1f else 0.4f) * fadeScale.coerceIn(0f, 1f)
    val tint = if (p.stale) SnColor.ink3 else SnColor.route
    val accuracy = min(pt(p.accuracyRadiusPt), size.maxDimension)
    if (accuracy > 14.dp.toPx()) {
        drawCircle(tint.copy(alpha = 0.14f * alpha), accuracy, c)
        drawCircle(tint.copy(alpha = 0.28f * alpha), accuracy, c, style = Stroke(width = 1.dp.toPx()))
    }
    if (!p.stale) {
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
    }
    drawCircle(SnColor.ink.copy(alpha = 0.18f * alpha), 11.5.dp.toPx(), c + Offset(0f, 1.dp.toPx()))
    drawCircle(SnColor.surface.copy(alpha = alpha), 10.dp.toPx(), c)
    drawCircle(tint.copy(alpha = alpha), 7.dp.toPx(), c)
}

/** Points to pixels: the map's logical points are Android's dp (the viewport's scale_factor is the density). */
private fun DrawScope.pt(v: Float) = v * density
