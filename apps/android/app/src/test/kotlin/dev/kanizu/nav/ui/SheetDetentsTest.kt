package dev.kanizu.nav.ui

import androidx.compose.runtime.MonotonicFrameClock
import androidx.compose.runtime.saveable.SaverScope
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.unit.Density
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SheetDetentsTest {
    /** Runs every spring to its end at once: each frame is handed out without waiting. */
    private object InstantFrames : MonotonicFrameClock {
        private var nanos = 0L
        override suspend fun <R> withFrameNanos(onFrame: (Long) -> R): R {
            nanos += 16_000_000L
            return onFrame(nanos)
        }
    }

    private val density = Density(density = 2f, fontScale = 1f)
    private fun portrait(kind: SheetKind) = detentsFor(kind, full = 1600f, statusBar = 48f, gestureBar = 32f, density = density)
    private fun landscape(kind: SheetKind) = detentsFor(kind, full = 700f, statusBar = 48f, gestureBar = 32f, density = density)
    private fun sheet(detents: Detents) = SheetState(CoroutineScope(Dispatchers.Unconfined + InstantFrames)).apply { setDetents(detents) }
    private val Detents.peek get() = heights.first()
    private val Detents.opensAt get() = heights[open]

    @Test
    fun results_and_preview_open_at_medium_with_a_map_peek_below() {
        for (kind in listOf(SheetKind.Results, SheetKind.Preview)) {
            val d = portrait(kind)
            assertEquals(kind.name, d.medium, d.opensAt, 0.01f)
            assertEquals(kind.name, d.large, d.heights.last(), 0.01f)
            assertTrue("$kind peeks under medium", d.peek < d.medium / 2)
            assertTrue("$kind peek stands on the gesture bar", d.peek > 32f)

            val s = sheet(d)
            assertEquals(d.medium, s.height, 0.01f)
            assertFalse(s.expanded)
        }
    }

    @Test
    fun the_other_phases_keep_their_detents_and_open_at_the_lowest() {
        for (kind in listOf(SheetKind.Browse, SheetKind.Search, SheetKind.Detail, SheetKind.Navigating)) {
            val d = portrait(kind)
            assertEquals(kind.name, 0, d.open)
        }
        assertEquals(2, portrait(SheetKind.Browse).heights.size)
        assertEquals(1, portrait(SheetKind.Search).heights.size)
        assertEquals(3, portrait(SheetKind.Detail).heights.size)
        assertEquals(2, portrait(SheetKind.Navigating).heights.size)
    }

    @Test
    fun a_drag_takes_results_down_to_the_peek_and_back_up() {
        val d = portrait(SheetKind.Results)
        val s = sheet(d)
        s.dragBy(2000f)
        assertEquals(d.peek, s.height, 0.01f)
        s.settle(0f)
        assertTrue(s.peeked)
        assertEquals(0f, s.reveal, 0.001f)
        assertFalse("back at the peek leaves the phase", s.expanded)

        s.dragBy(-(d.medium - d.peek) * 0.9f)
        s.settle(0f)
        assertEquals(d.medium, s.height, 0.01f)
        assertFalse(s.peeked)
        assertEquals(1f, s.reveal, 0.001f)
    }

    @Test
    fun a_downward_fling_from_medium_lands_on_the_peek() {
        val d = portrait(SheetKind.Preview)
        val s = sheet(d)
        s.dragBy(20f)
        s.settle(d.flingPx * 2)
        assertEquals(d.peek, s.height, 0.01f)
        assertTrue(s.peeked)
    }

    @Test
    fun a_list_at_its_top_pulls_the_sheet_below_medium() {
        val d = portrait(SheetKind.Results)
        val s = sheet(d)
        val used = s.nested.onPostScroll(Offset.Zero, Offset(0f, 100f), NestedScrollSource.UserInput)
        assertEquals(100f, used.y, 0.01f)
        assertEquals(d.medium - 100f, s.height, 0.01f)
    }

    @Test
    fun a_tap_on_the_peek_restores_the_open_height() {
        val d = portrait(SheetKind.Results)
        val s = sheet(d)
        s.collapse()
        assertTrue(s.peeked)
        s.lower()
        assertEquals(d.medium, s.height, 0.01f)
        assertFalse(s.peeked)
    }

    @Test
    fun back_from_large_returns_to_medium_not_the_peek() {
        val d = portrait(SheetKind.Results)
        val s = sheet(d)
        s.expand()
        assertTrue(s.expanded)
        s.lower()
        assertEquals(d.medium, s.height, 0.01f)
        assertFalse(s.expanded)
    }

    @Test
    fun the_grabber_cycles_through_the_open_heights_and_skips_the_peek() {
        val d = portrait(SheetKind.Results)
        val s = sheet(d)
        s.cycle()
        assertEquals(d.large, s.height, 0.01f)
        s.cycle()
        assertEquals(d.medium, s.height, 0.01f)
        s.collapse()
        s.cycle()
        assertEquals("from the peek the grabber restores", d.medium, s.height, 0.01f)
    }

    @Test
    fun talkback_can_collapse_to_the_peek_and_expand_from_it() {
        val d = portrait(SheetKind.Results)
        val s = sheet(d)
        assertTrue(s.canCollapse)
        s.collapse()
        assertFalse(s.canCollapse)
        assertTrue(s.canExpand)
        s.expand()
        assertEquals(d.medium, s.height, 0.01f)
    }

    @Test
    fun rotation_keeps_the_sheet_at_the_same_detent() {
        val s = sheet(portrait(SheetKind.Results))
        s.collapse()
        val wide = landscape(SheetKind.Results)
        s.setDetents(wide)
        assertTrue(s.peeked)
        assertEquals(wide.peek, s.height, 0.01f)

        s.lower()
        s.expand()
        val tall = portrait(SheetKind.Results)
        s.setDetents(tall)
        assertEquals(tall.large, s.height, 0.01f)
    }

    @Test
    fun a_new_phase_opens_at_its_open_height_even_from_the_peek() {
        val s = sheet(portrait(SheetKind.Results))
        s.collapse()
        s.setDetents(portrait(SheetKind.Preview))
        assertEquals(portrait(SheetKind.Preview).medium, s.height, 0.01f)
        s.setDetents(portrait(SheetKind.Detail))
        assertEquals(portrait(SheetKind.Detail).heights.first(), s.height, 0.01f)
        assertFalse(s.peeked)
    }

    @Test
    fun a_screen_too_short_for_a_peek_drops_it() {
        val d = detentsFor(SheetKind.Results, full = 120f, statusBar = 0f, gestureBar = 32f, density = density)
        assertEquals(0, d.open)
        assertEquals(d.medium, d.heights.first(), 0.01f)
    }

    @Test
    fun a_recreated_activity_restores_the_same_detent_on_a_screen_without_a_peek() {
        val scope = CoroutineScope(Dispatchers.Unconfined + InstantFrames)
        val saver = SheetState.saver(scope)
        val saved = with(saver) { SaverScope { true }.save(sheet(portrait(SheetKind.Results))) }!!
        val short = detentsFor(SheetKind.Results, full = 210f, statusBar = 48f, gestureBar = 32f, density = density)
        val restored = saver.restore(saved)!!.apply { setDetents(short) }
        assertEquals(short.medium, restored.height, 0.01f)
        assertFalse(restored.expanded)
    }
}
