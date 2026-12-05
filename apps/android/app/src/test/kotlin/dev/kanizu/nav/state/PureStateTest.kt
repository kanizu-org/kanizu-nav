package dev.kanizu.nav.state

import dev.kanizu.nav.core.Guidance
import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.Lang
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DemoWalkTest {
    @Test
    fun walks_at_pace_times_speed_and_stops_at_the_destination() {
        var walk = DemoWalk(totalM = 10.0, playing = true, speed = 2f)
        walk = walk.advance(0.1)
        assertEquals(0.26, walk.progressM, 1e-9)
        repeat(100) { walk = walk.advance(0.2) }
        assertEquals(10.0, walk.progressM, 1e-9)
        assertTrue(walk.arrived)
        assertFalse(walk.playing)
    }

    @Test
    fun a_zero_length_walk_has_arrived_and_stops_playing() {
        val walk = DemoWalk(totalM = 0.0, playing = true)
        assertTrue(walk.arrived)
        val next = walk.advance(0.1)
        assertTrue(next.arrived)
        assertFalse(next.playing)
        assertEquals(next, next.advance(0.1))
    }

    @Test
    fun paused_late_or_broken_frames_do_not_move_the_traveller_far() {
        val paused = DemoWalk(totalM = 100.0, playing = false)
        assertEquals(paused, paused.advance(1.0))
        val playing = DemoWalk(totalM = 100.0, playing = true)
        assertEquals(DemoWalk.WALK_MPS * DemoWalk.MAX_STEP_S, playing.advance(30.0).progressM, 1e-9)
        assertEquals(playing, playing.advance(Double.NaN))
        assertEquals(DemoWalk.MAX_SPEED, playing.withSpeed(100f).speed)
    }
}

class RouteGeometryTest {
    private val guidance = KnzJson.decodeFromString<Guidance>(GUIDANCE_JSON)

    @Test
    fun heading_follows_the_segment_underfoot() {
        assertEquals(0.0, RouteGeometry.headingDegAt(guidance, 10.0)!!, 1e-9)
        // At the corner the zero-length segment has no direction: the next one decides.
        assertEquals(90.0, RouteGeometry.headingDegAt(guidance, 30.0)!!, 1e-9)
        assertEquals(90.0, RouteGeometry.headingDegAt(guidance, 69.0)!!, 1e-9)
    }

    @Test
    fun a_route_that_only_goes_up_has_no_heading() {
        val lift = KnzJson.decodeFromString<Guidance>("""{"cumulative_m":[0,6],"points":[{"level":0,"xyz":[1,1,0]},{"level":1,"xyz":[1,1,6]}]}""")
        assertNull(RouteGeometry.headingDegAt(lift, 0.0))
    }

    @Test
    fun steps_advance_as_their_ends_are_passed() {
        assertEquals(1, RouteGeometry.stepAt(guidance, 0.0))
        assertEquals(2, RouteGeometry.stepAt(guidance, 30.0))
        assertEquals(3, RouteGeometry.stepAt(guidance, 70.0))
    }
}

class FormatTest {
    @Test
    fun hud_numbers_read_as_the_web_prototype_prints_them() {
        assertEquals("186 m", Format.metres(186.4))
        assertEquals("1.2 km", Format.metres(1234.0))
        assertEquals("残り 3分", Format.remaining(190.0, Lang.Ja))
        assertEquals("3 min", Format.remaining(190.0, Lang.En))
        assertEquals("1分未満", Format.remaining(20.0, Lang.Ja))
        assertTrue(Format.arrival(0, 60.0, Lang.Ja).endsWith(" 着"))
        assertTrue(Format.arrival(0, 60.0, Lang.En).startsWith("arrive "))
    }
}
