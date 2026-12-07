package dev.kanizu.nav.sensors

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.double
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class TripRecorderTest {
    @get:Rule
    val tempFolder = TemporaryFolder()

    @Test
    fun `real recorder writes header, redacted sensors, pin, and confirm_floor`() {
        val dir = tempFolder.newFolder("trips")
        val recorder = TripRecorder(dir)
        recorder.start("test-station", 1)
        assertTrue(recorder.isRecording)

        recorder.recordSensors(buildJsonObject {
            put("steps", JsonArray(listOf(buildJsonObject {
                put("timestamp_ms", 1000L)
                put("step_length_m", 0.7)
                put("heading_deg", 45.0)
                put("heading_accuracy_deg", 18.0)
                put("yaw_rel_deg", 93.0)
                put("pose_changed", false)
            })))
            put("baro", JsonArray(listOf(buildJsonObject {
                put("timestamp_ms", 1100L)
                put("pressure_hpa", 1005.0)
            })))
        })
        recorder.recordPin("level-1f", 2000L)
        recorder.recordConfirmFloor("level-2f", 3000L)

        val file = recorder.stop()
        assertNotNull(file)
        assertFalse(recorder.isRecording)
        assertTrue(file!!.exists())
        assertTrue(file.name.endsWith(".knztrip"))

        val lines = file.readLines()
        assertEquals(4, lines.size)

        val header = Json.parseToJsonElement(lines[0]).jsonObject
        assertEquals("knztrip-v1", header["schema"]!!.jsonPrimitive.content)
        assertEquals("test-station", header["station_id"]!!.jsonPrimitive.content)

        val sensors = Json.parseToJsonElement(lines[1]).jsonObject
        assertEquals("sensors", sensors["kind"]!!.jsonPrimitive.content)
        val step = sensors["steps"]!!.jsonArray[0].jsonObject
        assertEquals(93.0, step["yaw_rel_deg"]!!.jsonPrimitive.double, 0.001)
        assertNull("heading_accuracy_deg must be redacted", step["heading_accuracy_deg"])
        assertNotNull(sensors["baro"])

        val pin = Json.parseToJsonElement(lines[2]).jsonObject
        assertEquals("pin", pin["kind"]!!.jsonPrimitive.content)
        assertEquals("level-1f", pin["level_id"]!!.jsonPrimitive.content)

        val confirm = Json.parseToJsonElement(lines[3]).jsonObject
        assertEquals("confirm_floor", confirm["kind"]!!.jsonPrimitive.content)
        assertEquals("level-2f", confirm["level_id"]!!.jsonPrimitive.content)
    }

    @Test
    fun `real recorder clean room redaction omits radio bssids`() {
        val dir = tempFolder.newFolder("trips-redact")
        val recorder = TripRecorder(dir)
        recorder.start("redact-test", 2)

        recorder.recordSensors(buildJsonObject {
            put("steps", JsonArray(listOf(buildJsonObject {
                put("timestamp_ms", 5000L)
                put("step_length_m", 0.65)
                put("heading_deg", 90.0)
                put("heading_accuracy_deg", 20.0)
                put("yaw_rel_deg", 121.5)
                put("pose_changed", true)
            })))
            put("radio", JsonArray(listOf(buildJsonObject {
                put("timestamp_ms", 5500L)
                put("bssid", "aa:bb:cc:dd:ee:ff")
                put("rssi", -65)
            })))
        })

        val file = recorder.stop()
        assertNotNull(file)
        val lines = file!!.readLines()
        assertEquals(2, lines.size)

        val content = file.readText()
        assertFalse("raw BSSID must never be written", content.contains("aa:bb:cc:dd:ee:ff"))
        val sensors = Json.parseToJsonElement(lines[1]).jsonObject
        assertNull("radio array must be omitted", sensors["radio"])
        val step = sensors["steps"]!!.jsonArray[0].jsonObject
        assertEquals("true", step["pose_changed"]!!.jsonPrimitive.content)
        assertEquals(121.5, step["yaw_rel_deg"]!!.jsonPrimitive.double, 0.001)
        assertNull(step["heading_accuracy_deg"])
    }

    @Test
    fun `stop before start returns null`() {
        val dir = tempFolder.newFolder("trips-empty")
        val recorder = TripRecorder(dir)
        assertNull(recorder.stop())
        assertFalse(recorder.isRecording)
    }
}
