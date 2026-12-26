package dev.kanizu.nav.state

import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.guidance.AnnouncePriority
import dev.kanizu.nav.guidance.VoicePreference
import dev.kanizu.nav.i18n.Str
import kotlinx.serialization.json.double
import kotlinx.serialization.json.jsonPrimitive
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
    private val haptics = mutableListOf<String>()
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
        haptics.clear()
        screenReaderOn = false
        controller = StationController(
            session = session,
            prefs = prefs,
            onSpeak = { text, lang -> spoken.add(text to lang) },
            onHaptic = { kind -> haptics.add(kind) },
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

    private val navigating get() = controller.state.value.phase as Phase.Navigating

    /** A demo walk ended at 35 of its 70 m, 5 m past the corner. */
    private fun endDemoWalkHalfway() {
        controller.directions(cafe)
        controller.startNav()
        controller.scrubDemoProgress(35.0)
        controller.endNav()
    }

    @Test
    fun undo_halfway_walks_on_from_the_same_spot() {
        endDemoWalkHalfway()
        controller.undoEndNav()

        assertEquals(35.0, navigating.walk.progressM, 1e-9)
        assertEquals("the same route: its guidance is not fetched again", 0, session.count("nav.guidance"))

        repeat(4) { controller.tick(0.25) }
        val walked = 35.0 + DemoWalk.WALK_MPS
        assertEquals(walked, navigating.walk.progressM, 1e-9)
        assertEquals(walked, session.last("position.scrub")!!["progress_m"]!!.jsonPrimitive.double, 1e-9)
        assertEquals("past the corner, on the way east", walked - 30.0, controller.state.value.here!!.xyz[0], 1e-9)
    }

    @Test
    fun undo_on_a_route_the_core_replanned_at_the_start_walks_the_new_guidance_from_its_start() {
        endDemoWalkHalfway()
        val elevatorB = GUIDANCE_JSON.replace("Turn right, walk 40 m", "Take elevator B")
        session.navStartJson = """{"nav":null,"outcome":"route","guidance":$elevatorB}"""
        controller.undoEndNav()

        assertEquals("Take elevator B", navigating.plan.guidance!!.steps[2].instruction.en)
        assertEquals(0.0, navigating.walk.progressM, 1e-9)
        repeat(4) { controller.tick(0.25) }
        assertEquals(DemoWalk.WALK_MPS, navigating.walk.progressM, 1e-9)
    }

    @Test
    fun undo_on_a_longer_way_round_walks_it_from_its_start() {
        endDemoWalkHalfway()
        // An outage in between: the way there now goes round.
        session.guidanceOverrideJson = GUIDANCE_JSON
            .replace("[0.0,30.0,30.0,70.0]", "[0.0,40.0,90.0,130.0]")
            .replace("""{"level":1,"xyz":[0.0,30.0,0.0]},{"level":1,"xyz":[0.0,30.0,0.0]}""", """{"level":1,"xyz":[-40.0,0.0,0.0]},{"level":1,"xyz":[0.0,30.0,0.0]}""")
        controller.undoEndNav()

        assertEquals(130.0, navigating.walk.totalM, 1e-9)
        assertEquals("35 m along another way is another spot", 0.0, navigating.walk.progressM, 1e-9)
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

    @Test
    fun undo_after_shorter_replanned_route_rebases_progress_without_jump_or_early_arrival() {
        controller.directions(cafe)
        controller.startNav()
        controller.scrubDemoProgress(50.0)
        val mid = controller.state.value.phase as Phase.Navigating
        assertEquals(50.0, mid.walk.progressM, 1e-3)

        controller.endNav()
        assertEquals(Phase.Browse, controller.state.value.phase)

        // Simulate session returning a shorter 35 m route on Undo (e.g. replanned from a closer origin).
        session.guidanceOverrideJson = """
            {"cumulative_m":[0.0,35.0],
             "points":[{"level":1,"xyz":[0.0,0.0,0.0]},{"level":1,"xyz":[35.0,0.0,0.0]}],
             "steps":[
              {"instruction":{"ja":"出発","en":"Start"},"maneuver":"start","distance_m":0.0,"cumulative_m":0.0,"level_id":"level-1f"},
              {"instruction":{"ja":"到着","en":"Arrive"},"maneuver":"arrive","distance_m":35.0,"cumulative_m":35.0,"level_id":"level-1f"}],
             "summary":{"distance_m":35.0,"duration_s":30.0,"level_ids":["level-1f"],"gates":0,"outdoor_m":0.0,"step_free":false}}
        """.trimIndent()

        controller.undoEndNav()
        val restored = controller.state.value.phase as? Phase.Navigating
        assertNotNull("Undo must restore Phase.Navigating when shorter route succeeds", restored)
        assertEquals(35.0, restored!!.walk.totalM, 1e-3)
        assertEquals("shorter replanned route must rebase progress to 0.0 instead of jumping to 50 m", 0.0, restored.walk.progressM, 1e-3)
        assertFalse("shorter replanned route must not falsely mark trip as arrived", restored.arrived)
    }

    @Test
    fun undo_aborts_cleanly_when_replan_fails_and_stays_in_browse() {
        controller.directions(cafe)
        controller.startNav()
        repeat(8) { controller.tick(0.25) }
        controller.endNav()
        assertEquals(Phase.Browse, controller.state.value.phase)

        session.noRouteRefused = true
        controller.undoEndNav()

        assertEquals("failed Undo re-plan must remain in Browse instead of half-restoring Navigating", Phase.Browse, controller.state.value.phase)
        val toast = controller.state.value.toast
        assertNotNull("failed Undo must show an error toast", toast)
        assertEquals(Str.noRouteGeneric, toast!!.text)
        assertNull("error toast must not keep Undo action", toast.action)

        // Subsequent Undo calls must be a no-op since snapshot was cleared.
        session.noRouteRefused = false
        controller.undoEndNav()
        assertEquals(Phase.Browse, controller.state.value.phase)
    }

    @Test
    fun undo_clears_poi_selection_and_replans_from_resolved_origin() {
        controller.directions(cafe)
        controller.startNav()
        controller.scrubDemoProgress(25.0)
        // Travellers' `here` is now mid-route at (0, 25).
        assertEquals(25.0, controller.state.value.here?.xyz?.get(1) ?: -1.0, 1e-3)

        controller.endNav()
        // User taps a POI during the 5 s Undo window.
        controller.selectPoi(cafe.poiId)
        assertTrue(controller.state.value.phase is Phase.Detail)

        val clearSelectionBefore = map.count("map.clear_selection")
        controller.undoEndNav()

        val restored = controller.state.value.phase as? Phase.Navigating
        assertNotNull("Undo must restore Navigating even after tapping a POI", restored)
        assertTrue("Undo must clear POI selection highlight on map", map.count("map.clear_selection") > clearSelectionBefore)
        val planFrom = session.last("route.plan")?.get("from")?.toString().orEmpty()
        assertTrue("Demo Walk Undo must re-plan from original resolved origin (0,0), got $planFrom", planFrom.contains("\"x\":0.0") && planFrom.contains("\"y\":0.0"))
        assertEquals(25.0, restored!!.walk.progressM, 1e-3)
    }

    @Test
    fun screen_reader_consecutive_identical_cues_emit_distinct_monotonic_ids() {
        screenReaderOn = true
        controller.setVoicePref(VoicePreference.AUTO)
        session.navStateOverrideJson = """
            {"seq":1,"fence":{"package_generation":1,"overlay_revision":0},"mode":"live",
             "phase":{"kind":"guiding","maneuver":1,"stage":"act"},"confidence":"high",
             "banner":{"glyph":"turn_left","countdown_m":5,"approximate":false,"primary":{"text":"Turn left","lang":"en"},"tone":"route","anchors":[]},
             "hud":{"remaining_m":50.0,"remaining_s":40.0,"progress":0.2,"floor_changes_left":0,"strip":[],"strip_at":0.2},
             "cues":[
               {"cue_seq":1,"kind":"act","haptic":"double","voice_level":"alerts","spoken":{"text":"Turn left now","lang":"en"},"timestamp_ms":1000}
             ],
             "step_index":1,"step_count":4,"progress_m":10.0,"locale":"en","voice":"full"}
        """.trimIndent()
        controller.directions(cafe)
        controller.startNav()
        val firstCue = controller.state.value.screenReaderCue
        assertNotNull(firstCue)
        assertEquals("Turn left now", firstCue!!.text)

        // Second consecutive cue with the exact same text at a later maneuver (> 15 m away to bypass spatial dedup).
        session.navStateOverrideJson = """
            {"seq":2,"fence":{"package_generation":1,"overlay_revision":0},"mode":"live",
             "phase":{"kind":"guiding","maneuver":2,"stage":"act"},"confidence":"high",
             "banner":{"glyph":"turn_left","countdown_m":5,"approximate":false,"primary":{"text":"Turn left","lang":"en"},"tone":"route","anchors":[]},
             "hud":{"remaining_m":20.0,"remaining_s":15.0,"progress":0.7,"floor_changes_left":0,"strip":[],"strip_at":0.7},
             "cues":[
               {"cue_seq":2,"kind":"act","haptic":"double","voice_level":"alerts","spoken":{"text":"Turn left now","lang":"en"},"timestamp_ms":5000}
             ],
             "step_index":2,"step_count":4,"progress_m":45.0,"locale":"en","voice":"full"}
        """.trimIndent()
        controller.scrubDemoProgress(45.0)
        val secondCue = controller.state.value.screenReaderCue
        assertNotNull(secondCue)
        assertEquals("Turn left now", secondCue!!.text)
        assertTrue("consecutive identical cues must get distinct monotonic ids (${firstCue.id} -> ${secondCue.id})", secondCue.id > firstCue.id)
        assertEquals("zero TTS calls when screen reader active", 0, spoken.size)
        assertEquals("both identical cues must invoke onAnnounce", 2, announced.size)
    }

    @Test
    fun preview_haptic_fires_directional_samples_only_when_haptics_enabled() {
        controller.setHapticsEnabled(true)
        controller.previewHaptic("turn_left")
        controller.previewHaptic("turn_right")
        assertEquals(listOf("turn_left", "turn_right"), haptics)

        controller.setHapticsEnabled(false)
        controller.previewHaptic("turn_left")
        assertEquals(listOf("turn_left", "turn_right"), haptics)
    }
}
