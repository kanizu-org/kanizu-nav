package dev.kanizu.nav.state

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class WalkPacerTest {
    private fun WalkPacer.run(frames: List<Double>) = frames.map { step(it) }

    @Test
    fun one_step_a_frame_at_60_hz_and_every_other_frame_at_120_hz() {
        val sixty = WalkPacer().run(List(120) { 1.0 / 60 })
        assertTrue("$sixty", sixty.all { kotlin.math.abs(it - 1.0 / 60) < 1e-12 })
        val oneTwenty = WalkPacer().run(List(240) { 1.0 / 120 })
        oneTwenty.forEachIndexed { i, step -> assertEquals("frame $i", if (i % 2 == 0) 0.0 else 1.0 / 60, step, 1e-12) }
        // Real time, all of it.
        assertEquals(2.0, oneTwenty.sum(), 1e-9)
    }

    @Test
    fun a_stall_is_paid_back_over_the_next_frames_without_a_jump() {
        val pacer = WalkPacer()
        pacer.run(List(60) { 1.0 / 120 })
        // The UI thread stalls for 0.3 s, then frames come every 1/120 s again.
        val after = pacer.run(listOf(0.3) + List(120) { 1.0 / 120 })
        val largest = after.max()
        assertTrue("a step of $largest s", largest <= WalkPacer.LONGEST_FRAME_S * (1 + WalkPacer.CATCH_UP) + 1e-12)
        // Within about two stall lengths the walk is back on real time.
        assertEquals(0.3 + 1.0, after.sum(), WalkPacer.MIN_STEP_S)
        assertTrue(pacer.owedS < WalkPacer.MIN_STEP_S)
        // While catching up it moves at most half again its pace: over any two frames, no surge either.
        val pairs = after.drop(1).zipWithNext { a, b -> a + b }
        assertTrue("$pairs", pairs.all { it <= 2.0 / 120 * (1 + WalkPacer.CATCH_UP) + 1e-12 })
    }

    @Test
    fun the_walk_keeps_real_time_at_every_refresh_rate() {
        for (hz in listOf(60.0, 90.0, 120.0, 144.0)) {
            val steps = WalkPacer().run(List((hz * 10).toInt()) { 1.0 / hz })
            assertEquals("$hz Hz", 1.0, steps.sum() / 10, WalkPacer.MIN_STEP_S / 10)
            assertTrue("$hz Hz: no step of more than two frames", steps.all { it <= 2 / hz + 1e-12 })
        }
    }

    @Test
    fun jitter_at_60_hz_never_skips_a_frame() {
        // Frames half a millisecond early and late about 1/60 s.
        val wobble = listOf(-0.0005, 0.0005, -0.0004, 0.0003, 0.0005, -0.0005)
        val frames = List(600) { 1.0 / 60 + wobble[it % wobble.size] }
        val steps = WalkPacer().run(frames)
        assertEquals("${steps.take(12)}", 0, steps.count { it == 0.0 })
        assertEquals(frames.sum(), steps.sum(), WalkPacer.MIN_STEP_S)
    }

    @Test
    fun a_long_absence_is_forgotten_and_broken_frames_move_nothing() {
        val pacer = WalkPacer()
        assertEquals(0.0, pacer.step(Double.NaN), 0.0)
        assertEquals(0.0, pacer.step(-1.0), 0.0)
        assertEquals(0.0, pacer.step(Double.POSITIVE_INFINITY), 0.0)
        pacer.step(30.0)
        assertTrue(pacer.owedS <= WalkPacer.MAX_OWED_S)
    }
}
