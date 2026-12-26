package dev.kanizu.nav

import android.graphics.Bitmap
import android.graphics.Color
import androidx.test.ext.junit.runners.AndroidJUnit4
import dev.kanizu.nav.core.LabelInfo
import dev.kanizu.nav.map.BuildingLogoCache
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.ByteArrayOutputStream
import java.util.Base64

@RunWith(AndroidJUnit4::class)
class BuildingLogoDecoderTest {
    @Test
    fun cacheRetainsOnlySoftwareThumbnailsAndRejectsIncompletePngs() {
        val source = Bitmap.createBitmap(2048, 1024, Bitmap.Config.ARGB_8888)
        source.eraseColor(Color.BLUE)
        val output = ByteArrayOutputStream()
        assertTrue(source.compress(Bitmap.CompressFormat.PNG, 100, output))
        source.recycle()
        val png = output.toByteArray()
        val catalog = listOf(
            LabelInfo(labelId = 0, kind = "building", logo = "wide.png"),
            LabelInfo(labelId = 1, kind = "building", logo = "broken.png"),
        )

        val cached = BuildingLogoCache.forBitmaps().loadAll(1, catalog) { id ->
            val data = if (id == 0) png else png.copyOf(33) // Signature and IHDR only.
            val encoded = Base64.getEncoder().encodeToString(data)
            """{"logo":{"path":"${catalog[id].logo}","mime":"image/png","base64":"$encoded"}}"""
        }

        assertEquals(setOf("wide.png"), cached.keys)
        val logo = cached.getValue("wide.png")
        assertEquals(64, logo.width)
        assertEquals(32, logo.height)
        assertNotEquals(Bitmap.Config.HARDWARE, logo.config)
        assertEquals(Color.BLUE, logo.getPixel(0, 0))
    }
}
