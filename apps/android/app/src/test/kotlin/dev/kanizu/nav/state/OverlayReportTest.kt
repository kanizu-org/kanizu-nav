package dev.kanizu.nav.state

import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.guidance.AnnouncePriority
import dev.kanizu.nav.guidance.VoicePreference
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.Parameterized

/**
 * An offline overlay applied mid-trip can replan the route (a detour) or withdraw it (ADR-05:
 * no step-free way is left). Core's `overlay.apply` report is the only reply that carries the
 * trip's one-shot `route_updated` or `step_free_blocked` cue: the next fix or tick clears it.
 * The controller follows that report, once, and only while it is about the route on show.
 */
@RunWith(Parameterized::class)
class OverlayReportTest(throughDispatcher: Boolean) {
    @get:Rule val sessions = SessionRule(throughDispatcher)
    private val session = FakeSession()
    private val events = mutableListOf<String>()
    private val elevatorBGuidance = GUIDANCE_JSON.replace("Turn right, walk 40 m", "Take elevator B")

    private fun controller(
        voice: VoicePreference = VoicePreference.ALERTS,
        haptics: Boolean = true,
        screenReader: Boolean = false,
    ): StationController {
        val prefs = object : GuidancePrefsStore {
            override fun getVoicePref() = voice
            override fun getHapticsEnabled() = haptics
        }
        return StationController(
            sessions.open(session),
            prefs = prefs,
            onSpeak = { text, _ -> events += "speak:$text" },
            onCancelSpeech = { events += "cancel" },
            onHaptic = { events += "haptic:$it" },
            isScreenReaderActive = { screenReader },
            onAnnounce = { text, _, priority -> events += "announce:$priority:$text" },
        ).also {
            it.map = FakeMap()
            it.load(KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON), KnzJson.decodeFromString<List<Poi>>(POIS_JSON), Lang.En)
        }
    }

    /** A step-free trip on route revision 1, walked a little; nothing said or felt yet. */
    private fun stepFreeTrip(c: StationController = controller()): StationController {
        c.directions(c.state.value.pois.first { it.poiId == "poi-cafe" }, RouteProfile.StepFree)
        session.navStartJson = """{"nav":null,"route_revision":1}"""
        c.startNav()
        session.navStartJson = null
        c.scrubDemoProgress(20.0)
        assertEquals(1L, c.navigating.routeRevision)
        events.clear()
        return c
    }

    private val StationController.navigating get() = state.value.phase as Phase.Navigating

    private fun navJson(seq: Long, phase: String, cues: String, prompt: String = "") =
        """{"seq":$seq,"fence":{"package_generation":1,"overlay_revision":2},"mode":"live","phase":$phase,"confidence":"high","banner":{"glyph":"warning","approximate":false,"primary":{"text":"x","lang":"en"},"tone":"attention","anchors":[null,null]},"hud":{"remaining_m":0.0,"remaining_s":0.0,"progress":0.0,"floor_changes_left":0,"strip":[],"strip_at":0.0}$prompt,"cues":[$cues],"step_index":0,"step_count":0,"progress_m":0.0,"locale":"en","voice":"alerts"}"""

    private val stepFreeCue =
        """{"cue_seq":40,"kind":"step_free_blocked","haptic":"step_free_blocked","spoken":{"text":"Step-free route is blocked","lang":"en"},"voice_level":"alerts","timestamp_ms":1}"""
    private val routeUpdatedCue =
        """{"cue_seq":41,"kind":"route_updated","haptic":"tick","spoken":{"text":"Route updated","lang":"en"},"voice_level":"alerts","timestamp_ms":1}"""

    private fun blockedReport(revision: Long, seq: Long = 900) =
        """{"applied":true,"changed":true,"fence":{"package_generation":1,"overlay_revision":2},"nav":${navJson(seq, """{"kind":"blocked","step_free":true}""", stepFreeCue, ""","prompt":{"kind":"step_free_blocked"}""")},"outcome":"step_free_blocked_by_outage","refusal":null,"route_revision":$revision,"guidance":null}"""

    private fun detourReport(revision: Long, seq: Long = 900) =
        """{"applied":true,"changed":true,"fence":{"package_generation":1,"overlay_revision":2},"nav":${navJson(seq, """{"kind":"guiding","maneuver":1,"stage":"cruise"}""", routeUpdatedCue)},"outcome":"route","guidance":$elevatorBGuidance,"route_revision":$revision}"""

    /** The core withdrew the route at [revision]: what `nav.guidance` answers from then on. */
    private fun coreWithdrew(revision: Long) {
        session.navGuidanceJson = """{"guidance":null,"route_revision":$revision}"""
    }

    @Test
    fun an_overlay_that_blocks_the_trip_pulses_and_speaks_the_step_free_alert_after_silencing_the_old_route() {
        val c = stepFreeTrip()
        val destination = c.navigating.destination
        coreWithdrew(5)

        c.applyOverlayReport(blockedReport(5))

        val nav = c.navigating
        assertEquals(listOf("haptic:step_free_blocked", "speak:Step-free route is blocked"), events.filter { it != "cancel" })
        assertTrue("stale speech is cancelled before the alert", events.indexOf("cancel") in 0 until events.indexOf("speak:Step-free route is blocked"))
        assertNull("no steps of the withdrawn route", nav.plan.guidance)
        assertEquals(5L, nav.routeRevision)
        assertTrue(nav.nav!!.phase.isBlocked)
        assertEquals("step_free_blocked", nav.nav!!.prompt!!.kind)
        assertEquals("the trip stays open on its destination", destination, nav.destination)
    }

    @Test
    fun an_overlay_detour_adopts_the_new_route_and_says_route_updated_after_silencing_the_old_one() {
        val c = stepFreeTrip()

        c.applyOverlayReport(detourReport(3))

        val nav = c.navigating
        assertEquals("Take elevator B", nav.plan.guidance!!.steps[2].instruction.en)
        assertEquals(3L, nav.routeRevision)
        assertEquals(RouteProfile.StepFree, nav.profile)
        assertEquals(listOf("cancel", "haptic:tick", "speak:Route updated"), events)
        assertEquals(0, session.count("nav.guidance"))
    }

    @Test
    fun the_alert_is_given_once_whatever_reads_the_trip_next() {
        val c = stepFreeTrip()
        coreWithdrew(5)
        c.applyOverlayReport(blockedReport(5))
        val alerts = events.count { it.startsWith("haptic:") || it.startsWith("speak:") }

        // The same report again, a heartbeat and a fix on the now-blocked trip.
        c.applyOverlayReport(blockedReport(5))
        session.navStateOverrideJson = navJson(901, """{"kind":"blocked","step_free":true}""", "")
        session.navTickExtraJson = ""","route_revision":5"""
        c.tick(1.0)
        c.navStepNext()

        assertEquals(2, alerts)
        assertEquals(alerts, events.count { it.startsWith("haptic:") || it.startsWith("speak:") })
    }

    @Test
    fun a_report_overtaken_by_a_later_route_is_dropped() {
        val c = stepFreeTrip()
        // A fix read first that the route moved on to revision 4.
        session.navGuidanceJson = """{"guidance":$elevatorBGuidance,"route_revision":4}"""
        session.scrubExtraJson = ""","route_revision":4"""
        c.navStepNext()
        assertEquals(4L, c.navigating.routeRevision)
        events.clear()
        val navBefore = c.navigating.nav

        c.applyOverlayReport(blockedReport(3))

        assertEquals(emptyList<String>(), events)
        assertEquals("Take elevator B", c.navigating.plan.guidance!!.steps[2].instruction.en)
        assertEquals(navBefore, c.navigating.nav)
    }

    @Test
    fun a_report_that_arrives_after_a_fix_caught_up_still_gives_its_alert_without_rolling_the_trip_back() {
        val c = stepFreeTrip()
        // The fix after the overlay read the withdrawal before the overlay's own report arrived.
        coreWithdrew(5)
        session.navStateOverrideJson = navJson(950, """{"kind":"blocked","step_free":true}""", "")
        session.scrubExtraJson = ""","route_revision":5"""
        c.navStepNext()
        assertEquals(5L, c.navigating.routeRevision)
        events.clear()

        c.applyOverlayReport(blockedReport(5, seq = 900))

        assertEquals(listOf("haptic:step_free_blocked", "speak:Step-free route is blocked"), events)
        assertEquals("the newer trip state stays", 950L, c.navigating.nav!!.seq)
    }

    @Test
    fun the_alert_follows_the_haptics_and_voice_settings() {
        val c = stepFreeTrip(controller(voice = VoicePreference.OFF, haptics = false))
        coreWithdrew(5)

        c.applyOverlayReport(blockedReport(5))

        assertEquals(emptyList<String>(), events.filter { it != "cancel" })
        assertNull(c.navigating.plan.guidance)
    }

    @Test
    fun a_screen_reader_hears_the_alert_assertively_instead_of_speech() {
        val c = stepFreeTrip(controller(voice = VoicePreference.AUTO, screenReader = true))
        coreWithdrew(5)

        c.applyOverlayReport(blockedReport(5))

        assertEquals(
            listOf("haptic:step_free_blocked", "announce:${AnnouncePriority.ASSERTIVE}:Step-free route is blocked"),
            events.filter { it != "cancel" },
        )
        assertEquals("Step-free route is blocked", c.state.value.screenReaderCue?.text)
    }

    @Test
    fun a_detour_with_a_new_warning_announces_it_once_before_the_route_alert() {
        val c = stepFreeTrip(controller(voice = VoicePreference.AUTO, screenReader = true))
        session.widthUnverified = true

        c.applyOverlayReport(detourReport(3))

        val announced = events.filter { it.startsWith("announce:") }
        assertEquals(2, announced.size)
        assertFalse("the warning describes the route adopted first", announced[0].endsWith("Route updated"))
        assertTrue(announced[1].endsWith("Route updated"))
        assertEquals("the alert is what stays on screen", "Route updated", c.state.value.screenReaderCue?.text)
        assertTrue(c.navigating.warnings.widthUnverified)

        // Reading the same route again announces nothing new.
        c.applyOverlayReport(detourReport(3))
        c.refreshRouteWarnings()
        assertEquals(announced, events.filter { it.startsWith("announce:") })
    }

    @Test
    fun a_report_that_left_the_route_alone_changes_nothing() {
        val c = stepFreeTrip()
        val before = c.navigating

        c.applyOverlayReport("""{"applied":true,"changed":true,"fence":{"package_generation":1,"overlay_revision":2}}""")

        assertEquals(emptyList<String>(), events)
        assertEquals(before.plan, c.navigating.plan)
        assertEquals(before.routeRevision, c.navigating.routeRevision)
    }

    @Test
    fun without_a_trip_a_report_is_ignored() {
        val c = controller()
        events.clear()
        val calls = session.calls.size

        c.applyOverlayReport(blockedReport(5))

        assertEquals(emptyList<String>(), events)
        assertEquals(calls, session.calls.size)
        assertTrue(c.state.value.phase !is Phase.Navigating)
    }

    companion object {
        @JvmStatic
        @Parameterized.Parameters(name = "throughDispatcher={0}")
        fun sessionPaths() = listOf(false, true)
    }
}
