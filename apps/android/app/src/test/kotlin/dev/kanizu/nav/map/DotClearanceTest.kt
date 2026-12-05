package dev.kanizu.nav.map

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DotClearanceTest {
    /** A 60 × 16 label: half-extents 30 × 8. */
    private fun near(cx: Float, cy: Float, px: Float = 0f, py: Float = 0f) = boxNearPoint(cx, cy, 30f, 8f, px, py, 15f)

    @Test
    fun a_label_on_the_dot_or_within_its_clearance_yields() {
        assertTrue("an entrance label where the traveller stands", near(0f, 0f))
        assertTrue("text running across the dot", near(25f, 3f))
        assertTrue("an edge 14 pt below the dot", near(0f, 22f))
        assertTrue("an edge 14 pt to the side", near(44f, 0f))
    }

    @Test
    fun a_label_clear_of_the_dot_stays() {
        assertFalse("an edge 16 pt below", near(0f, 24f))
        assertFalse("an edge 16 pt to the side", near(46f, 0f))
        // Both edges 11 pt off: inside the square round the dot, outside its circle (√242 ≈ 15.6 pt).
        assertFalse("a corner past the round clearance", near(41f, 19f))
    }
}
