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
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.min
import kotlin.math.sin
import kotlin.math.sqrt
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

    @Test
    fun `event timestamp mapper preserves hardware FIFO spacing and reanchors on NTP jump`() {
        var wallMs = 1_700_000_100_800L
        var elapsedNs = 100_800_000_000L // 100.8 s since boot
        val clock = EventTimestampMapper(
            nowWallMs = { wallMs },
            nowElapsedNanos = { elapsedNs },
        )
        clock.anchor()

        // 5 hardware-FIFO-batched samples delivered in the same wall millisecond, 200 ms apart in hardware time.
        val batchNs = listOf(
            100_000_000_000L,
            100_200_000_000L,
            100_400_000_000L,
            100_600_000_000L,
            100_800_000_000L,
        )
        var lastStreamMs: Long? = null
        val mapped = batchNs.map { ns ->
            val ts = clock.eventEpochMs(ns, lastStreamMs)
            lastStreamMs = ts
            ts
        }
        assertEquals(
            listOf(
                1_700_000_100_000L,
                1_700_000_100_200L,
                1_700_000_100_400L,
                1_700_000_100_600L,
                1_700_000_100_800L,
            ),
            mapped,
        )

        // Minor backward HAL glitch within same stream is clamped monotonically.
        val clamped = clock.eventEpochMs(100_750_000_000L, lastStreamMs)
        assertEquals(1_700_000_100_800L, clamped)

        // Wall-clock NTP jump (+10 s) re-anchors cleanly.
        wallMs += 10_000L
        val reanchored = clock.eventEpochMs(100_900_000_000L, lastStreamMs)
        assertEquals(1_700_000_110_900L, reanchored)
    }

    @Test
    fun `event timestamp mapper detects CLOCK_MONOTONIC deep sleep skew and Unix epoch nanos`() {
        // 1) OEM HAL stamping CLOCK_MONOTONIC (System.nanoTime) 3 hours behind elapsedRealtimeNanos after deep sleep.
        val wallMs = 1_700_000_100_800L
        val elapsedNs = (10_800_000L + 100_800L) * 1_000_000L // 3 h + 100.8 s
        val monoNs = 100_800L * 1_000_000L // 100.8 s (deep sleep paused CLOCK_MONOTONIC)
        val monoClock = EventTimestampMapper(
            nowWallMs = { wallMs },
            nowElapsedNanos = { elapsedNs },
            nowMonoNanos = { monoNs },
        )
        monoClock.anchor()
        val monoBatch = listOf(100_000L, 100_200L, 100_400L, 100_600L, 100_800L).map { it * 1_000_000L }
        var lastMonoMs: Long? = null
        val monoMapped = monoBatch.map { ns ->
            val ts = monoClock.eventEpochMs(ns, lastMonoMs)
            lastMonoMs = ts
            ts
        }
        assertEquals(
            listOf(
                1_700_000_100_000L,
                1_700_000_100_200L,
                1_700_000_100_400L,
                1_700_000_100_600L,
                1_700_000_100_800L,
            ),
            monoMapped,
        )

        // 2) OEM HAL stamping Unix epoch nanoseconds (~1.7e18).
        val unixClock = EventTimestampMapper(
            nowWallMs = { wallMs },
            nowElapsedNanos = { elapsedNs },
            nowMonoNanos = { monoNs },
        )
        unixClock.anchor()
        val unixBatch = listOf(
            1_700_000_100_000L * 1_000_000L,
            1_700_000_100_250L * 1_000_000L,
            1_700_000_100_500L * 1_000_000L,
        )
        var lastUnixMs: Long? = null
        val unixMapped = unixBatch.map { ns ->
            val ts = unixClock.eventEpochMs(ns, lastUnixMs)
            lastUnixMs = ts
            ts
        }
        assertEquals(
            listOf(1_700_000_100_000L, 1_700_000_100_250L, 1_700_000_100_500L),
            unixMapped,
        )

        // 3) Arbitrary unknown sensor-hub counter anchors cleanly and preserves relative hardware spacing.
        val customClock = EventTimestampMapper(
            nowWallMs = { wallMs },
            nowElapsedNanos = { elapsedNs },
            nowMonoNanos = { monoNs },
        )
        customClock.anchor()
        val c0 = customClock.eventEpochMs(42_000_000L * 1_000_000L, null)
        val c1 = customClock.eventEpochMs(42_000_200L * 1_000_000L, c0)
        assertEquals(wallMs, c0)
        assertEquals(wallMs + 200L, c1)
    }

    @Test
    fun `accel peak step detector decays adaptive threshold after idle so gentle walking resumes`() {
        val detector = AccelPeakStepDetector()
        var briskSteps = 0
        // 1) Brisk walking / stairs at 4.5 m/s^2 for 12 s drives adaptiveThreshold up toward 2.0 m/s^2.
        for (k in 0..600) {
            val tMs = k * 20L
            val a = 4.5 * sin(2.0 * PI * 2.0 * (tMs / 1000.0))
            if (detector.onSample(tMs, a) != null) briskSteps++
        }
        assertTrue("Expected brisk steps, got $briskSteps", briskSteps >= 18)
        assertTrue(
            "Brisk walking should elevate adaptiveThreshold > 1.7, got ${detector.adaptiveThreshold}",
            detector.adaptiveThreshold > 1.7,
        )

        // 2) Brief 3.5 s pause at rest (0 m/s^2) decays threshold back toward 1.2 m/s^2.
        for (k in 601..775) {
            detector.onSample(k * 20L, 0.0)
        }
        assertTrue(
            "Idle decay must relax adaptiveThreshold below 1.4, got ${detector.adaptiveThreshold}",
            detector.adaptiveThreshold < 1.4,
        )

        // 3) Gentle walking at 1.5 m/s^2 immediately resumes step detection!
        var gentleSteps = 0
        for (k in 776..976) {
            val tMs = k * 20L
            val a = 1.5 * sin(2.0 * PI * 1.6 * ((tMs - 776 * 20L) / 1000.0))
            if (detector.onSample(tMs, a) != null) gentleSteps++
        }
        assertTrue("Gentle walking after pause must detect steps, got $gentleSteps", gentleSteps >= 5)
    }

    @Test
    fun `accel peak step detector computes Weinberg stride and rejects bounces and slow ramps`() {
        val detector = AccelPeakStepDetector()
        val steps = mutableListOf<AccelPeakStepDetector.DetectedStep>()

        // 50 Hz walking waveform at 1.8 Hz (~556 ms/step) with 2.2 m/s^2 amplitude over 4 seconds (~7 cycles).
        for (k in 0..200) {
            val tMs = k * 20L
            val a = 2.2 * sin(2.0 * PI * 1.8 * (tMs / 1000.0))
            detector.onSample(tMs, a)?.let { steps.add(it) }
        }
        assertTrue("Expected 6..8 walking steps in 4 s at 1.8 Hz, got ${steps.size}", steps.size in 6..8)
        for (s in steps) {
            assertEquals(0.695, s.stepLengthM, 0.04)
        }
        for (i in 1 until steps.size) {
            assertTrue(
                "Step interval must respect 280 ms refractory: ${steps[i].timestampMs - steps[i - 1].timestampMs}",
                steps[i].timestampMs - steps[i - 1].timestampMs >= AccelPeakStepDetector.MIN_STEP_INTERVAL_MS,
            )
        }

        // Vigorous walking produces longer Weinberg stride than gentle walking, clamped to [0.35, 1.20].
        val gentle = AccelPeakStepDetector.weinbergStrideM(1.3, -0.8)
        val brisk = AccelPeakStepDetector.weinbergStrideM(4.5, -3.5)
        assertTrue("Brisk stride ($brisk) should exceed gentle stride ($gentle)", brisk > gentle)
        assertEquals(AccelPeakStepDetector.MAX_STRIDE_M, AccelPeakStepDetector.weinbergStrideM(60.0, -60.0), 1e-6)
        assertEquals(AccelPeakStepDetector.MIN_STRIDE_M, AccelPeakStepDetector.weinbergStrideM(0.0, 0.0), 1e-6)

        // Rapid double-bounce (< 280 ms between steps) is rejected.
        val bounceDetector = AccelPeakStepDetector()
        val bounceSteps = mutableListOf<AccelPeakStepDetector.DetectedStep>()
        val doubleBounce = listOf(
            0L to 0.0,
            40L to 2.5,
            80L to -2.0,
            120L to 0.0, // Step 1 confirmed at 120 ms
            160L to 2.5,
            200L to -2.0,
            240L to 0.0, // Only 120 ms later -> rejected by 280 ms refractory!
            500L to 2.5,
            560L to -2.0,
            600L to 0.0, // 480 ms after step 1 -> accepted!
        )
        for ((t, a) in doubleBounce) {
            bounceDetector.onSample(t, a)?.let { bounceSteps.add(it) }
        }
        assertEquals(2, bounceSteps.size)

        // Slow elevator acceleration (+0.8 m/s^2) or peak-to-valley > 750 ms triggers zero false steps.
        val rampDetector = AccelPeakStepDetector()
        for (k in 0..100) {
            assertNull(rampDetector.onSample(k * 20L, 0.8))
        }
        assertNull(rampDetector.onSample(3_000L, 2.0))
        assertNull(rampDetector.onSample(3_100L, 1.5))
        assertNull(rampDetector.onSample(4_000L, -1.5)) // 1000 ms > 750 ms window
        assertNull(rampDetector.onSample(4_050L, 0.0))
    }

    @Test
    fun `step source coordinator avoids double counting with TYPE_STEP_DETECTOR and preserves fallback`() {
        // Without TYPE_LINEAR_ACCELERATION, hardware TYPE_STEP_DETECTOR emits 0.7 m fallback steps.
        val fallbackCoord = StepSourceCoordinator()
        val fbStep = fallbackCoord.onHardwareStepDetector(1_000L)
        assertNotNull(fbStep)
        assertEquals(0.7, fbStep!!.stepLengthM, 1e-6)
        assertFalse(fallbackCoord.linearAccelActive)

        // Once TYPE_LINEAR_ACCELERATION samples arrive, hardware TYPE_STEP_DETECTOR is suppressed (zero double-count).
        val activeCoord = StepSourceCoordinator()
        var emittedFromLinear = 0
        var emittedFromHardware = 0
        for (k in 0..150) {
            val tMs = k * 20L
            val a = 2.2 * sin(2.0 * PI * 1.8 * (tMs / 1000.0))
            if (activeCoord.onLinearAccelSample(tMs, a) != null) {
                emittedFromLinear++
            }
            if (tMs % 560L == 0L && activeCoord.onHardwareStepDetector(tMs) != null) {
                emittedFromHardware++
            }
        }
        assertTrue(activeCoord.linearAccelActive)
        assertTrue("Linear accel should detect steps, got $emittedFromLinear", emittedFromLinear in 4..6)
        assertEquals("Hardware TYPE_STEP_DETECTOR must be suppressed once linear accel is active", 0, emittedFromHardware)
    }

    @Test
    fun `zaru bias tracker learns 3 axis bias across orientations cancels game azimuth drift and guards gaps`() {
        // Verify all 4 carry orientations (Android TYPE_GRAVITY points UP, u_up = +g_hat, azimuth is CW about -Z):
        // 1) Flat face-up: g = (0, 0, +9.81), b = (0, 0, +0.01) -> +0.01 rad/s CCW -> raw azimuth decreases.
        // 2) Upright portrait: g = (0, +9.81, 0), b = (0, +0.01, +0.008) -> +0.01 rad/s CCW (bz ignored).
        // 3) Tilted handheld (45 deg): g = (0, +9.81*s, +9.81*s), b = (0, +0.01, +0.01) -> +0.01414 rad/s CCW.
        // 4) Flat face-down: g = (0, 0, -9.81), b = (0, 0, +0.01) -> -0.01 rad/s CCW -> raw azimuth increases.
        data class Case(
            val name: String,
            val grav: Triple<Double, Double, Double>,
            val bias: Triple<Double, Double, Double>,
            val expectedWorldCcwDriftRadS: Double,
        )
        val g = 9.81
        val s = sqrt(0.5)
        val cases = listOf(
            Case("flat face-up", Triple(0.0, 0.0, g), Triple(0.0, 0.0, 0.01), 0.01),
            Case("upright portrait", Triple(0.0, g, 0.0), Triple(0.0, 0.01, 0.008), 0.01),
            Case("tilted handheld", Triple(0.0, g * s, g * s), Triple(0.0, 0.01, 0.01), 0.02 * s),
            Case("flat face-down", Triple(0.0, 0.0, -g), Triple(0.0, 0.0, 0.01), -0.01),
        )

        for (c in cases) {
            val tracker = ZaruBiasTracker()
            var rawAzimuthRad = 0.0
            for (k in 0..300) {
                val tMs = k * 20L
                if (k > 0) {
                    rawAzimuthRad -= c.expectedWorldCcwDriftRadS * 0.02
                }
                tracker.update(
                    timestampMs = tMs,
                    gx = c.bias.first,
                    gy = c.bias.second,
                    gz = c.bias.third,
                    gravX = c.grav.first,
                    gravY = c.grav.second,
                    gravZ = c.grav.third,
                )
                if (tMs < 1_500L) {
                    assertEquals("${c.name}: ZARU must wait >= 1.5 s", 0.0, tracker.biasXRadS, 1e-9)
                    assertEquals("${c.name}: ZARU must wait >= 1.5 s", 0.0, tracker.biasYRadS, 1e-9)
                    assertEquals("${c.name}: ZARU must wait >= 1.5 s", 0.0, tracker.biasZRadS, 1e-9)
                }
            }
            assertEquals(c.name, c.bias.first, tracker.biasXRadS, 0.001)
            assertEquals(c.name, c.bias.second, tracker.biasYRadS, 0.001)
            assertEquals(c.name, c.bias.third, tracker.biasZRadS, 0.001)

            // Continue stationary for 10 more seconds: corrected game azimuth stays stable while raw drifts > 5 deg.
            val correctedBefore = LiveSensorCollector.correctGameAzimuthDeg(rawAzimuthRad.toFloat(), tracker.cumulativeDriftRad)
            val rawBefore = LiveSensorCollector.clockwiseDegFromAzimuthRad(rawAzimuthRad.toFloat())
            for (k in 301..800) {
                val tMs = k * 20L
                rawAzimuthRad -= c.expectedWorldCcwDriftRadS * 0.02
                tracker.update(
                    timestampMs = tMs,
                    gx = c.bias.first,
                    gy = c.bias.second,
                    gz = c.bias.third,
                    gravX = c.grav.first,
                    gravY = c.grav.second,
                    gravZ = c.grav.third,
                )
            }
            val correctedAfter = LiveSensorCollector.correctGameAzimuthDeg(rawAzimuthRad.toFloat(), tracker.cumulativeDriftRad)
            val rawAfter = LiveSensorCollector.clockwiseDegFromAzimuthRad(rawAzimuthRad.toFloat())
            val correctedDrift = abs(correctedAfter - correctedBefore).let { min(it, 360.0 - it) }
            val rawDrift = abs(rawAfter - rawBefore).let { min(it, 360.0 - it) }
            assertTrue("${c.name}: uncorrected azimuth must drift > 5 deg, got $rawDrift", rawDrift > 5.0)
            assertTrue("${c.name}: ZARU-corrected azimuth must cancel drift (< 0.3 deg), got $correctedDrift", correctedDrift < 0.3)
        }

        // Walking suppresses ZARU bias updates even when ||omega|| < 0.03 rad/s.
        val walkTracker = ZaruBiasTracker()
        for (k in 0..300) {
            walkTracker.update(k * 20L, 0.0, 0.0, 0.01, 0.0, 0.0, g)
        }
        val biasBeforeWalk = walkTracker.biasZRadS
        walkTracker.noteStep(300L * 20L)
        for (k in 301..500) {
            val tMs = k * 20L
            if (tMs % 500L == 0L) {
                walkTracker.noteStep(tMs)
            }
            walkTracker.update(tMs, 0.0, 0.0, -0.02, 0.0, 0.0, g)
        }
        assertEquals(biasBeforeWalk, walkTracker.biasZRadS, 1e-9)

        // A 1.6 s delivery stall (> 250 ms sample gap) must NOT fake a stationary window.
        val gapTracker = ZaruBiasTracker()
        gapTracker.update(1_000L, 0.0, 0.0, 0.015, 0.0, 0.0, g)
        gapTracker.update(2_600L, 0.0, 0.0, 0.015, 0.0, 0.0, g)
        assertEquals(0.0, gapTracker.biasZRadS, 1e-9)

        // Zero gravity skips update safely.
        val zeroGravTracker = ZaruBiasTracker()
        for (k in 0..200) {
            zeroGravTracker.update(k * 20L, 0.0, 0.0, 0.01, 0.0, 0.0, 0.0)
        }
        assertEquals(0.0, zeroGravTracker.biasZRadS, 1e-9)
        assertEquals(0.0, zeroGravTracker.cumulativeDriftRad, 1e-9)

        // Clamps learned bias to +/-0.02 rad/s per axis.
        val clampTracker = ZaruBiasTracker()
        for (k in 0..500) {
            clampTracker.update(k * 20L, 0.0, 0.0, 0.025, 0.0, 0.0, g)
        }
        assertTrue(clampTracker.biasZRadS <= ZaruBiasTracker.MAX_BIAS_RAD_S + 1e-9)
    }

    @Test
    fun `validBearingDeg and radioEntry forward valid gnss heading_deg and filter poor bearings`() {
        // Good bearing accuracy (<= 45 deg) accepted even at 0 speed.
        assertEquals(
            135.0,
            LiveSensorCollector.validBearingDeg(
                hasBearing = true,
                bearing = 135f,
                bearingAccuracyDeg = 18f,
                speedMps = 0f,
            )!!,
            0.001,
        )
        // Poor bearing accuracy (> 45 deg) rejected.
        assertNull(
            LiveSensorCollector.validBearingDeg(
                hasBearing = true,
                bearing = 135f,
                bearingAccuracyDeg = 60f,
                speedMps = 1.5f,
            ),
        )
        // Missing bearing accuracy falls back to walking speed >= 0.5 m/s.
        assertEquals(
            270.0,
            LiveSensorCollector.validBearingDeg(
                hasBearing = true,
                bearing = 270f,
                bearingAccuracyDeg = null,
                speedMps = 1.2f,
            )!!,
            0.001,
        )
        assertNull(
            LiveSensorCollector.validBearingDeg(
                hasBearing = true,
                bearing = 270f,
                bearingAccuracyDeg = null,
                speedMps = 0.2f,
            ),
        )
        // Bearing 360.0f normalises cleanly to 0.0 (Android Location.getBearing() is (0.0, 360.0]).
        assertEquals(0.0, LiveSensorCollector.validBearingDeg(true, 360f, 10f, 1.0f)!!, 1e-6)
        // Out-of-range or missing bearing rejected.
        assertNull(LiveSensorCollector.validBearingDeg(false, 90f, 10f, 1.0f))
        assertNull(LiveSensorCollector.validBearingDeg(true, 361f, 10f, 1.0f))
        assertNull(LiveSensorCollector.validBearingDeg(true, -1f, 10f, 1.0f))
        assertNull(LiveSensorCollector.validBearingDeg(true, Float.NaN, 10f, 1.0f))

        // radioEntry populates heading_deg when valid and omits it when invalid.
        val withHeading = LiveSensorCollector.radioEntry(
            timestampMs = 5_000L,
            lon = 139.7,
            lat = 35.6,
            accuracyM = 8f,
            hasBearing = true,
            bearing = 88.5f,
            bearingAccuracyDeg = 12f,
            speedMps = 1.1f,
        )
        assertNotNull(withHeading)
        assertEquals("gnss_outdoor", withHeading!!["source"]!!.jsonPrimitive.content)
        assertEquals(88.5, withHeading["heading_deg"]!!.jsonPrimitive.double, 0.001)

        val withoutHeading = LiveSensorCollector.radioEntry(
            timestampMs = 5_500L,
            lon = 139.7,
            lat = 35.6,
            accuracyM = 8f,
            hasBearing = false,
            bearing = 0f,
            bearingAccuracyDeg = null,
            speedMps = 0f,
        )
        assertNotNull(withoutHeading)
        assertNull(withoutHeading!!["heading_deg"])

        // Poor horizontal accuracy (> 30 m) still rejected.
        assertNull(
            LiveSensorCollector.radioEntry(
                timestampMs = 6_000L,
                lon = 139.7,
                lat = 35.6,
                accuracyM = 40f,
                hasBearing = true,
                bearing = 90f,
                bearingAccuracyDeg = 10f,
                speedMps = 1.0f,
            ),
        )
    }

    @Test
    fun `elevator impulse detector triggers on smooth pulse and rejects walking footsteps`() {
        // 1) Smooth 0.6 m/s^2 x 0.8 s elevator start pulse at 50 Hz triggers exactly once.
        val detector = ElevatorImpulseDetector()
        var triggers = 0
        for (k in 0..50) {
            val ts = k * 20L
            val accel = if (ts <= 800L) 0.6 else 0.0
            if (detector.update(ts, accel)) triggers++
        }
        assertEquals("Smooth 0.6 m/s^2 x 0.8 s elevator pulse must trigger once", 1, triggers)

        // Cooldown suppresses re-triggering within 1 500 ms, then allows deceleration stop pulse.
        var stopTriggers = 0
        for (k in 51..250) {
            val ts = k * 20L
            val accel = if (ts in 3_000L..3_800L) -0.6 else 0.0
            if (detector.update(ts, accel)) stopTriggers++
        }
        assertEquals("Deceleration stop pulse after cooldown must trigger once", 1, stopTriggers)

        // 2) Rhythmic 2 Hz walking footsteps (+/-3 m/s^2, 150 ms peaks) MUST NOT trigger.
        val walkNoStep = ElevatorImpulseDetector()
        val walkWithStep = ElevatorImpulseDetector()
        var falseNoStep = 0
        var falseWithStep = 0
        for (k in 0..300) {
            val ts = k * 20L
            val phaseMs = ts % 500L
            val accel = when {
                phaseMs < 150L -> 3.0
                phaseMs < 300L -> -3.0
                else -> 0.0
            }
            if (phaseMs == 0L) walkWithStep.noteStep(ts)
            if (walkNoStep.update(ts, accel)) falseNoStep++
            if (walkWithStep.update(ts, accel)) falseWithStep++
        }
        assertEquals("Rhythmic 2 Hz +/-3 m/s^2 walking peaks must not trigger", 0, falseNoStep)
        assertEquals("Stepping must suppress elevator impulse detection", 0, falseWithStep)

        // 3) Active stepping suppresses even sustained smooth vertical acceleration within 1 000 ms.
        val steppingDetector = ElevatorImpulseDetector()
        steppingDetector.noteStep(500L)
        var suppressed = 0
        for (k in 0..60) {
            val ts = 500L + k * 20L
            if (ts % 500L == 0L) steppingDetector.noteStep(ts)
            if (steppingDetector.update(ts, 0.7)) suppressed++
        }
        assertEquals("Recent walking steps within 1 000 ms must suppress impulse", 0, suppressed)

        // 4) Pending impulse TTL expires after 5 000 ms.
        assertFalse(ElevatorImpulseDetector.isPendingExpired(10_000L, 14_500L))
        assertTrue(ElevatorImpulseDetector.isPendingExpired(10_000L, 15_500L))
    }
}
