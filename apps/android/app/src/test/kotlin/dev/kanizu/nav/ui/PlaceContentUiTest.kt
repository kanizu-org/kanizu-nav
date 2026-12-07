package dev.kanizu.nav.ui

import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.state.ContentRecord
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Test

class PlaceContentUiTest {
    private fun photo(bytes: Int) = HeroPhotoCache.Photo(bitmap = null, image = null, byteCount = bytes)

    @Test
    fun hero_cache_evicts_least_recently_used_within_6_mib() {
        val cache = HeroPhotoCache()
        assertEquals(6 * 1024 * 1024, cache.maxSize())
        // An 800×450 ARGB_8888 photo: 1,440,000 B, so four fit and a fifth evicts one.
        val each = 800 * 450 * 4
        for (key in listOf("1/a", "1/b", "1/c", "1/d")) cache[key] = photo(each)
        assertEquals(4 * each, cache.currentSize())
        assertNotNull(cache["1/a"]) // touched: "1/b" is now the oldest
        cache["1/e"] = photo(each)
        assert(cache.currentSize() <= HeroPhotoCache.MAX_BYTES)
        assertNull(cache["1/b"])
        assertNotNull(cache["1/a"])
        assertNotNull(cache["1/e"])

        cache.clear()
        assertEquals(0, cache.currentSize())
        assertNull(cache["1/a"])
    }

    @Test
    fun hero_cache_load_reads_only_on_a_miss_and_skips_non_images() {
        val cache = HeroPhotoCache()
        val cached = photo(10)
        cache["1/a"] = cached
        var reads = 0
        assertSame(cached, cache.load("1/a") { reads++; byteArrayOf(1) })
        assertEquals(0, reads)
        assertNull(cache.load("1/none") { null })
        assertNull(cache.load("1/empty") { ByteArray(0) })
        // Not an image: nothing decodes, nothing is cached.
        assertNull(cache.load("1/junk") { byteArrayOf(1, 2, 3) })
        assertEquals(10, cache.currentSize())
    }

    @Test
    fun hero_photos_fit_800_by_450_with_power_of_two_subsampling() {
        assertEquals(600 to 450, HeroPhotoCache.fitWithin(4000, 3000))
        assertEquals(800 to 450, HeroPhotoCache.fitWithin(1600, 900))
        assertEquals(320 to 200, HeroPhotoCache.fitWithin(320, 200))
        // 4000×3000 → 600×450: halving twice (1000×750) still covers it, a third time would not.
        assertEquals(4, HeroPhotoCache.sampleSize(4000, 3000))
        assertEquals(2, HeroPhotoCache.sampleSize(1600, 900))
        assertEquals(1, HeroPhotoCache.sampleSize(320, 200))
    }

    @Test
    fun result_cards_get_a_content_line_only_from_data() {
        assertNull(contentLine(null, Lang.En))
        assertNull(contentLine(ContentRecord(poiId = "p"), Lang.En))
        assertNull(contentLine(ContentRecord(poiId = "p", summary = "  ", badges = listOf("unknown")), Lang.En))
        assertEquals("Coffee", contentLine(ContentRecord(poiId = "p", summary = "Coffee"), Lang.En))
        val many = ContentRecord(poiId = "p", summary = "Coffee", badges = listOf("stroller", "wifi", "power", "tax_free"))
        // Display order, at most three badges.
        assertEquals("Coffee · Wi-Fi · Tax-free · Power outlets", contentLine(many, Lang.En))
        assertEquals("Wi-Fi · 免税 · 電源あり", contentLine(many.copy(summary = null), Lang.Ja))
    }
}
