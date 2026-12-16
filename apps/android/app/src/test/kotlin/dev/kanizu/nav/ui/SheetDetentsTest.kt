package dev.kanizu.nav.ui

import androidx.compose.runtime.MonotonicFrameClock
import androidx.compose.runtime.saveable.SaverScope
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.Velocity
import kotlinx.coroutines.CompletableDeferred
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

    @Test
    fun browse_reserves_dedicated_grabber_header_above_chips_without_overlap() {
        assertTrue("Browse must reserve a dedicated grabber band above its chip row", sheetReservesGrabberHeader(SheetKind.Browse))
        for (other in SheetKind.entries.filter { it != SheetKind.Browse }) {
            assertFalse("$other keeps overlaid grabber", sheetReservesGrabberHeader(other))
        }
        assertTrue("Grabber width must be >= 64 dp", SnSheet.grabberTouchWidth >= 64.dp)
        assertTrue("Grabber height must be >= 48 dp", SnSheet.grabberTouchHeight >= 48.dp)
        assertTrue(
            "Browse content top inset must clear the full 48 dp grabber touch box",
            sheetContentTopInset(SheetKind.Browse) >= SnSheet.grabberTouchHeight,
        )
        assertEquals(0.dp, sheetContentTopInset(SheetKind.Navigating))

        // On Kanizu_API_36 landscape (2400x1080 @ 2.625, chromeBottom=242 px), Browse open fits
        // grabber (48 dp) + chip target (48 dp) + title/tags while preserving >= 30% free map and 2 detents.
        val kanizu = Density(density = 2.625f, fontScale = 1f)
        val landBrowse = detentsFor(SheetKind.Browse, full = 1080f, statusBar = 63f, gestureBar = 0f, density = kanizu)
        assertEquals("Landscape Browse keeps open and medium detents", 2, landBrowse.heights.size)
        val openDp = landBrowse.opensAt / kanizu.density
        assertTrue("Browse open ($openDp dp) must fit grabber + chips + station header", openDp >= 184f)
        val freeMapFraction = (1080f - 242f - landBrowse.opensAt) / 1080f
        assertTrue("Landscape Browse free map ($freeMapFraction) must stay >= 0.30", freeMapFraction >= 0.30f)
    }

    @Test
    fun navigating_compact_content_aware_detent_fits_warnings_and_48dp_actions() {
        assertEquals(132.dp, SnSheet.navigating)
        val kanizu = Density(density = 2.625f, fontScale = 1f)

        // Portrait & landscape at 1.0x font scale.
        val configs = listOf(
            Triple("portrait", 2400f, 126f),
            Triple("landscape", 1080f, 0f),
        )
        for ((name, fullPx, navBarPx) in configs) {
            val base = detentsFor(SheetKind.Navigating, full = fullPx, statusBar = 63f, gestureBar = navBarPx, density = kanizu)
            val baseOpenDp = (base.opensAt - navBarPx) / kanizu.density
            assertEquals("$name baseline stays 132 dp", 132f, baseOpenDp, 0.1f)

            // Shorter compact content (no warning) stays at baseline 132 dp.
            val noWarn = detentsFor(
                SheetKind.Navigating,
                full = fullPx,
                statusBar = 63f,
                gestureBar = navBarPx,
                density = kanizu,
                minOpenHeightPx = 126.7f * kanizu.density,
            )
            assertEquals("$name no-warning keeps 132 dp", base.opensAt, noWarn.opensAt, 0.5f)

            // EN & JA elevator warning compact heights expand open detent without hiding medium.
            for (compactDp in listOf(155f, 164f)) {
                val warn = detentsFor(
                    SheetKind.Navigating,
                    full = fullPx,
                    statusBar = 63f,
                    gestureBar = navBarPx,
                    density = kanizu,
                    minOpenHeightPx = compactDp * kanizu.density,
                )
                assertEquals("$name ($compactDp dp) retains open and medium detents", 2, warn.heights.size)
                assertEquals("$name ($compactDp dp) fits full compact content", compactDp * kanizu.density + navBarPx, warn.opensAt, 0.5f)
                assertTrue("$name ($compactDp dp) stays below medium", warn.opensAt < warn.medium)
            }

            // Oversized compact measurement clamps safely to medium.
            val clamped = detentsFor(
                SheetKind.Navigating,
                full = fullPx,
                statusBar = 63f,
                gestureBar = navBarPx,
                density = kanizu,
                minOpenHeightPx = fullPx,
            )
            assertEquals("$name oversized clamps to medium", clamped.medium, clamped.opensAt, 0.5f)
        }

        // At 1.5x font scale in portrait, fixed(132 dp) = 198 dp already exceeds ~188 dp compact content.
        val kanizu15 = Density(density = 2.625f, fontScale = 1.5f)
        val scaled = detentsFor(
            SheetKind.Navigating,
            full = 2400f,
            statusBar = 126f,
            gestureBar = 126f,
            density = kanizu15,
            minOpenHeightPx = 188f * kanizu15.density,
        )
        assertEquals(198f * kanizu15.density + 126f, scaled.opensAt, 0.5f)
    }

    @Test
    fun navigating_compact_height_update_during_inflight_transition_retargets_and_settles_cleanly() {
        val waiters = ArrayDeque<CompletableDeferred<Long>>()
        var nanos = 0L
        val clock = object : MonotonicFrameClock {
            override suspend fun <R> withFrameNanos(onFrame: (Long) -> R): R {
                val d = CompletableDeferred<Long>()
                waiters.addLast(d)
                return onFrame(d.await())
            }
        }
        fun step(frames: Int) {
            repeat(frames) {
                nanos += 16_000_000L
                val batch = ArrayList<CompletableDeferred<Long>>(waiters.size)
                while (waiters.isNotEmpty()) batch.add(waiters.removeFirst())
                for (w in batch) w.complete(nanos)
            }
        }

        val kanizu = Density(density = 2.625f, fontScale = 1f)
        val s = SheetState(CoroutineScope(Dispatchers.Unconfined + clock))
        val preview = detentsFor(SheetKind.Preview, full = 2400f, statusBar = 126f, gestureBar = 126f, density = kanizu)
        val navInitial = detentsFor(SheetKind.Navigating, full = 2400f, statusBar = 126f, gestureBar = 126f, density = kanizu)
        val navWithWarning = detentsFor(
            SheetKind.Navigating,
            full = 2400f,
            statusBar = 126f,
            gestureBar = 126f,
            density = kanizu,
            minOpenHeightPx = 164f * kanizu.density,
        )

        s.setDetents(preview)
        assertTrue(s.settled)

        // Transition Preview -> Navigating starts spring animation.
        s.setDetents(navInitial)
        assertFalse("phase transition must stay unsettled while animating", s.settled)
        step(2)

        // First layout pass measures warning-expanded compact height while spring is mid-flight.
        s.setDetents(navWithWarning)
        assertFalse("retargeted in-flight transition remains animating until settled", s.settled)
        assertEquals(navWithWarning.opensAt, s.targetHeight!!, 0.5f)

        step(120)
        assertTrue("retargeted transition settles cleanly", s.settled)
        assertEquals(navWithWarning.opensAt, s.height, 0.5f)

        // When warning clears, collapsed detent returns cleanly to baseline 132 dp.
        s.setDetents(navInitial)
        assertTrue(s.settled)
        assertEquals(navInitial.opensAt, s.height, 0.5f)
    }

    @Test
    fun peek_detent_preserves_full_48dp_grabber_target_height() {
        assertTrue("Peek height must fit the full 48 dp grabber target", SnSheet.peek >= SnSheet.grabberTouchHeight)
        val kanizu = Density(density = 2.625f, fontScale = 1f)
        val portPeek = detentsFor(SheetKind.Results, full = 2400f, statusBar = 126f, gestureBar = 126f, density = kanizu).peek
        val landPeek = detentsFor(SheetKind.Results, full = 1080f, statusBar = 63f, gestureBar = 0f, density = kanizu).peek
        assertTrue("Portrait visible peek above nav bar >= 48 dp", (portPeek - 126f) / kanizu.density >= 48f - 0.1f)
        assertTrue("Landscape visible peek >= 48 dp", landPeek / kanizu.density >= 48f - 0.1f)
    }

    private class SteppedClock : MonotonicFrameClock {
        private val waiters = ArrayDeque<CompletableDeferred<Long>>()
        private var nanos = 0L

        override suspend fun <R> withFrameNanos(onFrame: (Long) -> R): R {
            val d = CompletableDeferred<Long>()
            waiters.addLast(d)
            return onFrame(d.await())
        }

        fun step(frames: Int) {
            repeat(frames) {
                nanos += 16_000_000L
                val batch = ArrayList<CompletableDeferred<Long>>(waiters.size)
                while (waiters.isNotEmpty()) batch.add(waiters.removeFirst())
                for (w in batch) w.complete(nanos)
            }
        }
    }

    private fun navDetents(minDp: Float, fullDp: Float = 800f, gestureDp: Float = 24f, fontScale: Float = 1f) =
        detentsFor(SheetKind.Navigating, 2f * fullDp, 48f, 2f * gestureDp, Density(2f, fontScale), 2f * minDp)

    @Test
    fun active_drag_survives_warning_remeasurement_clamps_only_outside_range_and_settles_with_current_geometry() {
        val clock = SteppedClock()
        val s = SheetState(CoroutineScope(Dispatchers.Unconfined + clock))
        val d132 = navDetents(132f) // [312, 848]
        val d164 = navDetents(164f) // [376, 848]
        val d148 = navDetents(148f) // [344, 848]
        val d200 = navDetents(200f) // [448, 848]

        s.setDetents(d132)
        assertTrue(s.settled)
        assertEquals(312f, s.height, 0.1f)

        // Drag up 400 px and hold at 712 px (356 dp).
        assertEquals(-400f, s.dragBy(-400f), 0.01f)
        assertFalse(s.settled)
        assertEquals(712f, s.height, 0.1f)

        // Repeated compact height changes while held must neither snap nor mark settled.
        for (detent in listOf(d164, d148, d200, d164)) {
            s.setDetents(detent)
            assertFalse("drag must remain unsettled across remeasurement", s.settled)
            assertEquals("held height inside new range must not move", 712f, s.height, 0.1f)
        }

        // Release at zero velocity uses current geometry (nearest of [376, 848] is 848) and springs normally.
        s.settle(0f)
        assertFalse("post-release spring must stay unsettled until complete", s.settled)
        clock.step(3)
        assertFalse("mid-spring must stay unsettled", s.settled)
        clock.step(120)
        assertTrue(s.settled)
        assertEquals(848f, s.height, 0.5f)
        assertTrue(s.expanded)

        // Downward fling after remeasurement targets the NEW lower detent (376 px), not the old 312 px.
        s.setDetents(d132)
        s.lower()
        clock.step(120)
        assertEquals(312f, s.height, 0.5f)
        s.dragBy(-400f)
        s.setDetents(d164)
        assertEquals(712f, s.height, 0.1f)
        s.settle(d164.flingPx * 2f)
        assertFalse(s.settled)
        clock.step(120)
        assertTrue(s.settled)
        assertEquals(376f, s.height, 0.5f)
        assertFalse(s.expanded)

        // Lower-bound clamp only when held height falls below the new minimum, staying unsettled until release.
        s.setDetents(d132)
        assertEquals(312f, s.height, 0.5f)
        s.dragBy(-20f) // held at 332 px < 376 px
        assertEquals(332f, s.height, 0.1f)
        s.setDetents(d164)
        assertEquals("held height below new min clamps to new min", 376f, s.height, 0.1f)
        assertFalse("clamped drag must remain unsettled until pointer up", s.settled)
        // Upward fling from lower-clamped height still reaches medium.
        s.settle(-d164.flingPx * 2f)
        clock.step(120)
        assertTrue(s.settled)
        assertEquals(848f, s.height, 0.5f)

        // Upper-bound clamp when viewport shrinks mid-drag, then gesture cancellation settles cleanly.
        s.lower()
        clock.step(120)
        s.dragBy(-400f) // 776 px
        assertFalse(s.settled)
        val short360 = navDetents(155f, fullDp = 360f, gestureDp = 24f) // [358, 381.6]
        s.setDetents(short360)
        assertEquals("held height above new max clamps to new max", 381.6f, s.height, 0.1f)
        assertFalse("upper-clamped drag must remain unsettled until release/cancel", s.settled)
        s.cancelDrag()
        clock.step(120)
        assertTrue(s.settled)
        assertEquals(381.6f, s.height, 0.5f)
        assertTrue(s.expanded)
    }

    @Test
    fun active_drag_via_nested_scroll_and_phase_switch_interrupts_cleanly() {
        val clock = SteppedClock()
        val s = SheetState(CoroutineScope(Dispatchers.Unconfined + clock))
        s.setDetents(navDetents(132f)) // [312, 848]

        // Pull partway via nested scroll, then remeasure warning: must hold height and stay unsettled.
        val consumed = s.nested.onPreScroll(Offset(0f, -400f), NestedScrollSource.UserInput)
        assertEquals(-400f, consumed.y, 0.01f)
        assertFalse(s.settled)
        s.setDetents(navDetents(164f))
        assertFalse(s.settled)
        assertEquals(712f, s.height, 0.1f)

        // Real phase switch during active drag takes over cleanly, resets expanded intent, and springs to new open.
        val browse = detentsFor(SheetKind.Browse, 1600f, 48f, 48f, Density(2f, 1f))
        s.setDetents(browse)
        assertFalse(s.settled)
        assertEquals(SheetKind.Browse, s.kind)
        clock.step(120)
        assertTrue(s.settled)
        assertEquals(browse.opensAt, s.height, 0.5f)
        assertFalse(s.expanded)

        // Nested scroll dragged all the way to top detent settles cleanly on fling.
        s.setDetents(navDetents(155f))
        clock.step(120)
        s.nested.onPreScroll(Offset(0f, -600f), NestedScrollSource.UserInput)
        assertFalse(s.settled)
        assertEquals(848f, s.height, 0.1f)
        kotlinx.coroutines.runBlocking {
            assertEquals(Velocity.Zero, s.nested.onPreFling(Velocity.Zero))
        }
        assertTrue(s.settled)
        assertTrue(s.expanded)
    }

    @Test
    fun temporary_height_cap_preserves_expanded_and_collapsed_intent_across_cycles_resize_and_save_restore() {
        val scope = CoroutineScope(Dispatchers.Unconfined + InstantFrames)
        val twoDetents = navDetents(155f, fullDp = 360f, gestureDp = 24f) // [358, 381.6]
        val capped = navDetents(220f, fullDp = 360f, gestureDp = 24f)     // [381.6]
        val baseline = navDetents(132f, fullDp = 360f, gestureDp = 24f)   // [312, 381.6]
        assertEquals(2, twoDetents.heights.size)
        assertEquals(1, capped.heights.size)

        // 1. Expanded user preserves expansion across repeated cap/uncap cycles.
        val expandedSheet = SheetState(scope).apply { setDetents(twoDetents) }
        expandedSheet.expand()
        assertTrue(expandedSheet.expanded)
        assertEquals(381.6f, expandedSheet.height, 0.1f)
        for (next in listOf(capped, navDetents(240f, 360f, 24f), twoDetents, capped, baseline)) {
            expandedSheet.setDetents(next)
            assertEquals(381.6f, expandedSheet.height, 0.1f)
            assertTrue(expandedSheet.settled)
        }
        assertTrue(expandedSheet.expanded)

        // 2. Collapsed user stays collapsed when cap lifts across repeated cycles.
        val collapsedSheet = SheetState(scope).apply { setDetents(twoDetents) }
        assertFalse(collapsedSheet.expanded)
        assertEquals(358f, collapsedSheet.height, 0.1f)
        collapsedSheet.setDetents(capped)
        assertEquals(381.6f, collapsedSheet.height, 0.1f)
        collapsedSheet.setDetents(twoDetents)
        assertEquals(358f, collapsedSheet.height, 0.1f)
        assertFalse(collapsedSheet.expanded)
        collapsedSheet.setDetents(capped)
        collapsedSheet.setDetents(baseline)
        assertEquals(312f, collapsedSheet.height, 0.1f)
        assertFalse(collapsedSheet.expanded)

        // 3. Drag-settled expansion and collapse also preserve user intent across temporary cap.
        collapsedSheet.dragBy(-100f)
        collapsedSheet.settle(0f)
        assertTrue(collapsedSheet.expanded)
        collapsedSheet.setDetents(capped)
        collapsedSheet.setDetents(twoDetents)
        assertTrue("drag-expanded choice survives cap", collapsedSheet.expanded)
        assertEquals(381.6f, collapsedSheet.height, 0.1f)

        collapsedSheet.dragBy(100f)
        collapsedSheet.settle(0f)
        assertFalse(collapsedSheet.expanded)
        collapsedSheet.setDetents(capped)
        collapsedSheet.setDetents(twoDetents)
        assertFalse("drag-collapsed choice survives cap", collapsedSheet.expanded)
        assertEquals(358f, collapsedSheet.height, 0.1f)

        // 4. Programmatic expand() while capped (e.g. Options or urgent prompt) takes effect when cap clears;
        //    explicit lower()/collapse() while capped clears prior expanded intent.
        collapsedSheet.setDetents(capped)
        collapsedSheet.expand()
        collapsedSheet.setDetents(twoDetents)
        assertTrue("expand() requested while capped holds once detents separate", collapsedSheet.expanded)
        collapsedSheet.setDetents(capped)
        collapsedSheet.lower()
        collapsedSheet.setDetents(twoDetents)
        assertFalse("lower() requested while capped restores collapsed once detents separate", collapsedSheet.expanded)
        assertEquals(358f, collapsedSheet.height, 0.1f)

        // 5. Activity save/restore while temporarily capped preserves expanded intent.
        val saver = SheetState.saver(scope)
        expandedSheet.setDetents(twoDetents)
        expandedSheet.setDetents(capped)
        val saved = with(saver) { SaverScope { true }.save(expandedSheet) }!!
        val restored = saver.restore(saved)!!
        restored.setDetents(capped)
        assertEquals(381.6f, restored.height, 0.1f)
        restored.setDetents(twoDetents)
        assertTrue("restored expanded intent survives cap after recreation", restored.expanded)
        assertEquals(381.6f, restored.height, 0.1f)

        // 6. Viewport resize 800dp -> 360dp capped -> 800dp preserves both expanded and collapsed choices.
        val tall = navDetents(155f, fullDp = 800f, gestureDp = 24f) // [358, 848]
        val resizeExpanded = SheetState(scope).apply { setDetents(tall); expand() }
        resizeExpanded.setDetents(capped)
        assertEquals(381.6f, resizeExpanded.height, 0.1f)
        resizeExpanded.setDetents(tall)
        assertEquals(848f, resizeExpanded.height, 0.1f)
        assertTrue(resizeExpanded.expanded)

        val resizeCollapsed = SheetState(scope).apply { setDetents(tall) }
        resizeCollapsed.setDetents(capped)
        resizeCollapsed.setDetents(tall)
        assertEquals(358f, resizeCollapsed.height, 0.1f)
        assertFalse(resizeCollapsed.expanded)

        // 7. Phase change resets expanded intent so the next phase opens at its open detent.
        resizeExpanded.setDetents(portrait(SheetKind.Browse))
        assertFalse(resizeExpanded.expanded)
        assertEquals(portrait(SheetKind.Browse).opensAt, resizeExpanded.height, 0.1f)
        resizeExpanded.setDetents(tall)
        assertFalse("new Navigating session opens collapsed", resizeExpanded.expanded)
        assertEquals(358f, resizeExpanded.height, 0.1f)

        // 8. Detail large detent survives short-screen 3->2->3 detent merge.
        val detailTall = detentsFor(SheetKind.Detail, 1600f, 48f, 32f, density)
        val detailShort = detentsFor(SheetKind.Detail, 720f, 48f, 32f, density)
        assertEquals(3, detailTall.heights.size)
        assertEquals(2, detailShort.heights.size)
        val detail = SheetState(scope).apply { setDetents(detailTall); expand(); expand() }
        assertEquals(detailTall.large, detail.height, 0.1f)
        detail.setDetents(detailShort)
        assertEquals(detailShort.large, detail.height, 0.1f)
        detail.setDetents(detailTall)
        assertEquals(detailTall.large, detail.height, 0.1f)
    }
}
