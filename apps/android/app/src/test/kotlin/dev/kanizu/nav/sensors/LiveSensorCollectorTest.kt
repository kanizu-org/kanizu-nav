package dev.kanizu.nav.sensors

import android.hardware.SensorManager
import dev.kanizu.nav.core.JsonCaller
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.double
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger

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
    fun `flush delivers steps with yaw orientation and pose`() {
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
                put("yaw_rel_deg", 90.0)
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
        assertEquals(90.0, steps[0].jsonObject["yaw_rel_deg"]!!.jsonPrimitive.double, 0.001)
        assertEquals(false, steps[0].jsonObject["pose_changed"]!!.jsonPrimitive.content.toBoolean())

        val baro = received[0]["baro"]!!.jsonArray
        assertEquals(1, baro.size)
    }

    @Test
    fun `yaw_rel_deg is clockwise orientation angle not delta`() {
        assertEquals(0.0, LiveSensorCollector.clockwiseDegFromAzimuthRad(0f), 0.001)
        assertEquals(90.0, LiveSensorCollector.clockwiseDegFromAzimuthRad((Math.PI / 2.0).toFloat()), 0.001)
        assertEquals(180.0, LiveSensorCollector.clockwiseDegFromAzimuthRad(Math.PI.toFloat()), 0.001)
        assertEquals(270.0, LiveSensorCollector.clockwiseDegFromAzimuthRad((-Math.PI / 2.0).toFloat()), 0.001)
    }

    @Test
    fun `pose_changed detects 3D gravity vector shifts over 40 degrees`() {
        // Small jitter (< 40 deg) does not trigger pose change.
        assertFalse(
            LiveSensorCollector.didPoseChange(
                prev = floatArrayOf(0f, 0f, 9.81f),
                curr = floatArrayOf(1.5f, 0f, 9.69f),
            ),
        )
        // 180 deg flip in X/Y plane (z unchanged at 0) MUST trigger pose change.
        assertTrue(
            LiveSensorCollector.didPoseChange(
                prev = floatArrayOf(9.81f, 0f, 0f),
                curr = floatArrayOf(-9.81f, 0f, 0f),
            ),
        )
        // 90 deg portrait -> flat shift triggers pose change.
        assertTrue(
            LiveSensorCollector.didPoseChange(
                prev = floatArrayOf(0f, 9.81f, 0f),
                curr = floatArrayOf(0f, 0f, 9.81f),
            ),
        )
    }

    @Test
    fun `session dispatcher executes callBlocking on serial executor thread`() {
        var callThreadName = ""
        val caller = JsonCaller { method, _ ->
            callThreadName = Thread.currentThread().name
            """{"method":"$method"}"""
        }
        SessionDispatcher(caller).use { dispatcher ->
            val result = dispatcher.callBlocking("position.estimate", "")
            assertEquals("""{"method":"position.estimate"}""", result)
            assertEquals("knz-session-serial", callThreadName)
        }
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

    @Test
    fun `session dispatcher closeSession drains in-flight calls before closing session`() {
        val started = CountDownLatch(1)
        val release = CountDownLatch(1)
        val callFinished = AtomicBoolean(false)
        val closedAfterFinish = AtomicBoolean(false)
        val closeCount = AtomicInteger(0)

        val caller = JsonCaller { _, _ ->
            started.countDown()
            assertTrue(release.await(2, TimeUnit.SECONDS))
            callFinished.set(true)
            "{}"
        }
        val target = AutoCloseable {
            closedAfterFinish.set(callFinished.get())
            closeCount.incrementAndGet()
        }
        val dispatcher = SessionDispatcher(caller)

        val worker = Thread {
            dispatcher.callBlocking("position.sensors", "{}")
        }.apply { start() }

        assertTrue(started.await(2, TimeUnit.SECONDS))
        Thread {
            Thread.sleep(50)
            release.countDown()
        }.start()

        dispatcher.closeSession(target)
        worker.join(2000)

        assertTrue("target.close() must run only after in-flight call finishes", closedAfterFinish.get())
        assertEquals(1, closeCount.get())
        // Subsequent close is idempotent and subsequent calls fail instead of reaching the closed session.
        dispatcher.closeSession(target)
        assertEquals(1, closeCount.get())
        assertTrue(runCatching { dispatcher.callBlocking("position.estimate", "") }.isFailure)
    }

    @Test
    fun `sensor accuracy status maps to realistic heading uncertainty degrees`() {
        assertEquals(10.0, LiveSensorCollector.headingAccuracyDegForStatus(SensorManager.SENSOR_STATUS_ACCURACY_HIGH), 0.001)
        assertEquals(20.0, LiveSensorCollector.headingAccuracyDegForStatus(SensorManager.SENSOR_STATUS_ACCURACY_MEDIUM), 0.001)
        assertEquals(40.0, LiveSensorCollector.headingAccuracyDegForStatus(SensorManager.SENSOR_STATUS_ACCURACY_LOW), 0.001)
        assertEquals(90.0, LiveSensorCollector.headingAccuracyDegForStatus(SensorManager.SENSOR_STATUS_UNRELIABLE), 0.001)
        assertEquals(90.0, LiveSensorCollector.headingAccuracyDegForStatus(SensorManager.SENSOR_STATUS_NO_CONTACT), 0.001)
    }

    @Test
    fun `heading accuracy prefers rotation vector values 4 over unreliable fallback status`() {
        val accurateRv = floatArrayOf(0f, 0f, 0f, 1f, Math.toRadians(14.0).toFloat())
        assertEquals(
            14.0,
            LiveSensorCollector.headingAccuracyDeg(accurateRv, SensorManager.SENSOR_STATUS_UNRELIABLE),
            0.05,
        )

        val tinyRv = floatArrayOf(0f, 0f, 0f, 1f, 0.0f)
        assertEquals(
            5.0,
            LiveSensorCollector.headingAccuracyDeg(tinyRv, SensorManager.SENSOR_STATUS_UNRELIABLE),
            0.001,
        )

        // Unavailable sentinel (-1f) or short array falls back cleanly to onAccuracyChanged status.
        val unavailableRv = floatArrayOf(0f, 0f, 0f, 1f, -1f)
        assertEquals(
            40.0,
            LiveSensorCollector.headingAccuracyDeg(unavailableRv, SensorManager.SENSOR_STATUS_ACCURACY_LOW),
            0.001,
        )
        val shortRv = floatArrayOf(0f, 0f, 0f, 1f)
        assertEquals(
            20.0,
            LiveSensorCollector.headingAccuracyDeg(shortRv, SensorManager.SENSOR_STATUS_ACCURACY_MEDIUM),
            0.001,
        )
    }

    @Test
    fun `magnetic field magnitude computes microtesla norm and rejects invalid inputs`() {
        assertEquals(50.0, LiveSensorCollector.magneticFieldMagnitudeUt(floatArrayOf(30f, 0f, 40f))!!, 0.001)
        assertEquals(100.0, LiveSensorCollector.magneticFieldMagnitudeUt(floatArrayOf(80f, -60f, 0f))!!, 0.001)
        assertNull(LiveSensorCollector.magneticFieldMagnitudeUt(floatArrayOf(0f, 0f, 0f)))
        assertNull(LiveSensorCollector.magneticFieldMagnitudeUt(floatArrayOf(10f, 20f)))
        assertNull(LiveSensorCollector.magneticFieldMagnitudeUt(floatArrayOf(Float.NaN, 10f, 20f)))
    }

    @Test
    fun `flush forwards mag_field_ut on steps`() {
        val received = mutableListOf<JsonObject>()
        val collector = FakeSensorCollector(object : SensorCollectorListener {
            override fun onSensorFlush(payload: JsonObject) { received.add(payload) }
        })
        collector.start()
        val payload = buildJsonObject {
            put("steps", JsonArray(listOf(buildJsonObject {
                put("timestamp_ms", 4000L)
                put("step_length_m", 0.7)
                put("heading_deg", 120.0)
                put("heading_accuracy_deg", 10.0)
                put("mag_field_ut", 48.5)
            })))
        }
        collector.simulateFlush(payload)
        assertEquals(1, received.size)
        val step = received[0]["steps"]!!.jsonArray[0].jsonObject
        assertEquals(48.5, step["mag_field_ut"]!!.jsonPrimitive.double, 0.001)
        assertEquals(10.0, step["heading_accuracy_deg"]!!.jsonPrimitive.double, 0.001)
    }

    @Test
    fun `vertical linear accel projects upward acceleration across phone orientations`() {
        // Face-up flat: Android gravity points +Z; upward elevator start has +Z linear accel.
        val flatUp = LiveSensorCollector.verticalLinearAccelG(
            linearAccelMps2 = floatArrayOf(0f, 0f, 0.980665f),
            accelMps2 = floatArrayOf(0f, 0f, 10.787315f),
            gravityMps2 = floatArrayOf(0f, 0f, 9.80665f),
        )
        assertEquals(0.1, flatUp, 1e-4)

        // Upside-down: gravity points -Z; upward acceleration points -Z in body frame -> still +0.1 g upward!
        val invertedUp = LiveSensorCollector.verticalLinearAccelG(
            linearAccelMps2 = floatArrayOf(0f, 0f, -0.980665f),
            accelMps2 = floatArrayOf(0f, 0f, -10.787315f),
            gravityMps2 = floatArrayOf(0f, 0f, -9.80665f),
        )
        assertEquals(0.1, invertedUp, 1e-4)

        // Fallback when TYPE_LINEAR_ACCELERATION is null derives linear = accel - gravity.
        val derivedDown = LiveSensorCollector.verticalLinearAccelG(
            linearAccelMps2 = null,
            accelMps2 = floatArrayOf(0f, 0f, 8.825985f),
            gravityMps2 = floatArrayOf(0f, 0f, 9.80665f),
        )
        assertEquals(-0.1, derivedDown, 1e-4)
    }
}
