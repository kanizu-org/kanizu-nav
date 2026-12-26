package dev.kanizu.nav.map

import android.graphics.Bitmap
import android.graphics.ImageDecoder
import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.LabelInfo
import dev.kanizu.nav.core.LabelLogoReply
import dev.kanizu.nav.ui.HeroPhotoCache
import java.nio.ByteBuffer
import java.util.Base64
import kotlin.math.ceil
import kotlin.math.max
import kotlin.math.min

/** Building logo box edge in logical points (dp), matching the web map (`LOGO_PT`). */
internal const val BUILDING_LOGO_PT = 16f

/** Gap between a building logo and its name in logical points (dp), matching `LOGO_GAP_PT`. */
internal const val BUILDING_LOGO_GAP_PT = 4f

/** Aspect-fitted logo destination box inside a `box × box` square, in the caller's units. */
internal data class LogoBox(val x: Float, val y: Float, val w: Float, val h: Float)

/** Pixel dimensions and leading offset for a haloed text label bitmap. */
internal data class LabelSpriteSize(
    val widthPx: Int,
    val heightPx: Int,
    val leadPx: Float,
    val logoBoxPx: Float,
)

/** Aspect-fits a source image of `naturalWidth × naturalHeight` centered inside a `box × box` square. */
internal fun fitLogoBox(naturalWidth: Float, naturalHeight: Float, box: Float): LogoBox {
    if (!(naturalWidth > 0f && naturalHeight > 0f && naturalWidth.isFinite() && naturalHeight.isFinite())) {
        return LogoBox(0f, 0f, box, box)
    }
    val scale = min(box / naturalWidth, box / naturalHeight)
    val w = naturalWidth * scale
    val h = naturalHeight * scale
    return LogoBox((box - w) * 0.5f, (box - h) * 0.5f, w, h)
}

/**
 * Computes the pixel size and leading offset of a haloed label bitmap.
 * When [hasLogo] is true, adds the `16 pt` logo box and `4 pt` gap to the left of the text
 * and ensures the content height fits at least the `16 pt` logo box.
 */
internal fun computeLabelSpriteSize(
    textWidthPx: Float,
    textHeightPx: Float,
    haloPadPx: Float,
    density: Float,
    poiDot: Boolean,
    hasLogo: Boolean,
): LabelSpriteSize {
    val logoBoxPx = if (hasLogo) BUILDING_LOGO_PT * density else 0f
    val leadPx = when {
        hasLogo -> (BUILDING_LOGO_PT + BUILDING_LOGO_GAP_PT) * density
        poiDot -> 11f * density
        else -> 0f
    }
    val contentHeightPx = if (hasLogo) max(textHeightPx, logoBoxPx) else textHeightPx
    val widthPx = ceil(leadPx + textWidthPx + haloPadPx * 2f).toInt().coerceAtLeast(1)
    val heightPx = ceil(contentHeightPx + haloPadPx * 2f).toInt().coerceAtLeast(1)
    return LabelSpriteSize(widthPx = widthPx, heightPx = heightPx, leadPx = leadPx, logoBoxPx = logoBoxPx)
}

private val PNG_SIGNATURE = byteArrayOf(
    0x89.toByte(), 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A,
)

/** True when [bytes] starts with the 8-byte PNG signature. */
internal fun isPngBytes(bytes: ByteArray): Boolean {
    if (bytes.size < PNG_SIGNATURE.size) return false
    for (i in PNG_SIGNATURE.indices) {
        if (bytes[i] != PNG_SIGNATURE[i]) return false
    }
    return true
}

/**
 * Decodes a PNG building logo from a `map.label_logo` reply.
 * Returns null for missing, non-PNG (including SVG), corrupt base64, or undecodable payloads.
 */
internal fun <T : Any> decodeBuildingLogoPng(
    reply: LabelLogoReply?,
    decode: (ByteArray) -> T?,
): T? {
    val logo = reply?.logo ?: return null
    if (!logo.mime.equals("image/png", ignoreCase = true)) return null
    if (logo.base64.isBlank()) return null
    val bytes = try {
        Base64.getDecoder().decode(logo.base64.trim())
    } catch (_: IllegalArgumentException) {
        return null
    }
    if (!isPngBytes(bytes)) return null
    return runCatching { decode(bytes) }.getOrNull()
}

/** A 16 dp logo needs at most 64 pixels at xxxhdpi, even when the PNG is thousands of pixels wide. */
internal fun logoDecodeSize(width: Int, height: Int): Pair<Int, Int> =
    HeroPhotoCache.fitWithin(width, height, maxW = 64, maxH = 64)

private fun decodeAndroidPng(bytes: ByteArray): Bitmap =
    ImageDecoder.decodeBitmap(ImageDecoder.createSource(ByteBuffer.wrap(bytes))) { decoder, info, _ ->
        val (width, height) = logoDecodeSize(info.size.width, info.size.height)
        decoder.setTargetSize(width, height)
        // The label sprite is rasterized on a software Canvas.
        decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
    }

/**
 * Per-package cache of decoded building logos keyed by the catalog's `logo` path.
 * Each unique path is fetched and decoded at most once per package generation (including failures
 * and SVG logos, which fall back to name-only) and dropped when the package changes.
 */
class BuildingLogoCache<T : Any>(private val decode: (ByteArray) -> T?) {
    private var generation: Long = Long.MIN_VALUE
    private val entries = LinkedHashMap<String, T?>()

    fun resetIfNeeded(generation: Long) {
        if (this.generation != generation) {
            entries.clear()
            this.generation = generation
        }
    }

    /**
     * Fetches and decodes every unique building logo referenced in [catalog] for [generation].
     * Intended to run off the drawing path (e.g. during package load on `Dispatchers.IO`).
     */
    fun loadAll(
        generation: Long,
        catalog: List<LabelInfo>,
        fetch: (labelId: Int) -> String?,
    ): Map<String, T> {
        resetIfNeeded(generation)
        for (info in catalog) {
            if (!info.isBuilding) continue
            val path = info.logo?.takeIf { it.isNotBlank() } ?: continue
            if (entries.containsKey(path)) continue
            val decoded = runCatching {
                val raw = fetch(info.labelId) ?: return@runCatching null
                val reply = KnzJson.decodeFromString<LabelLogoReply>(raw)
                decodeBuildingLogoPng(reply, decode)
            }.getOrNull()
            entries[path] = decoded
        }
        return snapshot()
    }

    fun snapshot(): Map<String, T> {
        if (entries.isEmpty()) return emptyMap()
        val out = LinkedHashMap<String, T>(entries.size)
        for ((path, image) in entries) {
            if (image != null) out[path] = image
        }
        return out
    }

    fun clear() {
        entries.clear()
        generation = Long.MIN_VALUE
    }

    companion object {
        fun forBitmaps(): BuildingLogoCache<Bitmap> = BuildingLogoCache(::decodeAndroidPng)
    }
}
