package dev.kanizu.nav.map

import org.junit.Assert.assertEquals
import org.junit.Test

class ObstaclesTest {
    @Test
    fun controls_go_in_points_from_whole_pixels() {
        // A floor rail at 2.5x: 140.4 px from the left edge rounds to 140 px, 56 pt.
        val rail = floatArrayOf(805.2f, 335.4f, 945.4f, 795.6f)
        assertEquals("{\"rects\":[{\"x\":322.0,\"y\":134.0,\"w\":56.0,\"h\":184.4}]}", obstaclesJson(listOf(rail), 2.5f))
    }

    @Test
    fun no_controls_clear_the_set_and_empty_ones_are_left_out() {
        assertEquals("{\"rects\":[]}", obstaclesJson(emptyList(), 3f))
        assertEquals("{\"rects\":[]}", obstaclesJson(listOf(floatArrayOf(10f, 10f, 10f, 40f), floatArrayOf(0f, 0f, Float.NaN, 1f)), 3f))
    }
}
