package dev.kanizu.nav.sensors

import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.state.FakeMap
import dev.kanizu.nav.state.FakeSession
import dev.kanizu.nav.state.GuidancePrefsStore
import dev.kanizu.nav.state.PACKAGE_INFO_JSON
import dev.kanizu.nav.state.POIS_JSON
import dev.kanizu.nav.state.StationController
import dev.kanizu.nav.state.pinByHand
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.double
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class FieldTraceRecorderTest {
    @get:Rule
    val tempFolder = TemporaryFolder()

    @Test
    fun `records header, raw_location, raw_sensors, engine_snapshot, marks, and footer as valid JSONL`() {
        val dir = tempFolder.newFolder("traces")
        var wallMs = 1_700_000_000_000L
        var monoMs = 50_000L
        val recorder = FieldTraceRecorder(
            tracesDir = dir,
            unixMs = { wallMs },
            monotonicMs = { monoMs },
            appVersion = "0.1.0-test",
            osVersion = "Android 15 (API 35)",
            deviceModel = "Synthetic Phone",
        )

        // Writes while inactive are ignored and create no files.
        recorder.recordLocation(RawLocationSample(lat = 35.0, lon = 139.0, horizontalAccuracyM = 5.0))
        recorder.recordSensors(RawSensorsSample(headingDeg = 90.0))
        recorder.recordEngineSnapshot(EngineSnapshotSample(phase = "explore"), force = true)
        assertNull(recorder.recordMark())
        assertEquals(0, dir.listFiles().orEmpty().size)

        val startedMono = recorder.start(
            stationId = "synthetic-station",
            packageGeneration = 7,
            liveSensorsActive = true,
        )
        assertEquals(50_000L, startedMono)
        assertTrue(recorder.isRecording)

        monoMs += 120L
        wallMs += 120L
        recorder.recordLocation(
            RawLocationSample(
                lat = 35.6812,
                lon = 139.7671,
                horizontalAccuracyM = 6.5,
                altitudeM = 12.3,
                verticalAccuracyM = 4.0,
                speedMps = 1.2,
                courseDeg = 180.0,
                provider = "gps",
            ),
        )

        monoMs += 250L
        wallMs += 250L
        recorder.recordSensors(
            RawSensorsSample(
                headingDeg = 142.5,
                headingAccuracyDeg = 10.0,
                magFieldUt = 47.2,
                magAccuracy = 3,
                baroKpa = 101.25,
                accelG = listOf(0.01, -0.02, 1.0),
                gyroRadS = listOf(0.0, 0.05, -0.01),
                stepsBatch = JsonArray(
                    listOf(
                        buildJsonObject {
                            put("timestamp_ms", wallMs)
                            put("step_length_m", 0.7)
                            put("heading_deg", 142.5)
                        },
                    ),
                ),
            ),
        )

        monoMs += 100L
        wallMs += 100L
        recorder.recordEngineSnapshot(
            EngineSnapshotSample(
                phase = "navigating",
                floorId = "level-1f",
                xM = 12.4,
                yM = -8.2,
                headingDeg = 140.0,
                confidence = 0.92,
                uncertaintyM = 2.4,
                stale = false,
                activeStepIdx = 2,
                remainingM = 48.5,
                routeProfile = "fastest",
            ),
            force = false,
        )
        // Within 250 ms throttle window: non-forced snapshot is skipped.
        monoMs += 100L
        wallMs += 100L
        recorder.recordEngineSnapshot(EngineSnapshotSample(phase = "navigating"), force = false)

        // Two manual checkpoints.
        monoMs += 300L
        wallMs += 300L
        assertEquals(1, recorder.recordMark(floorId = "level-1f", xM = 13.0, yM = -7.5))
        monoMs += 400L
        wallMs += 400L
        assertEquals(2, recorder.recordMark(label = "escalator_top", floorId = "level-2f", xM = 20.0, yM = 1.0))
        assertEquals(2, recorder.markCount)

        monoMs += 200L
        wallMs += 200L
        val file = recorder.stop()
        assertNotNull(file)
        assertFalse(recorder.isRecording)
        assertTrue(file!!.exists())
        assertTrue("filename should match trace-synthetic-station-*.jsonl: ${file.name}", file.name.startsWith("trace-synthetic-station-"))
        assertTrue(file.name.endsWith(".jsonl"))

        // Idempotent double-stop returns null and writes nothing further.
        assertNull(recorder.stop())
        recorder.recordMark()

        val lines = file.readLines()
        // header + raw_location + raw_sensors + engine_snapshot + mark1 + mark2 + footer = 7
        assertEquals(7, lines.size)

        val parsed = lines.map { Json.parseToJsonElement(it).jsonObject }
        val header = parsed[0]
        assertEquals("header", header["type"]!!.jsonPrimitive.content)
        assertEquals(FieldTraceRecorder.SCHEMA, header["schema"]!!.jsonPrimitive.content)
        assertEquals("synthetic-station", header["station_id"]!!.jsonPrimitive.content)
        assertEquals(7, header["package_generation"]!!.jsonPrimitive.int)
        assertEquals("android", header["platform"]!!.jsonPrimitive.content)
        assertEquals(true, header["live_sensors_active"]!!.jsonPrimitive.boolean)
        assertEquals(50_000L, header["started_monotonic_ms"]!!.jsonPrimitive.long)

        var prevElapsed = -1L
        for (idx in 1 until parsed.size) {
            val elapsed = parsed[idx]["elapsed_ms"]!!.jsonPrimitive.long
            assertTrue("elapsed_ms must be >= 0 at line $idx", elapsed >= 0L)
            assertTrue("elapsed_ms must be monotonic at line $idx", elapsed >= prevElapsed)
            prevElapsed = elapsed
        }

        val loc = parsed[1]
        assertEquals("raw_location", loc["type"]!!.jsonPrimitive.content)
        assertEquals(35.6812, loc["lat"]!!.jsonPrimitive.double, 1e-6)
        assertEquals("gps", loc["provider"]!!.jsonPrimitive.content)

        val sensors = parsed[2]
        assertEquals("raw_sensors", sensors["type"]!!.jsonPrimitive.content)
        assertEquals(101.25, sensors["baro_kpa"]!!.jsonPrimitive.double, 1e-4)
        assertEquals(3, sensors["accel_g"]!!.jsonArray.size)
        assertEquals(1, sensors["steps_batch"]!!.jsonArray.size)

        val snap = parsed[3]
        assertEquals("engine_snapshot", snap["type"]!!.jsonPrimitive.content)
        assertEquals("navigating", snap["phase"]!!.jsonPrimitive.content)
        assertEquals("level-1f", snap["floor_id"]!!.jsonPrimitive.content)
        assertEquals(2, snap["active_step_idx"]!!.jsonPrimitive.int)
        assertEquals("fastest", snap["route_profile"]!!.jsonPrimitive.content)

        val mark1 = parsed[4]
        assertEquals("mark", mark1["type"]!!.jsonPrimitive.content)
        assertEquals(1, mark1["seq"]!!.jsonPrimitive.int)
        assertEquals("mark_1", mark1["label"]!!.jsonPrimitive.content)

        val mark2 = parsed[5]
        assertEquals("mark", mark2["type"]!!.jsonPrimitive.content)
        assertEquals(2, mark2["seq"]!!.jsonPrimitive.int)
        assertEquals("escalator_top", mark2["label"]!!.jsonPrimitive.content)

        val footer = parsed[6]
        assertEquals("footer", footer["type"]!!.jsonPrimitive.content)
        assertEquals(5, footer["event_count"]!!.jsonPrimitive.int)
        assertEquals(2, footer["mark_count"]!!.jsonPrimitive.int)
    }

    @Test
    fun `sanitizes station ids and formats REC clock cleanly`() {
        assertEquals("synthetic-station_1.0", FieldTraceRecorder.sanitizeStationId("synthetic-station_1.0"))
        assertEquals("bad_path_id", FieldTraceRecorder.sanitizeStationId("../bad/path:id!"))
        assertEquals("station", FieldTraceRecorder.sanitizeStationId("...///   "))

        assertEquals("REC 00:00.0", FieldTraceRecorder.formatRecClock(0L))
        assertEquals("REC 00:00.0", FieldTraceRecorder.formatRecClock(-500L))
        assertEquals("REC 01:05.7", FieldTraceRecorder.formatRecClock(65_740L))
        assertEquals("REC 12:34.9", FieldTraceRecorder.formatRecClock(754_999L))
    }

    @Test
    fun `version tap unlocker requires 5 taps within 3 seconds`() {
        val unlocker = VersionTapUnlocker()
        assertFalse(unlocker.registerTap(1_000L))
        assertFalse(unlocker.registerTap(1_500L))
        assertFalse(unlocker.registerTap(2_000L))
        assertFalse(unlocker.registerTap(2_500L))
        assertTrue(unlocker.registerTap(3_000L))

        // Spread out over > 3 seconds must not unlock.
        assertFalse(unlocker.registerTap(10_000L))
        assertFalse(unlocker.registerTap(11_000L))
        assertFalse(unlocker.registerTap(12_000L))
        assertFalse(unlocker.registerTap(13_500L))
        assertFalse(unlocker.registerTap(15_000L))
    }

    @Test
    fun `controller manages 5-tap unlock, recording without live sensors, and clean stop on station switch`() {
        val dir = tempFolder.newFolder("ctrl-traces")
        var monoMs = 1_000L
        val recorder = FieldTraceRecorder(
            tracesDir = dir,
            unixMs = { 1_700_000_000_000L + monoMs },
            monotonicMs = { monoMs },
        )
        var attachedSink: FieldTraceRawSink? = null
        val sensors = object : SensorCollecting {
            override var isActive: Boolean = false
            override fun start() { isActive = true }
            override fun stop() { isActive = false }
            override fun setTraceSink(sink: FieldTraceRawSink?) { attachedSink = sink }
        }
        val prefs = object : GuidancePrefsStore {
            var unlocked = false
            override fun getFieldToolsUnlocked() = unlocked
            override fun setFieldToolsUnlocked(unlocked: Boolean) { this.unlocked = unlocked }
        }

        val info = KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON)
        val pois = KnzJson.decodeFromString<List<Poi>>(POIS_JSON)
        val controller = StationController(
            session = FakeSession(),
            prefs = prefs,
            sensorCollector = sensors,
            fieldTraceRecorder = recorder,
        ).also {
            it.map = FakeMap()
            it.load(info, pois, Lang.En)
        }

        // Default state: unlocked = false, recording = false.
        assertFalse(controller.state.value.fieldToolsUnlocked)
        assertFalse(controller.state.value.fieldTraceRecording)

        // 5 taps within 3 seconds unlocks and persists.
        for (i in 0 until 4) {
            assertFalse(controller.onAppVersionTap(nowMs = 10_000L + i * 200L))
        }
        assertTrue(controller.onAppVersionTap(nowMs = 10_800L))
        assertTrue(controller.state.value.fieldToolsUnlocked)
        assertTrue(prefs.unlocked)

        // Start recording with liveSensorsEnabled == false: must not start sensors, must record snapshot + mark.
        controller.setFieldTraceRecording(true)
        assertTrue(controller.state.value.fieldTraceRecording)
        assertFalse(sensors.isActive)
        assertNotNull(attachedSink)

        monoMs += 500L
        assertEquals(1, controller.recordFieldTraceMark())
        assertEquals(1, controller.state.value.fieldTraceMarkCount)

        // Switching station stops & flushes trace cleanly without losing lines, preserving lastFieldTracePath.
        monoMs += 200L
        controller.load(info, pois, Lang.En)
        assertFalse(controller.state.value.fieldTraceRecording)
        assertNull(attachedSink)
        assertTrue(controller.state.value.fieldToolsUnlocked)
        val savedPath = controller.state.value.lastFieldTracePath
        assertNotNull(savedPath)
        val lines = java.io.File(savedPath!!).readLines()
        assertTrue("expected header + snapshots + mark + footer", lines.size >= 4)
        val header = Json.parseToJsonElement(lines.first()).jsonObject
        assertEquals(false, header["live_sensors_active"]!!.jsonPrimitive.boolean)
        val footer = Json.parseToJsonElement(lines.last()).jsonObject
        assertEquals(1, footer["mark_count"]!!.jsonPrimitive.int)

        // Stopping manually triggers one-shot share path.
        monoMs += 1_000L
        controller.setFieldTraceRecording(true)
        monoMs += 300L
        val finished = controller.setFieldTraceRecording(false)
        assertNotNull(finished)
        assertEquals(finished!!.absolutePath, controller.state.value.pendingFieldTraceSharePath)
        controller.consumeFieldTraceShare()
        assertNull(controller.state.value.pendingFieldTraceSharePath)
    }

    @Test
    fun `station switch syncs lastFieldTracePath onto pre-built replacement controller`() {
        val dir = tempFolder.newFolder("switch-traces")
        var monoMs = 2_000L
        val recorder = FieldTraceRecorder(
            tracesDir = dir,
            unixMs = { 1_700_000_000_000L + monoMs },
            monotonicMs = { monoMs },
        )
        val info = KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON)
        val pois = KnzJson.decodeFromString<List<Poi>>(POIS_JSON)

        val first = StationController(
            session = FakeSession(),
            fieldTraceRecorder = recorder,
        ).also {
            it.map = FakeMap()
            it.load(info, pois, Lang.En)
        }
        first.setFieldTraceRecording(true)
        assertTrue(first.state.value.fieldTraceRecording)
        assertNull(recorder.lastFinishedPath)

        // Replacement controller is built in background BEFORE first.shutdownSensors() flushes the trace.
        val next = StationController(
            session = FakeSession(),
            fieldTraceRecorder = recorder,
        ).also {
            it.map = FakeMap()
            it.load(info, pois, Lang.En)
        }
        assertNull(next.state.value.lastFieldTracePath)

        // Mirrors StationViewModel.install(): shutdown old controller, then sync lastFieldTracePath on next.
        monoMs += 500L
        first.shutdownSensors()
        assertFalse(first.state.value.fieldTraceRecording)
        assertNotNull(recorder.lastFinishedPath)
        next.syncLastFieldTracePath()
        assertEquals(recorder.lastFinishedPath, next.state.value.lastFieldTracePath)
    }

    @Test
    fun `recordSensors skips invalid non-finite or malformed accel and gyro vectors`() {
        val dir = tempFolder.newFolder("invalid-vec-traces")
        val recorder = FieldTraceRecorder(
            tracesDir = dir,
            unixMs = { 1_700_000_000_000L },
            monotonicMs = { 1_000L },
        )
        recorder.start("synthetic-station", 1, liveSensorsActive = true)
        recorder.recordSensors(RawSensorsSample(accelG = listOf(Double.NaN, 0.0, 1.0)))
        recorder.recordSensors(RawSensorsSample(gyroRadS = listOf(0.1, 0.2)))
        val file = recorder.stop()!!
        val lines = file.readLines()
        // Only header + footer; invalid samples must not emit empty raw_sensors lines.
        assertEquals(2, lines.size)
        val footer = Json.parseToJsonElement(lines.last()).jsonObject
        assertEquals(0, footer["event_count"]!!.jsonPrimitive.int)
    }

    @Test
    fun `records v2 schema fields including batches, imu_chunks, user_fix, gt marks, and expanded engine_snapshot`() {
        val dir = tempFolder.newFolder("v2-traces")
        var wallMs = 1_700_000_000_000L
        var monoMs = 5_000L
        val recorder = FieldTraceRecorder(
            tracesDir = dir,
            unixMs = { wallMs },
            monotonicMs = { monoMs },
        )
        assertEquals("knz-field-trace-v2", FieldTraceRecorder.SCHEMA)
        assertNotNull(recorder.start("synthetic-station", 3, liveSensorsActive = true))

        monoMs += 100L
        wallMs += 100L
        recorder.recordUserFix(
            kind = "pin",
            payload = buildJsonObject {
                put("at", buildJsonObject { put("poi_id", "poi-gate") })
                put("timestamp_ms", wallMs)
            },
        )

        monoMs += 250L
        wallMs += 250L
        recorder.recordSensors(
            RawSensorsSample(
                yawRelDeg = 135.5,
                gravityG = listOf(0.0, 0.0, 1.0),
                baroBatch = JsonArray(
                    listOf(
                        buildJsonObject {
                            put("timestamp_ms", wallMs - 50L)
                            put("pressure_hpa", 1012.4)
                        },
                    ),
                ),
                radioBatch = JsonArray(
                    listOf(
                        buildJsonObject {
                            put("timestamp_ms", wallMs - 20L)
                            put("lon", 139.7)
                            put("lat", 35.6)
                            put("accuracy_m", 8.0)
                            put("source", "gnss_outdoor")
                        },
                    ),
                ),
                imuChunks = listOf(
                    listOf(0.0, 0.01, -0.01, 1.0, 0.0, 0.0, 0.02, 0.01),
                    listOf(20.0, 0.02, 0.0, 1.05, 0.0, 0.0, 0.03, 0.05),
                    listOf(20.0, Double.NaN, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0), // skipped
                ),
            ),
        )

        monoMs += 100L
        wallMs += 100L
        recorder.recordEngineSnapshot(
            EngineSnapshotSample(
                phase = "explore",
                floorId = "level-1f",
                xM = 10.0,
                yM = 5.0,
                tier = "sensor",
                nodeId = 42,
                edgeId = 9,
                floorLocked = true,
                zoneAmbiguous = false,
                hypotheses = 16,
                verticalMode = "elevator",
                baroQuarantined = true,
                pistonSpikeRejected = true,
                spikesRejectedTotal = 3,
                baroAltitudeM = 4.2,
                baroFilteredHpa = 1012.35,
                radioVerdict = "accepted",
            ),
            force = true,
        )

        monoMs += 200L
        wallMs += 200L
        assertEquals(
            1,
            recorder.recordMark(
                label = "cp_1",
                floorId = "level-1f",
                xM = 10.2,
                yM = 5.1,
                gtLabel = "Gate North",
                gtNodeId = 42,
                gtFloorId = "level-1f",
                gtXM = 10.0,
                gtYM = 5.0,
            ),
        )

        val file = recorder.stop()!!
        val parsed = file.readLines().map { Json.parseToJsonElement(it).jsonObject }
        assertEquals(6, parsed.size)
        assertEquals("knz-field-trace-v2", parsed[0]["schema"]!!.jsonPrimitive.content)
        assertEquals("android_proper", parsed[0]["imu_accel_convention"]!!.jsonPrimitive.content)
        assertEquals("up_positive", parsed[0]["imu_lin_az_sign"]!!.jsonPrimitive.content)

        val fix = parsed[1]
        assertEquals("user_fix", fix["type"]!!.jsonPrimitive.content)
        assertEquals("pin", fix["kind"]!!.jsonPrimitive.content)
        assertEquals("poi-gate", fix["payload"]!!.jsonObject["at"]!!.jsonObject["poi_id"]!!.jsonPrimitive.content)

        val sensors = parsed[2]
        assertEquals("raw_sensors", sensors["type"]!!.jsonPrimitive.content)
        assertEquals(135.5, sensors["yaw_rel_deg"]!!.jsonPrimitive.double, 1e-4)
        assertEquals(3, sensors["gravity_g"]!!.jsonArray.size)
        assertNull("stale baro_kpa must not be emitted when null", sensors["baro_kpa"])
        assertEquals(1, sensors["baro_batch"]!!.jsonArray.size)
        assertEquals(1, sensors["radio_batch"]!!.jsonArray.size)
        assertEquals(2, sensors["imu_chunks"]!!.jsonArray.size)
        assertEquals(8, sensors["imu_chunks"]!!.jsonArray[0].jsonArray.size)

        val snap = parsed[3]
        assertEquals("sensor", snap["tier"]!!.jsonPrimitive.content)
        assertEquals(42, snap["node_id"]!!.jsonPrimitive.int)
        assertEquals(9, snap["edge_id"]!!.jsonPrimitive.int)
        assertEquals(true, snap["floor_locked"]!!.jsonPrimitive.boolean)
        assertEquals(false, snap["zone_ambiguous"]!!.jsonPrimitive.boolean)
        assertEquals(16, snap["hypotheses"]!!.jsonPrimitive.int)
        assertEquals("elevator", snap["vertical_mode"]!!.jsonPrimitive.content)
        assertEquals(true, snap["baro_quarantined"]!!.jsonPrimitive.boolean)
        assertEquals(true, snap["piston_spike_rejected"]!!.jsonPrimitive.boolean)
        assertEquals(3, snap["spikes_rejected_total"]!!.jsonPrimitive.int)
        assertEquals(4.2, snap["baro_altitude_m"]!!.jsonPrimitive.double, 1e-4)
        assertEquals(1012.35, snap["baro_filtered_hpa"]!!.jsonPrimitive.double, 1e-4)
        assertEquals("accepted", snap["radio_verdict"]!!.jsonPrimitive.content)

        val mark = parsed[4]
        assertEquals("level-1f", mark["floor_id"]!!.jsonPrimitive.content)
        assertEquals("level-1f", mark["est_floor_id"]!!.jsonPrimitive.content)
        assertEquals(10.2, mark["est_x_m"]!!.jsonPrimitive.double, 1e-4)
        assertEquals(5.1, mark["est_y_m"]!!.jsonPrimitive.double, 1e-4)
        assertEquals("Gate North", mark["gt_label"]!!.jsonPrimitive.content)
        assertEquals(42, mark["gt_node_id"]!!.jsonPrimitive.int)
        assertEquals("level-1f", mark["gt_floor_id"]!!.jsonPrimitive.content)
        assertEquals(10.0, mark["gt_x_m"]!!.jsonPrimitive.double, 1e-4)
        assertEquals(5.0, mark["gt_y_m"]!!.jsonPrimitive.double, 1e-4)
    }

    @Test
    fun `explore mode accepts live sensor batches while field trace is recording and records user_fix events`() {
        val dir = tempFolder.newFolder("explore-live-traces")
        var monoMs = 1_000L
        val recorder = FieldTraceRecorder(
            tracesDir = dir,
            unixMs = { 1_700_000_000_000L + monoMs },
            monotonicMs = { monoMs },
        )
        val sensors = object : SensorCollecting {
            override var isActive: Boolean = false
            override fun start() { isActive = true }
            override fun stop() { isActive = false }
        }
        val session = FakeSession()
        val info = KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON)
        val pois = KnzJson.decodeFromString<List<Poi>>(POIS_JSON)
        val map = FakeMap()
        val controller = StationController(
            session = session,
            sensorCollector = sensors,
            fieldTraceRecorder = recorder,
        ).also {
            it.map = map
            it.load(info, pois, Lang.En)
        }

        controller.setLiveSensorsEnabled(true)
        assertFalse("explore mode without recording should not accept live sensors", controller.shouldAcceptLiveSensors())

        controller.setFieldTraceRecording(true)
        assertTrue("explore mode while recording must accept live sensors", controller.shouldAcceptLiveSensors())
        assertTrue(sensors.isActive)

        // Dispatch a live sensor batch in Explore mode: must call position.sensors and update state.here.
        monoMs += 300L
        controller.onLiveSensorBatch(
            buildJsonObject {
                put(
                    "baro",
                    JsonArray(
                        listOf(
                            buildJsonObject {
                                put("timestamp_ms", 1_700_000_001_300L)
                                put("pressure_hpa", 1012.5)
                            },
                        ),
                    ),
                )
            },
        )
        assertTrue(session.calls.any { it.first == "position.sensors" })

        // Tier-0 user fixes in Explore mode must emit user_fix lines.
        monoMs += 300L
        controller.pinByHand(map)
        monoMs += 300L
        controller.confirmArrivedFloor("level-1f")
        monoMs += 300L
        controller.confirmZone(paid = true)
        monoMs += 300L
        controller.clearPosition()

        val file = controller.setFieldTraceRecording(false, triggerShareOnStop = false)!!
        val parsed = file.readLines().map { Json.parseToJsonElement(it).jsonObject }
        val fixKinds = parsed
            .filter { it["type"]?.jsonPrimitive?.content == "user_fix" }
            .map { it["kind"]!!.jsonPrimitive.content }
        assertTrue("expected pin user_fix, got $fixKinds", "pin" in fixKinds)
        assertTrue("expected confirm_floor user_fix, got $fixKinds", "confirm_floor" in fixKinds)
        assertTrue("expected confirm_zone user_fix, got $fixKinds", "confirm_zone" in fixKinds)
        assertTrue("expected clear user_fix, got $fixKinds", "clear" in fixKinds)
    }

    @Test
    fun `records additive thermal and memory telemetry in header and engine_snapshot`() {
        val dir = tempFolder.newFolder("traces-thermal")
        var wallMs = 1_700_000_010_000L
        var monoMs = 10_000L
        var currentTelemetry = SystemTelemetrySnapshot(
            thermalTier = 1,
            thermalHeadroom = 0.87f,
            lowPowerMode = false,
            availMemMb = 512,
        )
        val recorder = FieldTraceRecorder(
            tracesDir = dir,
            unixMs = { wallMs },
            monotonicMs = { monoMs },
            telemetryProvider = { currentTelemetry },
        )

        assertNotNull(recorder.start("synthetic-station", 4, liveSensorsActive = true))

        // First snapshot inherits provider telemetry.
        monoMs += 300L
        wallMs += 300L
        currentTelemetry = SystemTelemetrySnapshot(
            thermalTier = 2,
            thermalHeadroom = 0.96f,
            lowPowerMode = true,
            availMemMb = 384,
        )
        recorder.recordEngineSnapshot(EngineSnapshotSample(phase = "navigating"), force = true)

        // Second snapshot overrides explicitly and omits invalid NaN headroom / negative memory.
        monoMs += 300L
        wallMs += 300L
        currentTelemetry = SystemTelemetrySnapshot(
            thermalTier = 2,
            thermalHeadroom = Float.NaN,
            lowPowerMode = true,
            availMemMb = -1,
        )
        recorder.recordEngineSnapshot(
            EngineSnapshotSample(
                phase = "navigating",
                thermalTier = 3,
                thermalHeadroom = Float.NaN,
                lowPowerMode = false,
                availMemMb = -5,
            ),
            force = true,
        )

        val file = recorder.stop()!!
        val parsed = file.readLines().map { Json.parseToJsonElement(it).jsonObject }
        assertEquals(4, parsed.size)

        val header = parsed[0]
        assertEquals(FieldTraceRecorder.SCHEMA, header["schema"]!!.jsonPrimitive.content)
        assertEquals(1, header["thermal_tier"]!!.jsonPrimitive.int)
        assertEquals(0.87, header["thermal_headroom"]!!.jsonPrimitive.double, 1e-4)
        assertEquals(false, header["low_power_mode"]!!.jsonPrimitive.boolean)
        assertEquals(512, header["avail_mem_mb"]!!.jsonPrimitive.int)

        val snap1 = parsed[1]
        assertEquals(2, snap1["thermal_tier"]!!.jsonPrimitive.int)
        assertEquals(0.96, snap1["thermal_headroom"]!!.jsonPrimitive.double, 1e-4)
        assertEquals(true, snap1["low_power_mode"]!!.jsonPrimitive.boolean)
        assertEquals(384, snap1["avail_mem_mb"]!!.jsonPrimitive.int)

        val snap2 = parsed[2]
        assertEquals(3, snap2["thermal_tier"]!!.jsonPrimitive.int)
        assertNull(snap2["thermal_headroom"])
        assertEquals(false, snap2["low_power_mode"]!!.jsonPrimitive.boolean)
        assertNull(snap2["avail_mem_mb"])
    }
}
