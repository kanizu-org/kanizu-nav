package dev.kanizu.nav.map

import dev.kanizu.nav.core.MapFrame
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.nio.ByteBuffer
import java.nio.ByteOrder

class LabelBitmapCacheTest {
    private fun fakeEntry(bytes: Int) = LabelBitmapCache.Entry(
        bitmap = null,
        imageBitmap = null,
        widthPx = 64,
        heightPx = 32,
        byteCount = bytes,
    )

    @Test
    fun enforces_4_mib_lru_eviction_budget() {
        val cache = LabelBitmapCache()
        assertEquals(4 * 1024 * 1024, cache.maxSize())
        cache.invalidateIfNeeded(generation = 1L, theme = 0, locale = 0, dpr = 300)

        val oneMib = 1024 * 1024
        val k1 = LabelBitmapCache.Key(1, MapFrame.DEGRADE_FULL, false, false, 1f)
        val k2 = LabelBitmapCache.Key(2, MapFrame.DEGRADE_FULL, false, false, 1f)
        val k3 = LabelBitmapCache.Key(3, MapFrame.DEGRADE_FULL, false, false, 1f)
        val k4 = LabelBitmapCache.Key(4, MapFrame.DEGRADE_FULL, false, false, 1f)
        val k5 = LabelBitmapCache.Key(5, MapFrame.DEGRADE_FULL, false, false, 1f)

        cache[k1] = fakeEntry(oneMib)
        cache[k2] = fakeEntry(oneMib)
        cache[k3] = fakeEntry(oneMib)
        cache[k4] = fakeEntry(oneMib)
        assertEquals(4 * oneMib, cache.currentSize())

        // Touch k1 so k2 becomes the LRU entry.
        assertNotNull(cache[k1])
        cache[k5] = fakeEntry(oneMib)

        assertTrue("cache size ${cache.currentSize()} must stay <= 4 MiB", cache.currentSize() <= LabelBitmapCache.MAX_BYTES)
        assertNotNull("recently used k1 stays resident", cache[k1])
        assertNull("LRU k2 evicted", cache[k2])
        assertNotNull("incoming k5 stored", cache[k5])
    }

    @Test
    fun invalidates_on_generation_theme_locale_dpr_and_separates_selected_and_fontScale() {
        val cache = LabelBitmapCache()
        cache.invalidateIfNeeded(generation = 10L, theme = 0, locale = 0, dpr = 200)

        val normal = LabelBitmapCache.Key(7, MapFrame.DEGRADE_FULL, false, selected = false, fontScale = 1.0f)
        val selected = LabelBitmapCache.Key(7, MapFrame.DEGRADE_FULL, false, selected = true, fontScale = 1.0f)
        val scaled = LabelBitmapCache.Key(7, MapFrame.DEGRADE_FULL, false, selected = false, fontScale = 1.3f)
        cache[normal] = fakeEntry(1024)
        cache[selected] = fakeEntry(2048)
        cache[scaled] = fakeEntry(4096)

        assertEquals(1024, cache[normal]?.byteCount)
        assertEquals(2048, cache[selected]?.byteCount)
        assertEquals(4096, cache[scaled]?.byteCount)

        // Same generation/theme/locale/dpr keeps entries intact.
        cache.invalidateIfNeeded(generation = 10L, theme = 0, locale = 0, dpr = 200)
        assertNotNull(cache[normal])

        // Changing packageGeneration evicts all.
        cache.invalidateIfNeeded(generation = 11L, theme = 0, locale = 0, dpr = 200)
        assertNull(cache[normal])
        assertEquals(0, cache.currentSize())

        // Changing theme evicts all.
        cache[normal] = fakeEntry(1024)
        cache.invalidateIfNeeded(generation = 11L, theme = 1, locale = 0, dpr = 200)
        assertNull(cache[normal])

        // Changing locale evicts all.
        cache[normal] = fakeEntry(1024)
        cache.invalidateIfNeeded(generation = 11L, theme = 1, locale = 2, dpr = 200)
        assertNull(cache[normal])

        // Changing dpr evicts all.
        cache[normal] = fakeEntry(1024)
        cache.invalidateIfNeeded(generation = 11L, theme = 1, locale = 2, dpr = 300)
        assertNull(cache[normal])
    }

    @Test
    fun decodes_sticky_tier_side_degrade_leaving_and_route_floor_flags() {
        val packedTier = 1 or (MapFrame.SIDE_BOTTOM shl MapFrame.LABEL_SIDE_SHIFT)
        val packedFlags = MapFrame.LABEL_FLOOR_TAG or
            (MapFrame.DEGRADE_ICON shl MapFrame.LABEL_DEGRADE_SHIFT) or
            MapFrame.LABEL_LEAVING or
            MapFrame.LABEL_ROUTE_FLOOR
        val anchor = MapFrame.LabelAnchor(labelId = 42, tier = packedTier, flags = packedFlags, xPt = 10f, yPt = 20f)

        assertEquals(1, anchor.stickyTier)
        assertEquals(MapFrame.SIDE_BOTTOM, anchor.stickySide)
        assertEquals(MapFrame.DEGRADE_ICON, anchor.degradeLevel)
        assertTrue(anchor.floorTag)
        assertTrue(anchor.leaving)
        assertTrue(anchor.routeFloor)
        assertFalse(anchor.selected)

        // Marker decoding masks tier with 0x3F so side bits in bits 6-7 never corrupt markerClass.
        val buf = ByteBuffer.allocate(MapFrame.FRAME_BYTES + MapFrame.LABEL_BYTES).order(ByteOrder.LITTLE_ENDIAN)
        buf.putInt(8, 1) // visible_labels = 1
        val at = MapFrame.FRAME_BYTES
        buf.putShort(at, MapFrame.LABEL_BYTES.toShort())
        buf.put(at + 2, (MapFrame.MARKER_RESULT_PIN or (MapFrame.SIDE_LEFT shl MapFrame.LABEL_SIDE_SHIFT)).toByte())
        buf.put(at + 3, MapFrame.LABEL_MARKER.toByte())
        buf.putInt(at + 4, 99)
        buf.putFloat(at + 8, 120f)
        buf.putFloat(at + 12, 240f)
        val frame = MapFrame.read(buf)
        assertEquals(1, frame.markers.size)
        assertEquals(MapFrame.MARKER_RESULT_PIN, frame.markers[0].markerClass)
        assertEquals(99, frame.markers[0].id)
    }

    @Test
    fun dot_palette_maps_transit_and_information_without_emergency_red() {
        for (cat in listOf("exit", "gate", "platform", "elevator", "escalator", "stairs", "ticketing", "bus", "taxi", "information")) {
            assertEquals("category $cat should be TRANSIT", DotPalette.TRANSIT, DotPalette.colorFor(cat))
        }
        for (cat in listOf("first_aid", "aed")) {
            assertEquals("category $cat should be EMERGENCY", DotPalette.EMERGENCY, DotPalette.colorFor(cat))
        }
        assertEquals(DotPalette.RETAIL, DotPalette.colorFor("food"))
        assertEquals(DotPalette.FACILITY, DotPalette.colorFor("restroom"))
    }
}
