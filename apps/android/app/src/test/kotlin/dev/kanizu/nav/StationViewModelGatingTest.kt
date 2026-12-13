package dev.kanizu.nav

import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.guidance.AnnouncePriority
import dev.kanizu.nav.guidance.VoicePreference
import dev.kanizu.nav.sensors.SensorCollecting
import dev.kanizu.nav.sensors.TripRecording
import dev.kanizu.nav.state.FakeMap
import dev.kanizu.nav.state.FakeSession
import dev.kanizu.nav.state.GuidancePrefsStore
import dev.kanizu.nav.state.pinByHand
import dev.kanizu.nav.state.PACKAGE_INFO_JSON
import dev.kanizu.nav.state.POIS_JSON
import dev.kanizu.nav.state.StationController
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.serialization.json.JsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class StationViewModelGatingTest {

    private class RecordingSensors(initiallyActive: Boolean = false) : SensorCollecting {
        override var isActive: Boolean = initiallyActive
        var starts = 0
        var stops = 0

        override fun start() {
            starts++
            isActive = true
        }

        override fun stop() {
            stops++
            isActive = false
        }
    }

    private class RecordingTrips : TripRecording {
        override var isRecording: Boolean = false
        var starts = 0
        var stops = 0
        val recordedPins = mutableListOf<String>()

        override fun start(stationId: String, packageGeneration: Int) {
            starts++
            isRecording = true
        }

        override fun stop(): File? {
            stops++
            isRecording = false
            return null
        }

        override fun recordSensors(payload: JsonObject) {}
        override fun recordPin(levelId: String, timestampMs: Long) {
            if (isRecording) recordedPins += levelId
        }

        override fun recordConfirmFloor(levelId: String, timestampMs: Long) {}
    }

    private class MemoryPrefs(
        var liveSensors: Boolean = true,
        var tripRecording: Boolean = true,
    ) : GuidancePrefsStore {
        var voice = VoicePreference.FULL
        override fun getVoicePref() = voice
        override fun setVoicePref(pref: VoicePreference) { voice = pref }
        override fun getLiveSensorsEnabled() = liveSensors
        override fun setLiveSensorsEnabled(enabled: Boolean) { liveSensors = enabled }
        override fun getTripRecordingEnabled() = tripRecording
        override fun setTripRecordingEnabled(enabled: Boolean) { tripRecording = enabled }
    }

    private val info get() = KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON)
    private val pois get() = KnzJson.decodeFromString<List<Poi>>(POIS_JSON)

    @Test
    fun superseded_background_load_does_not_cancel_speech_or_leak_shared_side_effects() {
        val activeFlow = MutableStateFlow<StationController?>(null)
        val sensors = RecordingSensors()
        val recorder = RecordingTrips()
        val prefs = MemoryPrefs(liveSensors = true, tripRecording = true)

        var renders = 0
        val spoken = mutableListOf<Pair<String, String>>()
        var speechCancels = 0
        val haptics = mutableListOf<String>()

        fun create(session: FakeSession): StationController = StationViewModel.buildGatedController(
            activeController = { activeFlow.value },
            session = session,
            requestRender = { renders++ },
            prefs = prefs,
            onSpeak = { text, lang -> spoken += text to lang },
            onCancelSpeech = { speechCancels++ },
            onHaptic = { haptics += it },
            isHeadphonesConnected = { true },
            sensorCollector = sensors,
            tripRecorder = recorder,
        )

        // Build and install the first controller, then start live navigation + trip recording.
        val firstSession = FakeSession()
        val firstMap = FakeMap()
        val first = create(firstSession).also {
            it.map = firstMap
            it.load(info, pois, Lang.En)
        }
        assertEquals("uninstalled load must not cancel speech", 0, speechCancels)
        assertEquals("uninstalled load must not request renders", 0, renders)

        activeFlow.value = first
        // Live mode has no demo start point: the traveller pins where they are.
        first.pinByHand(firstMap)
        val cafe = first.state.value.pois.first { it.poiId == "poi-cafe" }
        first.directions(cafe)
        first.startNav()
        first.setPlaying(false) // transitions into live sensor + trip recording mode

        assertTrue("installed controller started sensors", sensors.isActive)
        assertTrue("installed controller started trip recorder", recorder.isRecording)

        val rendersBefore = renders
        val cancelsBefore = speechCancels
        val spokenBefore = spoken.size
        val hapticsBefore = haptics.size
        val pinsBefore = recorder.recordedPins.size
        val sensorStopsBefore = sensors.stops
        val recorderStopsBefore = recorder.stops

        // A superseded/background load constructs a second controller and runs load() without installing.
        val superseded = create(FakeSession()).also {
            it.map = FakeMap()
            it.load(info, pois, Lang.En)
        }
        // Even direct calls on the uninstalled controller must not leak to shared host dependencies.
        superseded.setVoicePref(VoicePreference.OFF)

        assertEquals("background load must not cancel active speech", cancelsBefore, speechCancels)
        assertEquals("background load must not request renders on active host", rendersBefore, renders)
        assertEquals("background load must not speak", spokenBefore, spoken.size)
        assertEquals("background load must not fire haptics", hapticsBefore, haptics.size)
        assertEquals("background load pinAt must not write into active trip recording", pinsBefore, recorder.recordedPins.size)
        assertEquals("background load must not stop active sensors", sensorStopsBefore, sensors.stops)
        assertEquals("background load must not stop active recorder", recorderStopsBefore, recorder.stops)
        assertTrue(sensors.isActive)
        assertTrue(recorder.isRecording)

        // Active installed controller continues to work normally.
        first.setVoicePref(VoicePreference.OFF)
        assertEquals("installed controller still cancels speech when muted", cancelsBefore + 1, speechCancels)
        first.shutdownSensors()
        assertFalse(sensors.isActive)
        assertFalse(recorder.isRecording)
    }

    @Test
    fun sync_sensors_marks_ownership_when_only_trip_recorder_is_started() {
        // Sensor collector is already active before this controller starts navigation,
        // so only tripRecorder.start(...) runs inside syncSensorsForNavigation().
        val sensors = RecordingSensors(initiallyActive = true)
        val recorder = RecordingTrips()
        val prefs = MemoryPrefs(liveSensors = true, tripRecording = true)

        val map = FakeMap()
        val controller = StationController(
            session = FakeSession(),
            prefs = prefs,
            sensorCollector = sensors,
            tripRecorder = recorder,
        ).also {
            it.map = map
            it.load(info, pois, Lang.En)
        }
        controller.pinByHand(map)

        val cafe = controller.state.value.pois.first { it.poiId == "poi-cafe" }
        controller.directions(cafe)
        controller.startNav()
        controller.setPlaying(false)

        assertEquals("already-active collector was not restarted", 0, sensors.starts)
        assertEquals("trip recorder started by controller", 1, recorder.starts)
        assertTrue(recorder.isRecording)

        controller.endNav()
        assertFalse("endNav must stop tripRecorder started by this controller", recorder.isRecording)
        assertEquals(1, recorder.stops)
    }

    @Test
    fun build_gated_controller_gates_on_announce_to_installed_controller_only() {
        val activeFlow = MutableStateFlow<StationController?>(null)
        val sensors = RecordingSensors()
        val recorder = RecordingTrips()
        val prefs = MemoryPrefs(liveSensors = false, tripRecording = false)
        val announcements = mutableListOf<Triple<String, String, AnnouncePriority>>()

        fun cueSession(): FakeSession = FakeSession(
            navStateOverrideJson = """
                {"seq":1,"fence":{"package_generation":1,"overlay_revision":0},"mode":"live",
                 "phase":{"kind":"guiding","maneuver":1,"stage":"act"},"confidence":"high",
                 "banner":{"glyph":"turn_right","countdown_m":0,"approximate":false,"primary":{"text":"Turn right","lang":"en"},"tone":"route","anchors":[]},
                 "hud":{"remaining_m":30.0,"remaining_s":24.0,"progress":0.5,"floor_changes_left":0,"strip":[],"strip_at":0.5},
                 "cues":[
                   {"cue_seq":1,"kind":"act","voice_level":"alerts","spoken":{"text":"Turn right now","lang":"en"},"timestamp_ms":1000}
                 ],
                 "step_index":1,"step_count":4,"progress_m":10.0,"locale":"en","voice":"full"}
            """.trimIndent(),
        )

        fun create(session: FakeSession): StationController = StationViewModel.buildGatedController(
            activeController = { activeFlow.value },
            session = session,
            requestRender = {},
            prefs = prefs,
            onSpeak = { _, _ -> },
            onCancelSpeech = {},
            onHaptic = {},
            isHeadphonesConnected = { false },
            isScreenReaderActive = { true },
            onAnnounce = { text, lang, priority -> announcements += Triple(text, lang, priority) },
            sensorCollector = sensors,
            tripRecorder = recorder,
        )

        val installed = create(cueSession()).also {
            it.map = FakeMap()
            it.load(info, pois, Lang.En)
        }
        activeFlow.value = installed

        val cafe = installed.state.value.pois.first { it.poiId == "poi-cafe" }
        installed.directions(cafe)
        installed.startNav()
        assertEquals("installed controller must deliver onAnnounce", 1, announcements.size)
        assertEquals("Turn right now", announcements[0].first)
        assertEquals(AnnouncePriority.ASSERTIVE, announcements[0].third)

        // Superseded/uninstalled controller must not leak announcements.
        val superseded = create(cueSession()).also {
            it.map = FakeMap()
            it.load(info, pois, Lang.En)
        }
        superseded.directions(cafe)
        superseded.startNav()
        assertEquals("uninstalled controller must not invoke onAnnounce", 1, announcements.size)
    }
}
