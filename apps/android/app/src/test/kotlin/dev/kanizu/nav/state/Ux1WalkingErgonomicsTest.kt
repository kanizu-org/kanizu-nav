package dev.kanizu.nav.state

import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.guidance.AnnouncePriority
import dev.kanizu.nav.guidance.VoicePreference
import dev.kanizu.nav.i18n.Str
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class Ux1WalkingErgonomicsTest {
    private val station = KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON)
    private val pois = KnzJson.decodeFromString<List<Poi>>(POIS_JSON)
    private val cafe = pois.first { it.poiId == "poi-cafe" }
    private lateinit var session: FakeSession
    private lateinit var map: FakeMap
    private lateinit var controller: StationController
    private var storedShowDemo = false
    private var storedLiveSensors = false
    private val spoken = mutableListOf<Pair<String, String>>()
    private val announced = mutableListOf<Triple<String, String, AnnouncePriority>>()
    private var screenReaderOn = false

    private val prefs = object : GuidancePrefsStore {
        override fun getShowDemoControls(): Boolean = storedShowDemo
        override fun setShowDemoControls(enabled: Boolean) { storedShowDemo = enabled }
        override fun getLiveSensorsEnabled(): Boolean = storedLiveSensors
        override fun setLiveSensorsEnabled(enabled: Boolean) { storedLiveSensors = enabled }
    }

    @Before
    fun setUp() {
        session = FakeSession()
        map = FakeMap()
        storedShowDemo = false
        storedLiveSensors = false
        spoken.clear()
        announced.clear()
        screenReaderOn = false
        controller = StationController(
            session = session,
            prefs = prefs,
            onSpeak = { text, lang -> spoken.add(text to lang) },
            isScreenReaderActive = { screenReaderOn },
            onAnnounce = { text, lang, priority -> announced.add(Triple(text, lang, priority)) },
        )
        controller.map = map
        controller.load(station, pois, Lang.En)
    }

    @Test
    fun demo_controls_default_off_and_demo_walk_still_advances_smoothly() {
        assertFalse("showDemoControls defaults OFF for clean production-look Demo Walk", controller.state.value.showDemoControls)
        assertTrue("autoWalk remains ON by default", controller.state.value.autoWalk)

        controller.directions(cafe)
        controller.startNav()
        val startPhase = controller.state.value.phase as Phase.Navigating
        assertTrue(startPhase.walk.playing)
        assertEquals(0.0, startPhase.walk.progressM, 1e-6)

        // Advance demo walk while demo scrubber is hidden.
        repeat(8) { controller.tick(0.25) }
        val moved = controller.state.value.phase as Phase.Navigating
        assertTrue("Demo Walk must still advance when scrubber is hidden", moved.walk.progressM > 1.0)

        // Toggle showDemoControls ON and persist.
        controller.setShowDemoControls(true)
        assertTrue(controller.state.value.showDemoControls)
        assertTrue(storedShowDemo)

        // Scrubbing works cleanly when toggled on.
        controller.scrubDemoProgress(25.0)
        val scrubbed = controller.state.value.phase as Phase.Navigating
        assertEquals(25.0, scrubbed.walk.progressM, 1e-3)
    }

    @Test
    fun back_in_navigating_steps_down_non_destructively_and_never_ends_route() {
        controller.directions(cafe)
        controller.startNav()
        controller.setNavOptionsOpen(true)
        controller.setFollowing(false)

        // 1st Back: closes Options panel.
        assertTrue(controller.back())
        val afterFirst = controller.state.value.phase as Phase.Navigating
        assertFalse(afterFirst.optionsOpen)
        assertFalse(afterFirst.following)

        // 2nd Back: exits Overview back to Follow.
        assertTrue(controller.back())
        val afterSecond = controller.state.value.phase as Phase.Navigating
        assertTrue(afterSecond.following)

        // 3rd Back: stops and does nothing further — NEVER ends navigation.
        assertFalse(controller.back())
        assertTrue("active navigation must remain intact after Back", controller.state.value.phase is Phase.Navigating)
    }

    @Test
    fun explicit_end_shows_5s_undo_toast_and_undo_restores_active_navigation() {
        controller.directions(cafe)
        controller.startNav()
        repeat(10) { controller.tick(0.25) }
        val beforeEnd = controller.state.value.phase as Phase.Navigating
        val progressBeforeEnd = beforeEnd.walk.progressM
        assertTrue(progressBeforeEnd > 2.0)

        controller.endNav()
        assertEquals(Phase.Browse, controller.state.value.phase)
        val toast = controller.state.value.toast
        assertNotNull("endNav must show Route ended toast", toast)
        assertEquals(Str.routeEnded, toast!!.text)
        assertEquals(Str.undo, toast.actionLabel)
        assertEquals(ToastAction.UndoEndNav, toast.action)
        assertEquals(StationController.UNDO_TOAST_DURATION_MS, toast.durationMs)

        // Tap Undo: restores active navigation at preserved progress.
        controller.undoEndNav()
        val restored = controller.state.value.phase as? Phase.Navigating
        assertNotNull("Undo must restore Phase.Navigating", restored)
        assertEquals(progressBeforeEnd, restored!!.walk.progressM, 1e-3)
        assertEquals(RouteEndpoint.Place(cafe), restored.destination)
        assertNull("Undo must clear toast", controller.state.value.toast)

        // Ending again and letting the toast expire clears the undo snapshot.
        controller.endNav()
        val secondToast = controller.state.value.toast!!
        controller.consumeToast(secondToast.id)
        controller.undoEndNav()
        assertEquals("expired undo snapshot must not restore nav", Phase.Browse, controller.state.value.phase)
    }

    @Test
    fun sensor_permission_denial_reverts_toggle_and_offers_open_settings() {
        controller.onSensorPermissionResult(granted = false)
        assertFalse("liveSensorsEnabled must revert to OFF on permission denial", controller.state.value.liveSensorsEnabled)
        assertFalse(storedLiveSensors)
        val toast = controller.state.value.toast
        assertNotNull(toast)
        assertEquals(Str.sensorPermissionDenied, toast!!.text)
        assertEquals(Str.openSettings, toast.actionLabel)
        assertEquals(ToastAction.OpenSettings, toast.action)

        controller.consumeToast(toast.id)
        controller.onSensorPermissionResult(granted = true)
        assertTrue("liveSensorsEnabled turns ON when permissions granted", controller.state.value.liveSensorsEnabled)
        assertTrue(storedLiveSensors)
        assertNull(controller.state.value.toast)
    }

    @Test
    fun screen_reader_active_routes_cues_to_accessibility_announcement_with_zero_tts() {
        screenReaderOn = true
        controller.setVoicePref(VoicePreference.AUTO)
        session.navStateOverrideJson = """
            {"seq":1,"fence":{"package_generation":1,"overlay_revision":0},"mode":"live",
             "phase":{"kind":"guiding","maneuver":1,"stage":"prepare"},"confidence":"high",
             "banner":{"glyph":"turn_left","countdown_m":20,"approximate":false,"primary":{"text":"Turn left","lang":"en"},"tone":"route","anchors":[]},
             "hud":{"remaining_m":50.0,"remaining_s":40.0,"progress":0.2,"floor_changes_left":0,"strip":[],"strip_at":0.2},
             "cues":[
               {"cue_seq":1,"kind":"prepare","voice_level":"full","spoken":{"text":"In 20 meters turn left","lang":"en"},"timestamp_ms":1000},
               {"cue_seq":2,"kind":"act","haptic":"double","voice_level":"alerts","spoken":{"text":"Turn left now","lang":"en"},"timestamp_ms":1001}
             ],
             "step_index":1,"step_count":4,"progress_m":10.0,"locale":"en","voice":"full"}
        """.trimIndent()
        controller.directions(cafe)
        controller.startNav()

        assertEquals("zero TTS calls when screen reader is active", 0, spoken.size)
        assertEquals("exactly 1 announcement per cue", 2, announced.size)
        assertEquals(AnnouncePriority.POLITE, announced[0].third)
        assertEquals(AnnouncePriority.ASSERTIVE, announced[1].third)
        assertEquals("Turn left now", controller.state.value.screenReaderCue?.text)
        assertEquals(AnnouncePriority.ASSERTIVE, controller.state.value.screenReaderCue?.priority)
    }
}
