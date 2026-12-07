package dev.kanizu.nav.ui

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import androidx.collection.LruCache
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * Hero photos from the place-content sidecar, decoded downsampled to fit 800×450 and kept
 * in a least-recently-used cache budgeted at 6 MiB of bitmap memory. Keys carry the
 * sidecar's token ([dev.kanizu.nav.state.PlaceContent.heroKey]), and the cache is emptied
 * whenever the station or its sidecar changes.
 */
class HeroPhotoCache(maxBytes: Int = MAX_BYTES) {
    class Photo(val bitmap: Bitmap?, val image: ImageBitmap?, val byteCount: Int) {
        companion object {
            fun of(bitmap: Bitmap): Photo =
                Photo(bitmap, bitmap.asImageBitmap(), bitmap.allocationByteCount.coerceAtLeast(bitmap.width * bitmap.height * 4).coerceAtLeast(1))
        }
    }

    private val cache = object : LruCache<String, Photo>(maxBytes) {
        override fun sizeOf(key: String, value: Photo): Int = value.byteCount.coerceAtLeast(1)
    }

    operator fun get(key: String): Photo? = cache[key]

    operator fun set(key: String, photo: Photo) {
        cache.put(key, photo)
    }

    fun clear() = cache.evictAll()

    fun maxSize(): Int = cache.maxSize()

    fun currentSize(): Int = cache.size()

    /** The photo of [key], decoding [read]'s bytes on a miss; null when there is none or it is not an image. */
    fun load(key: String, read: () -> ByteArray?): Photo? {
        cache[key]?.let { return it }
        val bitmap = read()?.let(::decode) ?: return null
        return Photo.of(bitmap).also { cache.put(key, it) }
    }

    companion object {
        const val MAX_BYTES = 6 * 1024 * 1024
        const val MAX_WIDTH = 800
        const val MAX_HEIGHT = 450

        /** The largest size within `maxW × maxH` keeping the aspect ratio; never upscales. */
        fun fitWithin(width: Int, height: Int, maxW: Int = MAX_WIDTH, maxH: Int = MAX_HEIGHT): Pair<Int, Int> {
            val scale = min(1.0, min(maxW.toDouble() / width, maxH.toDouble() / height))
            return max(1, (width * scale).roundToInt()) to max(1, (height * scale).roundToInt())
        }

        /** The largest power-of-two `inSampleSize` that still leaves the image at least its [fitWithin] size. */
        fun sampleSize(width: Int, height: Int, maxW: Int = MAX_WIDTH, maxH: Int = MAX_HEIGHT): Int {
            val (w, h) = fitWithin(width, height, maxW, maxH)
            var sample = 1
            while (width / (sample * 2) >= w && height / (sample * 2) >= h) sample *= 2
            return sample
        }

        /** Decodes [bytes] subsampled, then scales the result down to fit 800×450 exactly. */
        fun decode(bytes: ByteArray): Bitmap? {
            if (bytes.isEmpty()) return null
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
            if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
            val options = BitmapFactory.Options().apply { inSampleSize = sampleSize(bounds.outWidth, bounds.outHeight) }
            val sampled = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options) ?: return null
            val (w, h) = fitWithin(sampled.width, sampled.height)
            if (w == sampled.width && h == sampled.height) return sampled
            return Bitmap.createScaledBitmap(sampled, w, h, true).also { if (it !== sampled) sampled.recycle() }
        }
    }
}
