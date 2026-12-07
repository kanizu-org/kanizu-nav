package dev.kanizu.nav.map

import android.graphics.Bitmap
import android.util.LruCache

/**
 * Byte-budgeted cache of rendered label bitmaps keyed by
 * `(packageGeneration, locale, theme, dpr)`, capped at 4 MiB.
 */
class LabelBitmapCache {
    data class Key(val labelId: Int, val degrade: Int, val routeFloor: Boolean)

    private val cache = object : LruCache<Key, Bitmap>(MAX_BYTES) {
        override fun sizeOf(key: Key, value: Bitmap): Int = value.allocationByteCount
    }

    private var generation: Long = 0
    private var theme: Int = 0
    private var locale: Int = 0
    private var dpr: Int = 0

    fun invalidateIfNeeded(generation: Long, theme: Int, locale: Int, dpr: Int) {
        if (this.generation != generation || this.theme != theme || this.locale != locale || this.dpr != dpr) {
            cache.evictAll()
            this.generation = generation
            this.theme = theme
            this.locale = locale
            this.dpr = dpr
        }
    }

    operator fun get(key: Key): Bitmap? = cache.get(key)

    operator fun set(key: Key, bitmap: Bitmap) {
        cache.put(key, bitmap)
    }

    fun currentSize(): Int = cache.size()
    fun maxSize(): Int = cache.maxSize()

    companion object {
        const val MAX_BYTES = 4 * 1024 * 1024
    }
}

/** Non-blue category dot palette: colours that never collide with the route ribbon. */
object DotPalette {
    const val TRANSIT = 0xFF197982.toInt()
    const val FACILITY = 0xFF5A6B78.toInt()
    const val EMERGENCY = 0xFFC8321F.toInt()
    const val RETAIL = 0xFF8A6D3B.toInt()

    fun colorFor(category: String?): Int = when (category) {
        "exit", "gate", "platform", "elevator", "bus", "taxi" -> TRANSIT
        "restroom", "locker", "atm", "nursing_room", "waiting_room" -> FACILITY
        "first_aid", "aed", "information" -> EMERGENCY
        "food", "shop" -> RETAIL
        else -> FACILITY
    }
}
