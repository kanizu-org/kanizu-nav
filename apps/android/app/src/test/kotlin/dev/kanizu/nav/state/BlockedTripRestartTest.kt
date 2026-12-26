package dev.kanizu.nav.state

import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.core.RouteWarnings
import dev.kanizu.nav.i18n.Str
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.Parameterized

/**
 * A trip whose route the core withdrew (ADR-05, `blocked`) meets the route warnings and the
 * live restart: the warnings follow the route the core holds now, and live mode taking over a
 * blocked demo trip closes it to its preview and says why.
 */
@RunWith(Parameterized::class)
class BlockedTripRestartTest(throughDispatcher: Boolean) {
    @get:Rule val sessions = SessionRule(throughDispatcher)
    private val session = FakeSession()
    private val map = FakeMap()

    private fun blockedNavJson(prompt: String) =
        """{"seq":90,"fence":{"package_generation":1,"overlay_revision":2},"mode":"demo","phase":{"kind":"blocked","step_free":${prompt == "step_free_blocked"}},"confidence":"high","banner":{"glyph":"warning","approximate":false,"primary":{"text":"Ask station staff for assistance","lang":"en"},"tone":"attention","anchors":[null,null]},"hud":{"remaining_m":0.0,"remaining_s":0.0,"progress":0.0,"floor_changes_left":0,"strip":[],"strip_at":0.0},"prompt":{"kind":"$prompt"},"cues":[],"step_index":0,"step_count":0,"progress_m":0.0,"locale":"en","voice":"mute"}"""

    private fun controller(): StationController {
        val prefs = object : GuidancePrefsStore {
            private var liveSensors = false
            override fun getLiveSensorsEnabled() = liveSensors
            override fun setLiveSensorsEnabled(enabled: Boolean) { liveSensors = enabled }
        }
        return StationController(sessions.open(session), prefs = prefs).also {
            it.map = map
            it.load(KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON), KnzJson.decodeFromString<List<Poi>>(POIS_JSON), Lang.En)
        }
    }

    private fun StationController.cafe() = state.value.pois.first { it.poiId == "poi-cafe" }
    private val StationController.navigating get() = state.value.phase as? Phase.Navigating

    /** A step-free demo trip walked to 20 m, on a route the core says crosses a stale overlay. */
    private fun demoTripWithWarnings(): StationController {
        session.staleOverlay = true
        val c = controller()
        c.directions(c.cafe(), RouteProfile.StepFree)
        c.startNav()
        c.scrubDemoProgress(20.0)
        assertTrue(c.navigating!!.warnings.staleOverlay)
        return c
    }

    /**
     * The core blocked the trip on an overlay refresh this controller never read. The next demo
     * scrub finds no route, and the controller catches up through `nav.tick`.
     */
    private fun blockOnNextFix(c: StationController, prompt: String = "step_free_blocked") {
        session.navStateOverrideJson = blockedNavJson(prompt)
        session.navGuidanceJson = """{"guidance":null,"route_revision":5}"""
        session.navTickExtraJson = ""","route_revision":5"""
        // As the core: with the route withdrawn, `position.scrub`, `route.warnings` and `nav.start` find no route.
        session.noActiveRoute = true
        session.navStartErrorCode = "no_active_route"
        c.scrubDemoProgress(25.0)
        assertNull(c.navigating!!.plan.guidance)
        assertTrue(c.navigating!!.nav!!.phase.isBlocked)
    }

    @Test
    fun a_withdrawn_route_takes_its_warnings_with_it() {
        val c = demoTripWithWarnings()
        blockOnNextFix(c)

        assertEquals("no warning about a route that is no longer shown", RouteWarnings(), c.navigating!!.warnings)
    }

    @Test
    fun a_replacement_caught_up_on_a_fix_brings_its_own_warnings() {
        val c = demoTripWithWarnings()
        session.staleOverlay = false
        session.widthUnverified = true
        session.navGuidanceJson = """{"guidance":${GUIDANCE_JSON.replace("Turn right, walk 40 m", "Take elevator B")},"route_revision":4}"""
        session.scrubExtraJson = ""","route_revision":4"""
        c.scrubDemoProgress(25.0)

        val nav = c.navigating!!
        assertEquals("Take elevator B", nav.plan.guidance!!.steps[2].instruction.en)
        assertEquals(RouteWarnings(widthUnverified = true), nav.warnings)
    }

    @Test
    fun going_live_on_a_step_free_blocked_trip_closes_it_to_the_preview_and_says_why() {
        val c = demoTripWithWarnings()
        blockOnNextFix(c)
        val scrubs = session.count("position.scrub")
        c.setLiveSensorsEnabled(true)

        assertNull(c.navigating)
        val preview = c.state.value.phase as Phase.Preview
        assertEquals(RouteEndpoint.Place(c.cafe()), preview.destination)
        assertEquals(RouteProfile.StepFree, preview.profile)
        assertEquals(Str.stepFreeBlockedNav, c.state.value.toast?.text)
        assertNull("the block was measured from a made-up position", c.state.value.here)
        assertEquals("no made-up position in live mode", scrubs, session.count("position.scrub"))
    }

    @Test
    fun going_live_on_a_trip_with_no_route_left_closes_it_to_the_preview_and_says_why() {
        val c = demoTripWithWarnings()
        blockOnNextFix(c, prompt = "no_route")
        c.setLiveSensorsEnabled(true)

        assertNull(c.navigating)
        assertTrue(c.state.value.phase is Phase.Preview)
        assertEquals(Str.noRouteGeneric, c.state.value.toast?.text)
    }

    companion object {
        @JvmStatic
        @Parameterized.Parameters(name = "throughDispatcher={0}")
        fun sessionPaths() = listOf(false, true)
    }
}
