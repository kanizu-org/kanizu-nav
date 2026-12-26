package dev.kanizu.nav.map

import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.LabelCatalog
import dev.kanizu.nav.core.LabelInfo
import dev.kanizu.nav.core.LabelLogoReply
import dev.kanizu.nav.core.MapFrame
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.awt.Color
import java.awt.image.BufferedImage
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.util.Base64
import javax.imageio.ImageIO

class BuildingLogosTest {
    private data class DecodedImage(val width: Int, val height: Int)

    /** Synthesizes a minimal solid-colour PNG in memory (no real company logos committed). */
    private fun makeTestPng(width: Int, height: Int): ByteArray {
        val img = BufferedImage(width, height, BufferedImage.TYPE_INT_ARGB)
        val g = img.createGraphics()
        g.color = Color(0x22, 0x66, 0xAA, 0xFF)
        g.fillRect(0, 0, width, height)
        g.dispose()
        val out = ByteArrayOutputStream()
        ImageIO.write(img, "png", out)
        return out.toByteArray()
    }

    private fun decodeTestPng(bytes: ByteArray): DecodedImage? {
        val img = ImageIO.read(ByteArrayInputStream(bytes)) ?: return null
        return if (img.width > 0 && img.height > 0) DecodedImage(img.width, img.height) else null
    }

    @Test
    fun label_info_and_catalog_parse_logo_when_present_or_absent() {
        val json = """
            {
              "package_generation": 42,
              "labels": [
                {
                  "label_id": 0,
                  "kind": "building",
                  "floor": 0,
                  "tier": 3,
                  "name": {"ja": "東タワー", "en": "East Tower"},
                  "building_kind": "building",
                  "logo": "logos/east_tower.png",
                  "height_m": 45.0
                },
                {
                  "label_id": 1,
                  "kind": "building",
                  "floor": 0,
                  "tier": 3,
                  "name": {"ja": "北別館", "en": "North Annex"},
                  "logo": null
                },
                {
                  "label_id": 2,
                  "kind": "poi",
                  "floor": 0,
                  "tier": 1,
                  "name": {"ja": "改札", "en": "Gate"},
                  "category": "gate"
                }
              ]
            }
        """.trimIndent()

        val catalog = KnzJson.decodeFromString<LabelCatalog>(json)
        assertEquals(42L, catalog.packageGeneration)
        assertEquals(3, catalog.labels.size)
        assertTrue(catalog.labels[0].isBuilding)
        assertEquals("logos/east_tower.png", catalog.labels[0].logo)
        assertTrue(catalog.labels[1].isBuilding)
        assertNull(catalog.labels[1].logo)
        assertFalse(catalog.labels[2].isBuilding)
        assertNull(catalog.labels[2].logo)
    }

    @Test
    fun sprite_size_adds_logo_and_gap_on_left_and_preserves_name_only_without_logo() {
        val density = 2f
        val haloPad = 3f * density
        val textW = 100f
        val textH = 24f // 12 pt < 16 pt logo box

        val withoutLogo = computeLabelSpriteSize(
            textWidthPx = textW,
            textHeightPx = textH,
            haloPadPx = haloPad,
            density = density,
            poiDot = false,
            hasLogo = false,
        )
        val withLogo = computeLabelSpriteSize(
            textWidthPx = textW,
            textHeightPx = textH,
            haloPadPx = haloPad,
            density = density,
            poiDot = false,
            hasLogo = true,
        )

        // Without logo: matches existing ceil(textW + haloPad * 2) x ceil(textH + haloPad * 2).
        assertEquals(112, withoutLogo.widthPx)
        assertEquals(36, withoutLogo.heightPx)
        assertEquals(0f, withoutLogo.leadPx, 1e-6f)

        // With logo: width grows by (16 + 4) * density = 40 px; height expands to fit 16 * density = 32 px logo.
        val expectedExtraW = ((BUILDING_LOGO_PT + BUILDING_LOGO_GAP_PT) * density).toInt()
        assertEquals(withoutLogo.widthPx + expectedExtraW, withLogo.widthPx)
        assertEquals((BUILDING_LOGO_PT * density + haloPad * 2f).toInt(), withLogo.heightPx)
        assertEquals(expectedExtraW.toFloat(), withLogo.leadPx, 1e-6f)
        assertEquals(BUILDING_LOGO_PT * density, withLogo.logoBoxPx, 1e-6f)

        // Tall text (e.g. scaled font taller than 16 pt) still keeps its full text height.
        val tallTextH = 50f
        val tallWithLogo = computeLabelSpriteSize(
            textWidthPx = textW,
            textHeightPx = tallTextH,
            haloPadPx = haloPad,
            density = density,
            poiDot = false,
            hasLogo = true,
        )
        assertEquals((tallTextH + haloPad * 2f).toInt(), tallWithLogo.heightPx)
    }

    @Test
    fun logo_decode_size_bounds_both_axes_without_upscaling() {
        assertEquals(64 to 64, logoDecodeSize(4096, 4096))
        assertEquals(64 to 32, logoDecodeSize(4096, 2048))
        assertEquals(32 to 64, logoDecodeSize(2048, 4096))
        assertEquals(1 to 64, logoDecodeSize(1, 4096))
        assertEquals(24 to 12, logoDecodeSize(24, 12))
    }

