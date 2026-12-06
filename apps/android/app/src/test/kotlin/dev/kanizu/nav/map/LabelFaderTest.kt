package dev.kanizu.nav.map

import dev.kanizu.nav.core.MapFrame
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class LabelFaderTest {
    private fun label(id: Int, x: Float = 10f) = MapFrame.LabelAnchor(labelId = id, tier = 0, flags = 0, xPt = x, yPt = 20f)

    @Test
    fun a_label_fades_in_and_out_where_it_was_instead_of_popping() {
        val fader = LabelFader()
        val dt = 1f / 60
        var out = fader.update(listOf(label(1)), dt)
        assertEquals(listOf(1), out.map { it.labelId })
        assertTrue(out[0].alpha > 0f && out[0].alpha < 0.2f)
        assertTrue(fader.isFading)
        repeat(12) { out = fader.update(listOf(label(1, x = 30f)), dt) }
        assertEquals(1f, out[0].alpha)
        assertEquals(30f, out[0].xPt)
        assertFalse(fader.isFading)
        // It goes: it stays, under what is on show, where it last was, and fades out.
        out = fader.update(listOf(label(2)), dt)
        assertEquals(listOf(2, 1), out.map { it.labelId })
        assertEquals(30f, out[1].xPt)
        assertTrue(out[1].alpha < 1f)
        repeat(12) { out = fader.update(listOf(label(2)), dt) }
        assertEquals(listOf(2), out.map { it.labelId })
        // Back before it has gone: it fades in again from where it had got to.
        fader.update(emptyList(), dt)
        out = fader.update(listOf(label(2)), dt)
        assertEquals(1, out.size)
        assertEquals(1f, out[0].alpha, 1e-5f)
    }

    @Test
    fun a_reset_forgets_every_label() {
        val fader = LabelFader()
        fader.update(listOf(label(1)), 1f)
        fader.reset()
        assertEquals(0, fader.update(emptyList(), 1f / 60).size)
        assertFalse(fader.isFading)
    }
}
