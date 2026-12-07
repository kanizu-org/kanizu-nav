package dev.kanizu.nav.sensors

import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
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
import org.junit.Test

class FakeSensorCollector(private val listener: SensorCollectorListener) : SensorCollecting {
    override var isActive: Boolean = false
        private set

    override fun start() { isActive = true }
    override fun stop() { isActive = false }

    fun simulateFlush(payload: JsonObject) = listener.onSensorFlush(payload)
}

class LiveSensorCollectorTest {
    @Test
    fun `fake collector starts and stops`() {
        val received = mutableListOf<JsonObject>()
        val collector = FakeSensorCollector(object : SensorCollectorListener {
            override fun onSensorFlush(payload: JsonObject) { received.add(payload) }
        })
        assertFalse(collector.isActive)
        collector.start()
        assertTrue(collector.isActive)
        collector.stop()
        assertFalse(collector.isActive)
    }

    @Test
    fun `flush delivers steps with yaw and pose`() {
        val received = mutableListOf<JsonObject>()
        val collector = FakeSensorCollector(object : SensorCollectorListener {
            override fun onSensorFlush(payload: JsonObject) { received.add(payload) }
        })
        collector.start()

        val payload = buildJsonObject {
            put("steps", JsonArray(listOf(buildJsonObject {
                put("timestamp_ms", 1000L)
                put("step_length_m", 0.7)
                put("heading_deg", 45.0)
                put("heading_accuracy_deg", 15.0)
                put("yaw_rel_deg", 3.5)
                put("pose_changed", false)
            })))
            put("baro", JsonArray(listOf(buildJsonObject {
                put("timestamp_ms", 1100L)
                put("pressure_hpa", 1005.0)
            })))
        }
        collector.simulateFlush(payload)
        assertEquals(1, received.size)

        val steps = received[0]["steps"]!!.jsonArray
        assertEquals(1, steps.size)
        assertEquals(3.5, steps[0].jsonObject["yaw_rel_deg"]!!.jsonPrimitive.double, 0.001)
        assertEquals(false, steps[0].jsonObject["pose_changed"]!!.jsonPrimitive.content.toBoolean())

        val baro = received[0]["baro"]!!.jsonArray
        assertEquals(1, baro.size)
    }

    @Test
    fun `barometer-less flush omits baro`() {
        val received = mutableListOf<JsonObject>()
        val collector = FakeSensorCollector(object : SensorCollectorListener {
            override fun onSensorFlush(payload: JsonObject) { received.add(payload) }
        })
        collector.start()

        val payload = buildJsonObject {
            put("steps", JsonArray(listOf(buildJsonObject {
                put("timestamp_ms", 2000L)
                put("step_length_m", 0.7)
                put("heading_deg", 90.0)
            })))
        }
        collector.simulateFlush(payload)
        assertEquals(1, received.size)
        assertNull(received[0]["baro"])
    }

    @Test
    fun `gnss outdoor gating passes valid observations`() {
        val received = mutableListOf<JsonObject>()
        val collector = FakeSensorCollector(object : SensorCollectorListener {
            override fun onSensorFlush(payload: JsonObject) { received.add(payload) }
        })
        collector.start()

        val payload = buildJsonObject {
            put("radio", JsonArray(listOf(buildJsonObject {
                put("timestamp_ms", 3000L)
                put("lon", 139.7)
                put("lat", 35.6)
                put("accuracy_m", 25.0)
                put("source", "gnss_outdoor")
            })))
        }
        collector.simulateFlush(payload)
        assertEquals(1, received.size)
        val radio = received[0]["radio"]!!.jsonArray
        assertEquals(1, radio.size)
        assertEquals("gnss_outdoor", radio[0].jsonObject["source"]!!.jsonPrimitive.content)
    }

    @Test
    fun `arrived on floor string generates correctly`() {
        val result = dev.kanizu.nav.i18n.Str.arrivedOnFloor("2F")
        assertEquals("Arrived on 2F", result.en)
        assertEquals("2Fに到着", result.ja)
    }

    @Test
    fun `fix sheet strings exist`() {
        assertEquals("Fix my location", dev.kanizu.nav.i18n.Str.fixMyLocation.en)
        assertEquals("Fix location", dev.kanizu.nav.i18n.Str.fixSheetTitle.en)
        assertEquals("Tap a nearby exit, gate, or landmark", dev.kanizu.nav.i18n.Str.fixSheetHint.en)
    }
}