    @Test
    fun fit_logo_box_preserves_aspect_ratio_centered_inside_square() {
        val square = fitLogoBox(32f, 32f, 16f)
        assertEquals(LogoBox(0f, 0f, 16f, 16f), square)

        val wide = fitLogoBox(64f, 32f, 16f)
        assertEquals(0f, wide.x, 1e-5f)
        assertEquals(4f, wide.y, 1e-5f)
        assertEquals(16f, wide.w, 1e-5f)
        assertEquals(8f, wide.h, 1e-5f)

        val tall = fitLogoBox(20f, 40f, 16f)
        assertEquals(4f, tall.x, 1e-5f)
        assertEquals(0f, tall.y, 1e-5f)
        assertEquals(8f, tall.w, 1e-5f)
        assertEquals(16f, tall.h, 1e-5f)

        val degenerate = fitLogoBox(0f, -5f, 16f)
        assertEquals(LogoBox(0f, 0f, 16f, 16f), degenerate)
    }

    @Test
    fun cache_fetches_once_per_package_drops_on_package_change_and_falls_back_on_svg_or_broken() {
        val pngBytes = makeTestPng(24, 12)
        val pngB64 = Base64.getEncoder().encodeToString(pngBytes)
        val svgB64 = Base64.getEncoder().encodeToString("<svg xmlns='http://www.w3.org/2000/svg'/>".toByteArray())

        val catalog = listOf(
            LabelInfo(labelId = 0, kind = "building", logo = "logos/tower.png"),
            LabelInfo(labelId = 1, kind = "building", logo = "logos/tower.png"), // duplicate path
            LabelInfo(labelId = 2, kind = "building", logo = "logos/vector.svg"),
            LabelInfo(labelId = 3, kind = "building", logo = "logos/missing.png"),
            LabelInfo(labelId = 4, kind = "building", logo = "logos/corrupt.png"),
            LabelInfo(labelId = 5, kind = "building", logo = "logos/not_png.png"),
            LabelInfo(labelId = 6, kind = "building", logo = "logos/throws.png"),
            LabelInfo(labelId = 7, kind = "building", logo = null),
            LabelInfo(labelId = 8, kind = "poi", logo = "logos/poi_ignored.png"),
        )

        val calls = mutableListOf<Int>()
        val fetch: (Int) -> String? = { id ->
            calls += id
            when (id) {
                0, 1 -> """{"logo":{"path":"logos/tower.png","mime":"image/png","base64":"$pngB64"}}"""
                2 -> """{"logo":{"path":"logos/vector.svg","mime":"image/svg+xml","base64":"$svgB64"}}"""
                3 -> """{"logo":null}"""
                4 -> """{"logo":{"path":"logos/corrupt.png","mime":"image/png","base64":"!!!not-base64!!!"}}"""
                5 -> """{"logo":{"path":"logos/not_png.png","mime":"image/png","base64":"$svgB64"}}"""
                6 -> throw IllegalStateException("checksum mismatch")
                else -> """{"logo":null}"""
            }
        }

        val cache = BuildingLogoCache(::decodeTestPng)
        val loaded = cache.loadAll(generation = 1L, catalog = catalog, fetch = fetch)

        // Only the valid PNG logo is present; SVG, null, corrupt, disguised non-PNG, and throwing fetches fall back cleanly.
        assertEquals(setOf("logos/tower.png"), loaded.keys)
        assertEquals(DecodedImage(24, 12), loaded["logos/tower.png"])
        // Duplicate path (label 1), null logo (label 7), and non-building POI (label 8) are not fetched.
        assertEquals(listOf(0, 2, 3, 4, 5, 6), calls)

        // Calling again for the same package generation does not re-fetch anything (including failed/SVG paths).
        calls.clear()
        val again = cache.loadAll(generation = 1L, catalog = catalog, fetch = fetch)
        assertTrue(calls.isEmpty())
        assertEquals(loaded, again)

        // Switching to a new package generation drops the previous package's logos and fetches for the new package.
        val nextCatalog = listOf(LabelInfo(labelId = 0, kind = "building", logo = null))
        val nextLoaded = cache.loadAll(generation = 2L, catalog = nextCatalog, fetch = fetch)
        assertTrue(nextLoaded.isEmpty())
        assertTrue(cache.snapshot().isEmpty())

        // Direct decoder helper rejects malformed JSON/replies gracefully.
        assertNull(decodeBuildingLogoPng(LabelLogoReply(logo = null), ::decodeTestPng))
        assertTrue(isPngBytes(pngBytes))
        assertFalse(isPngBytes(byteArrayOf(0x00, 0x01, 0x02)))
    }

    @Test
    fun label_bitmap_cache_separates_logo_arrival_so_cached_name_only_label_redraws() {
        val cache = LabelBitmapCache()
        cache.invalidateIfNeeded(generation = 5L, theme = 0, locale = 0, dpr = 200)

        val withoutLogoKey = LabelBitmapCache.Key(
            labelId = 12,
            degrade = MapFrame.DEGRADE_FULL,
            routeFloor = false,
            selected = false,
            fontScale = 1f,
            hasLogo = false,
        )
        val withLogoKey = withoutLogoKey.copy(hasLogo = true)

        cache[withoutLogoKey] = LabelBitmapCache.Entry(
            bitmap = null,
            imageBitmap = null,
            widthPx = 112,
            heightPx = 36,
            byteCount = 112 * 36 * 4,
        )

        // Before logo arrives, name-only bitmap is cached; once logo arrives, lookup with hasLogo=true misses and redraws.
        assertNotNull(cache[withoutLogoKey])
        assertNull(cache[withLogoKey])

        cache[withLogoKey] = LabelBitmapCache.Entry(
            bitmap = null,
            imageBitmap = null,
            widthPx = 152,
            heightPx = 44,
            byteCount = 152 * 44 * 4,
        )
        assertEquals(152, cache[withLogoKey]?.widthPx)
        assertEquals(44, cache[withLogoKey]?.heightPx)
    }
}
