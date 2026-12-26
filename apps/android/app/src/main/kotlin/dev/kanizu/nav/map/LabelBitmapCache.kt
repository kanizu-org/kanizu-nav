package dev.kanizu.nav.map

import android.graphics.Bitmap
import androidx.collection.LruCache
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap

/**
 * Byte-budgeted LRU cache of pre-rendered haloed label bitmaps keyed by
 * `(packageGeneration, locale, theme, dpr)` plus per-label
 * `(labelId, degrade, routeFloor, selected, fontScale, hasLogo)`, strictly capped at 4 MiB.
 */
class LabelBitmapCache(private val maxBytes: Int = MAX_BYTES) {
    data class Key(
        val labelId: Int,
        val degrade: Int,
        val routeFloor: Boolean,
        val selected: Boolean,
        val fontScale: Float,
        val hasLogo: Boolean = false,
    )

    class Entry(
        val bitmap: Bitmap?,
        val imageBitmap: ImageBitmap?,
        val widthPx: Int,
        val heightPx: Int,
        val byteCount: Int,
    ) {
        companion object {
            fun fromBitmap(bitmap: Bitmap): Entry {
                val bytes = bitmap.allocationByteCount.coerceAtLeast(bitmap.width * bitmap.height * 4).coerceAtLeast(1)
                return Entry(
                    bitmap = bitmap,
                    imageBitmap = bitmap.asImageBitmap(),
                    widthPx = bitmap.width,
                    heightPx = bitmap.height,
                    byteCount = bytes,
                )
            }
        }
    }

    private val cache = object : LruCache<Key, Entry>(maxBytes) {
        override fun sizeOf(key: Key, value: Entry): Int = value.byteCount.coerceAtLeast(1)
    }

    private var generation: Long = Long.MIN_VALUE
    private var theme: Int = Int.MIN_VALUE
    private var locale: Int = Int.MIN_VALUE
    private var dpr: Int = Int.MIN_VALUE

    fun invalidateIfNeeded(generation: Long, theme: Int, locale: Int, dpr: Int) {
        if (this.generation != generation || this.theme != theme || this.locale != locale || this.dpr != dpr) {
            cache.evictAll()
            this.generation = generation
            this.theme = theme
            this.locale = locale
            this.dpr = dpr
        }
    }

    operator fun get(key: Key): Entry? = cache[key]

    operator fun set(key: Key, entry: Entry) {
        if (entry.byteCount > maxBytes) return
        cache.put(key, entry)
    }

    fun putBitmap(key: Key, bitmap: Bitmap): Entry {
        val entry = Entry.fromBitmap(bitmap)
        if (entry.byteCount <= maxBytes) {
            cache.put(key, entry)
        }
        return entry
    }

    fun clear() {
        cache.evictAll()
    }

    fun currentSize(): Int = cache.size()
    fun maxSize(): Int = cache.maxSize()

    companion object {
        const val MAX_BYTES = 4 * 1024 * 1024
    }
}

/** Non-blue category dot palette: colours that never collide with the `#1A73E8` / `#5B9BFF` route ribbon. */
object DotPalette {
    const val TRANSIT = 0xFF197982.toInt()
    const val FACILITY = 0xFF5A6B78.toInt()
    const val EMERGENCY = 0xFFC8321F.toInt()
    const val RETAIL = 0xFF8A6D3B.toInt()

    fun colorFor(category: String?): Int = when (category) {
        "exit", "gate", "platform", "elevator", "escalator", "stairs", "ticketing", "bus", "taxi", "information" -> TRANSIT
        "restroom", "locker", "atm", "nursing_room", "waiting_room" -> FACILITY
        "first_aid", "aed" -> EMERGENCY
        "food", "shop" -> RETAIL
        else -> FACILITY
    }
}
