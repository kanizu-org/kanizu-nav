package dev.kanizu.nav.sensors

import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class FakeTripRecorder : TripRecording {
    override var isRecording: Boolean = false
        private set
    val events = mutableListOf<JsonObject>()
    private var file: File? = null

    override fun start(stationId: String, packageGeneration: Int) {
        if (isRecording) return
        isRecording = true
        val dir = File(System.getProperty("java.io.tmpdir"), "knztrip-test").apply { mkdirs() }
        file = File(dir, "${stationId}_test.knztrip")
    }

    override fun stop(): File? {
        if (!isRecording) return null
        isRecording = false
        return file
    }

    override fun recordSensors(payload: JsonObject) {
        if (!isRecording) return
        events.add(buildJsonObject {
            put("kind", "sensors")
            payload["steps"]?.let { put("steps", it) }
            payload["baro"]?.let { put("baro", it) }
        })
    }

    override fun recordPin(levelId: String, timestampMs: Long) {
        if (!isRecording) return
        events.add(buildJsonObject {
            put("kind", "pin")
            put("timestamp_ms", timestampMs)
            put("level_id", levelId)
        })
    }

    override fun recordConfirmFloor(levelId: String, timestampMs: Long) {
        if (!isRecording) return
        events.add(buildJsonObject {
            put("kind", "confirm_floor")
            put("timestamp_ms", timestampMs)
            put("level_id", levelId)
        })
    }
}

class TripRecorderTest {
    @Test
    fun `start and stop produces events`() {
        val recorder = FakeTripRecorder()
        recorder.start("test-station", 1)
        assertTrue(recorder.isRecording)

        recorder.recordSensors(buildJsonObject {
            put("steps", JsonArray(listOf(buildJsonObject {
                put("timestamp_ms", 1000L)
                put("step_length_m", 0.7)
                put("heading_deg", 45.0)
                put("yaw_rel_deg", 3.0)
            })))
            put("baro", JsonArray(listOf(buildJsonObject {
                put("timestamp_ms", 1100L)
                put("pressure_hpa", 1005.0)
            })))
        })
        recorder.recordPin("level-1f", 2000)
        recorder.recordConfirmFloor("level-2f", 3000)

        val file = recorder.stop()
        assertNotNull(file)
        assertFalse(recorder.isRecording)
        assertEquals(3, recorder.events.size)

        assertEquals("sensors", recorder.events[0]["kind"]!!.jsonPrimitive.content)
        assertEquals("pin", recorder.events[1]["kind"]!!.jsonPrimitive.content)
        assertEquals("level-1f", recorder.events[1]["level_id"]!!.jsonPrimitive.content)
        assertEquals("confirm_floor", recorder.events[2]["kind"]!!.jsonPrimitive.content)
        assertEquals("level-2f", recorder.events[2]["level_id"]!!.jsonPrimitive.content)
    }

    @Test
    fun `clean room redaction omits radio bssids`() {
        val recorder = FakeTripRecorder()
        recorder.start("redact-test", 2)

        recorder.recordSensors(buildJsonObject {
            put("steps", JsonArray(listOf(buildJsonObject {
                put("timestamp_ms", 5000L)
                put("step_length_m", 0.65)
                put("heading_deg", 90.0)
                put("yaw_rel_deg", 1.5)
                put("pose_changed", true)
            })))
            put("radio", JsonArray(listOf(buildJsonObject {
                put("timestamp_ms", 5500L)
                put("bssid", "aa:bb:cc:dd:ee:ff")
                put("rssi", -65)
            })))
        })

        recorder.stop()
        assertEquals(1, recorder.events.size)
        val sensors = recorder.events[0]
        assertNull(sensors["radio"])
        val steps = sensors["steps"]
        assertNotNull(steps)
    }

    @Test
    fun `stop before start returns null`() {
        val recorder = FakeTripRecorder()
        assertNull(recorder.stop())
        assertFalse(recorder.isRecording)
    }
}
