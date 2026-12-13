package dev.kanizu.nav.state

import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.i18n.Str
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * A `nav.start` on a trip already open (live mode taking over a demo trip, a replay, an Undo)
 * follows what the core answers: the trip goes on on the guidance the core replanned, or it
 * closes to its preview when the core found no route or could not start one.
 */
class RestartTripTest {
    private val session = FakeSession()
    private val map = FakeMap()
    private val refusedJson = """{"nav":null,"outcome":"step_free_blocked_by_outage","refusal":{},"route_revision":2}"""
    private val elevatorBGuidance = GUIDANCE_JSON.replace("Turn right, walk 40 m", "Take elevator B")

    private fun controller(live: Boolean): StationController {
        val prefs = object : GuidancePrefsStore {
            private var liveSensors = live
            override fun getLiveSensorsEnabled() = liveSensors
            override fun setLiveSensorsEnabled(enabled: Boolean) { liveSensors = enabled }
        }
        return StationController(session, prefs = prefs).also {
            it.map = map
            it.load(KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON), KnzJson.decodeFromString<List<Poi>>(POIS_JSON), Lang.En)
        }
    }

    private fun StationController.cafe() = state.value.pois.first { it.poiId == "poi-cafe" }
    private val StationController.navigating get() = state.value.phase as? Phase.Navigating
    private val StationController.preview get() = state.value.phase as? Phase.Preview

    /** A step-free demo trip walked to 50 m, on a made-up fix. */
    private fun demoTripWalkedHalfway(): StationController {
        val c = controller(live = false)
        c.directions(c.cafe(), RouteProfile.StepFree)
        c.startNav()
        c.scrubDemoProgress(50.0)
        return c
    }

    private fun assertClosedToPreview(c: StationController) {
        assertNull("no trip is left open on guidance the core no longer follows", c.navigating)
        val preview = c.preview!!
        assertEquals(RouteEndpoint.Place(c.cafe()), preview.destination)
        assertEquals(RouteProfile.StepFree, preview.profile)
    }

    // ── Demo to live ─────────────────────────────────────────────────────

    @Test
    fun going_live_on_a_trip_the_core_now_refuses_closes_it_to_the_preview() {
        val c = demoTripWalkedHalfway()
        val scrubs = session.count("position.scrub")
        session.navStartJson = refusedJson
        c.setLiveSensorsEnabled(true)

        assertClosedToPreview(c)
        assertEquals(Str.stepFreeBlockedNav, c.state.value.toast?.text)
        assertTrue("the live traveller has no fix yet: the preview asks for one", c.preview!!.needsOrigin)
        assertNull(c.state.value.here)
        assertEquals("no made-up position in live mode", scrubs, session.count("position.scrub"))
    }

    @Test
    fun going_live_when_the_core_cannot_start_the_trip_closes_it_to_the_preview() {
        val c = demoTripWalkedHalfway()
        session.navStartErrorCode = "no_active_route"
        c.setLiveSensorsEnabled(true)

        assertClosedToPreview(c)
        assertNull(c.state.value.here)
    }

    @Test
    fun going_live_on_a_trip_the_core_replanned_follows_the_new_guidance_and_its_warnings() {
        val c = demoTripWalkedHalfway()
        val scrubs = session.count("position.scrub")
        assertFalse(c.navigating!!.warnings.staleOverlay)
        session.staleOverlay = true
        session.navStartJson = """{"nav":null,"outcome":"route","guidance":$elevatorBGuidance,"route_revision":3}"""
        c.setLiveSensorsEnabled(true)

        val nav = c.navigating!!
        assertEquals("Take elevator B", nav.plan.guidance!!.steps[2].instruction.en)
        assertEquals(3L, nav.routeRevision)
        assertEquals(RouteProfile.StepFree, nav.profile)
        assertEquals(RouteEndpoint.Place(c.cafe()), nav.destination)
        assertEquals(0.0, nav.walk.progressM, 1e-9)
        assertFalse(nav.walk.playing)
        val calls = session.calls.map { it.first }
        assertTrue("warnings are read for the replacement route", calls.lastIndexOf("route.warnings") > calls.lastIndexOf("nav.start"))
        assertTrue(nav.warnings.staleOverlay)
        assertNull(c.state.value.here)
        assertEquals("no made-up position in live mode", scrubs, session.count("position.scrub"))
    }

    // ── Replay and Undo ──────────────────────────────────────────────────

    private fun liveTripArrived(): StationController {
        val c = controller(live = true)
        c.pinByHand(map)
        c.directions(c.cafe(), RouteProfile.StepFree)
        c.startNav()
        c.confirmArrival()
        assertTrue(c.navigating!!.arrived)
        return c
    }

    @Test
    fun replaying_a_trip_the_core_now_refuses_closes_it_to_the_preview() {
        val c = liveTripArrived()
        session.navStartJson = refusedJson
        c.setPlaying(true)

        assertClosedToPreview(c)
        assertEquals(Str.stepFreeBlockedNav, c.state.value.toast?.text)
    }

    @Test
    fun replaying_when_the_core_cannot_start_the_trip_closes_it_to_the_preview() {
        val c = liveTripArrived()
        session.navStartErrorCode = "no_active_route"
        c.setPlaying(true)

        assertClosedToPreview(c)
    }

    @Test
    fun undo_the_core_refuses_to_start_restores_no_trip() {
        val c = demoTripWalkedHalfway()
        c.endNav()
        session.navStartJson = refusedJson
        c.undoEndNav()

        assertNull(c.navigating)
        assertEquals(Str.stepFreeBlockedNav, c.state.value.toast?.text)
        assertTrue("no route is left on the map", session.calls.last { it.first == "route.clear" || it.first == "nav.start" }.first == "route.clear")
    }

    @Test
    fun undo_the_core_cannot_start_restores_no_trip() {
        val c = demoTripWalkedHalfway()
        c.endNav()
        session.navStartErrorCode = "no_active_route"
        c.undoEndNav()

        assertNull(c.navigating)
        assertEquals(Str.noRouteGeneric, c.state.value.toast?.text)
    }

    @Test
    fun a_start_the_core_cannot_make_stays_in_the_preview() {
        val c = controller(live = false)
        c.directions(c.cafe(), RouteProfile.StepFree)
        session.navStartErrorCode = "no_active_route"
        c.startNav()

        assertClosedToPreview(c)
    }
}
