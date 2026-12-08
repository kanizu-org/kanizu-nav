package dev.kanizu.nav.sensors

import android.app.ActivityManager
import android.content.Context
import android.os.Build
import android.os.SystemClock
import dev.kanizu.nav.BuildConfig
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.add
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import java.io.BufferedWriter
import java.io.File
import java.io.FileOutputStream
import java.io.OutputStreamWriter
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone

/** Raw GNSS / platform location fix emitted for field trace diagnostics. */
data class RawLocationSample(
    val lat: Double,
    val lon: Double,
    val horizontalAccuracyM: Double,
    val altitudeM: Double? = null,
    val verticalAccuracyM: Double? = null,
    val speedMps: Double? = null,
    val courseDeg: Double? = null,
    val provider: String? = null,
)

/** Raw sensor telemetry snapshot emitted on collector flush while field trace recording is active. */
data class RawSensorsSample(
    val headingDeg: Double? = null,
    val headingAccuracyDeg: Double? = null,
    val magFieldUt: Double? = null,
    val magAccuracy: Int? = null,
    val yawRelDeg: Double? = null,
    val gravityG: List<Double>? = null,
    val baroKpa: Double? = null,
    val accelG: List<Double>? = null,
    val gyroRadS: List<Double>? = null,
    val stepsBatch: JsonArray? = null,
    val baroBatch: JsonArray? = null,
    val radioBatch: JsonArray? = null,
    val imuChunks: List<List<Double>>? = null,
)

/** Lightweight thermal and memory telemetry snapshot for field trace diagnostics. */
data class SystemTelemetrySnapshot(
    val thermalTier: Int? = null,
    val thermalHeadroom: Float? = null,
    val lowPowerMode: Boolean? = null,
    val availMemMb: Int? = null,
)

/** Periodic / throttled navigation & positioning engine snapshot for walk alignment. */
data class EngineSnapshotSample(
    val phase: String,
    val floorId: String? = null,
    val xM: Double? = null,
    val yM: Double? = null,
    val headingDeg: Double? = null,
    val confidence: Double? = null,
    val uncertaintyM: Double? = null,
    val stale: Boolean = false,
    val activeStepIdx: Int? = null,
    val remainingM: Double? = null,
    val routeProfile: String? = null,
    val tier: String? = null,
    val nodeId: Int? = null,
    val edgeId: Int? = null,
    val floorLocked: Boolean? = null,
    val zoneAmbiguous: Boolean? = null,
    val hypotheses: Int? = null,
    val verticalMode: String? = null,
    val baroQuarantined: Boolean? = null,
    val pistonSpikeRejected: Boolean? = null,
    val spikesRejectedTotal: Int? = null,
    val baroAltitudeM: Double? = null,
    val baroFilteredHpa: Double? = null,
    val radioVerdict: String? = null,
    val thermalTier: Int? = null,
    val thermalHeadroom: Float? = null,
    val lowPowerMode: Boolean? = null,
    val availMemMb: Int? = null,
)

/** Optional raw-sample sink attached to [LiveSensorCollector] only while recording is active. */
interface FieldTraceRawSink {
    fun onRawLocation(sample: RawLocationSample)
    fun onRawSensors(sample: RawSensorsSample)
}

interface FieldTraceRecording : FieldTraceRawSink {
    val isRecording: Boolean
    val startedMonotonicMs: Long?
    val markCount: Int
    val lastFinishedPath: String?

    fun start(
        stationId: String,
        packageGeneration: Int,
        liveSensorsActive: Boolean,
    ): Long?

    fun stop(): File?

    fun recordLocation(sample: RawLocationSample)
    fun recordSensors(sample: RawSensorsSample)
    fun recordEngineSnapshot(sample: EngineSnapshotSample, force: Boolean = false)
    fun recordUserFix(kind: String, payload: JsonObject)
    fun recordMark(
        label: String? = null,
        floorId: String? = null,
        xM: Double? = null,
        yM: Double? = null,
        gtLabel: String? = null,
        gtNodeId: Int? = null,
        gtFloorId: String? = null,
        gtXM: Double? = null,
        gtYM: Double? = null,
    ): Int?

    override fun onRawLocation(sample: RawLocationSample) = recordLocation(sample)
    override fun onRawSensors(sample: RawSensorsSample) = recordSensors(sample)
}

/**
 * Pure tap-window tracker for the 5-tap App Version unlock of Field Diagnostics in Release builds.
 */
class VersionTapUnlocker(
    private val requiredTaps: Int = 5,
    private val windowMs: Long = 3_000L,
) {
    private val taps = ArrayDeque<Long>()

    /** Records a tap at [nowMs] and returns `true` when [requiredTaps] occur within [windowMs]. */
    fun registerTap(nowMs: Long): Boolean {
        while (taps.isNotEmpty() && nowMs - taps.first() > windowMs) {
            taps.removeFirst()
        }
        taps.addLast(nowMs)
        if (taps.size >= requiredTaps) {
            taps.clear()
            return true
        }
        return false
    }

    fun reset() {
        taps.clear()
    }
}

/**
 * Opt-in, thread-safe line-delimited JSONL (`knz-field-trace-v2`) recorder for live field walks.
 * Writes directly to `cacheDir/traces/trace-<station>-<yyyyMMdd'T'HHmmss'Z'>.jsonl` and flushes
 * cleanly so phone screen recordings can be aligned to monotonic `elapsed_ms` timestamps.
 */
class FieldTraceRecorder(
    private val tracesDir: File,
    private val unixMs: () -> Long = System::currentTimeMillis,
    private val monotonicMs: () -> Long = SystemClock::elapsedRealtime,
    private val appVersion: String = BuildConfig.VERSION_NAME,
    private val osVersion: String = defaultOsVersion(),
    private val deviceModel: String = defaultDeviceModel(),
    private val telemetryProvider: () -> SystemTelemetrySnapshot? = { null },
) : FieldTraceRecording {
    constructor(
        context: Context,
        telemetryProvider: () -> SystemTelemetrySnapshot? = { defaultSystemTelemetry(context) },
    ) : this(
        tracesDir = File(context.cacheDir, TRACES_DIR_NAME),
        telemetryProvider = telemetryProvider,
    )

    private val lock = Any()
    private var writer: BufferedWriter? = null
    private var activeFile: File? = null
    private var startMonoMs: Long = 0L
    private var lastSnapshotMonoMs: Long = Long.MIN_VALUE
    private var eventCount: Int = 0
    private var marks: Int = 0

    @Volatile
    override var isRecording: Boolean = false
        private set

    @Volatile
    override var startedMonotonicMs: Long? = null
        private set

    @Volatile
    override var markCount: Int = 0
        private set

    @Volatile
    override var lastFinishedPath: String? = null
        private set

    override fun start(
        stationId: String,
        packageGeneration: Int,
        liveSensorsActive: Boolean,
    ): Long? = synchronized(lock) {
        if (isRecording) return startedMonotonicMs
        val dir = tracesDir.apply { mkdirs() }
        val startedUnix = unixMs()
        val startedMono = monotonicMs()
        val sanitized = sanitizeStationId(stationId)
        val stamp = utcFilenameStamp(startedUnix)
        val file = File(dir, "trace-$sanitized-$stamp.jsonl")
        val out = runCatching {
            BufferedWriter(OutputStreamWriter(FileOutputStream(file), Charsets.UTF_8))
        }.getOrNull() ?: return null

        writer = out
        activeFile = file
        startMonoMs = startedMono
        lastSnapshotMonoMs = Long.MIN_VALUE
        eventCount = 0
        marks = 0
        markCount = 0
        startedMonotonicMs = startedMono
        isRecording = true

        val initialTelemetry = runCatching { telemetryProvider() }.getOrNull()
        writeLineLocked(
            buildJsonObject {
                put("type", "header")
                put("schema", SCHEMA)
                put("station_id", stationId)
                put("package_generation", packageGeneration)
                put("platform", "android")
                put("os_version", osVersion)
                put("device_model", deviceModel)
                put("app_version", appVersion)
                put("live_sensors_active", liveSensorsActive)
                put("imu_accel_convention", "android_proper")
                put("imu_lin_az_sign", "up_positive")
                put("started_unix_ms", startedUnix)
                put("started_monotonic_ms", startedMono)
                putSystemTelemetry(
                    thermalTier = initialTelemetry?.thermalTier,
                    thermalHeadroom = initialTelemetry?.thermalHeadroom,
                    lowPowerMode = initialTelemetry?.lowPowerMode,
                    availMemMb = initialTelemetry?.availMemMb,
                )
            },
        )
        startedMono
    }

    override fun stop(): File? = synchronized(lock) {
        if (!isRecording) return null
        val monoNow = monotonicMs()
        val unixNow = unixMs()
        val elapsed = (monoNow - startMonoMs).coerceAtLeast(0L)
        writeLineLocked(
            buildJsonObject {
                put("type", "footer")
                put("unix_ms", unixNow)
                put("monotonic_ms", monoNow)
                put("elapsed_ms", elapsed)
                put("event_count", eventCount)
                put("mark_count", marks)
            },
        )
        isRecording = false
        startedMonotonicMs = null
        lastSnapshotMonoMs = Long.MIN_VALUE
        runCatching {
            writer?.flush()
            writer?.close()
        }
        writer = null
        val finished = activeFile
        activeFile = null
        lastFinishedPath = finished?.absolutePath
        finished
    }

    override fun recordLocation(sample: RawLocationSample) {
        synchronized(lock) {
            if (!isRecording) return
            if (!sample.lat.isFinite() || !sample.lon.isFinite() || !sample.horizontalAccuracyM.isFinite()) return
            val monoNow = monotonicMs()
            val unixNow = unixMs()
            val elapsed = (monoNow - startMonoMs).coerceAtLeast(0L)
            val obj = buildJsonObject {
                put("type", "raw_location")
                put("unix_ms", unixNow)
                put("monotonic_ms", monoNow)
                put("elapsed_ms", elapsed)
                put("lat", sample.lat)
                put("lon", sample.lon)
                put("horizontal_accuracy_m", sample.horizontalAccuracyM)
                putFiniteDouble("altitude_m", sample.altitudeM)
                putFiniteDouble("vertical_accuracy_m", sample.verticalAccuracyM)
                putFiniteDouble("speed_mps", sample.speedMps)
                putFiniteDouble("course_deg", sample.courseDeg)
                sample.provider?.takeIf { it.isNotBlank() }?.let { put("provider", it) }
            }
            if (writeLineLocked(obj)) eventCount++
        }
    }

    override fun recordSensors(sample: RawSensorsSample) {
        synchronized(lock) {
            if (!isRecording) return
            val stepsBatch = sample.stepsBatch?.takeIf { it.isNotEmpty() }
            val baroBatch = sample.baroBatch?.takeIf { it.isNotEmpty() }
            val radioBatch = sample.radioBatch?.takeIf { it.isNotEmpty() }
            val validGravity = sample.gravityG?.takeIf { it.size == 3 && it.all(Double::isFinite) }
            val validAccel = sample.accelG?.takeIf { it.size == 3 && it.all(Double::isFinite) }
            val validGyro = sample.gyroRadS?.takeIf { it.size == 3 && it.all(Double::isFinite) }
            val validImuChunks = sample.imuChunks
                ?.asSequence()
                ?.filter { it.size == IMU_CHUNK_WIDTH && it.all(Double::isFinite) }
                ?.take(MAX_IMU_CHUNKS_PER_FLUSH)
                ?.toList()
                ?.takeIf { it.isNotEmpty() }
            val hasAny = sample.headingDeg?.isFinite() == true ||
                sample.headingAccuracyDeg?.isFinite() == true ||
                sample.magFieldUt?.isFinite() == true ||
                sample.magAccuracy != null ||
                sample.yawRelDeg?.isFinite() == true ||
                validGravity != null ||
                sample.baroKpa?.isFinite() == true ||
                validAccel != null ||
                validGyro != null ||
                stepsBatch != null ||
                baroBatch != null ||
                radioBatch != null ||
                validImuChunks != null
            if (!hasAny) return

            val monoNow = monotonicMs()
            val unixNow = unixMs()
            val elapsed = (monoNow - startMonoMs).coerceAtLeast(0L)
            val obj = buildJsonObject {
                put("type", "raw_sensors")
                put("unix_ms", unixNow)
                put("monotonic_ms", monoNow)
                put("elapsed_ms", elapsed)
                putFiniteDouble("heading_deg", sample.headingDeg)
                putFiniteDouble("heading_accuracy_deg", sample.headingAccuracyDeg)
                putFiniteDouble("mag_field_ut", sample.magFieldUt)
                sample.magAccuracy?.let { put("mag_accuracy", it) }
                putFiniteDouble("yaw_rel_deg", sample.yawRelDeg)
                putFiniteVec3("gravity_g", validGravity)
                putFiniteDouble("baro_kpa", sample.baroKpa)
                putFiniteVec3("accel_g", validAccel)
                putFiniteVec3("gyro_rad_s", validGyro)
                if (stepsBatch != null) {
                    put("steps_batch", stepsBatch)
                }
                if (baroBatch != null) {
                    put("baro_batch", baroBatch)
                }
                if (radioBatch != null) {
                    put("radio_batch", radioBatch)
                }
                if (validImuChunks != null) {
                    put(
                        "imu_chunks",
                        buildJsonArray {
                            for (chunk in validImuChunks) {
                                add(
                                    buildJsonArray {
                                        for (v in chunk) add(v)
                                    },
                                )
                            }
                        },
                    )
                }
            }
            if (writeLineLocked(obj)) eventCount++
        }
    }

    override fun recordEngineSnapshot(sample: EngineSnapshotSample, force: Boolean) {
        synchronized(lock) {
            if (!isRecording) return
            val monoNow = monotonicMs()
            if (!force && lastSnapshotMonoMs != Long.MIN_VALUE && (monoNow - lastSnapshotMonoMs) < SNAPSHOT_MIN_INTERVAL_MS) {
                return
            }
            lastSnapshotMonoMs = monoNow
            val unixNow = unixMs()
            val elapsed = (monoNow - startMonoMs).coerceAtLeast(0L)
            val needsTelemetry = sample.thermalTier == null ||
                sample.thermalHeadroom == null ||
                sample.lowPowerMode == null ||
                sample.availMemMb == null
            val telemetry = if (needsTelemetry) runCatching { telemetryProvider() }.getOrNull() else null
            val obj = buildJsonObject {
                put("type", "engine_snapshot")
                put("unix_ms", unixNow)
                put("monotonic_ms", monoNow)
                put("elapsed_ms", elapsed)
                put("phase", sample.phase)
                sample.floorId?.takeIf { it.isNotBlank() }?.let { put("floor_id", it) }
                putFiniteDouble("x_m", sample.xM)
                putFiniteDouble("y_m", sample.yM)
                putFiniteDouble("heading_deg", sample.headingDeg)
                putFiniteDouble("confidence", sample.confidence)
                putFiniteDouble("uncertainty_m", sample.uncertaintyM)
                put("stale", sample.stale)
                sample.activeStepIdx?.let { put("active_step_idx", it) }
                putFiniteDouble("remaining_m", sample.remainingM)
                sample.routeProfile?.takeIf { it.isNotBlank() }?.let { put("route_profile", it) }
                sample.tier?.takeIf { it.isNotBlank() }?.let { put("tier", it) }
                sample.nodeId?.let { put("node_id", it) }
                sample.edgeId?.let { put("edge_id", it) }
                sample.floorLocked?.let { put("floor_locked", it) }
                sample.zoneAmbiguous?.let { put("zone_ambiguous", it) }
                sample.hypotheses?.let { put("hypotheses", it) }
                sample.verticalMode?.takeIf { it.isNotBlank() }?.let { put("vertical_mode", it) }
                sample.baroQuarantined?.let { put("baro_quarantined", it) }
                sample.pistonSpikeRejected?.let { put("piston_spike_rejected", it) }
                sample.spikesRejectedTotal?.let { put("spikes_rejected_total", it) }
                putFiniteDouble("baro_altitude_m", sample.baroAltitudeM)
                putFiniteDouble("baro_filtered_hpa", sample.baroFilteredHpa)
                sample.radioVerdict?.takeIf { it.isNotBlank() }?.let { put("radio_verdict", it) }
                putSystemTelemetry(
                    thermalTier = sample.thermalTier ?: telemetry?.thermalTier,
                    thermalHeadroom = sample.thermalHeadroom ?: telemetry?.thermalHeadroom,
                    lowPowerMode = sample.lowPowerMode ?: telemetry?.lowPowerMode,
                    availMemMb = sample.availMemMb ?: telemetry?.availMemMb,
                )
            }
            if (writeLineLocked(obj)) eventCount++
        }
    }

    override fun recordUserFix(kind: String, payload: JsonObject) {
        synchronized(lock) {
            if (!isRecording) return
            val trimmedKind = kind.trim()
            if (trimmedKind.isEmpty()) return
            val monoNow = monotonicMs()
            val unixNow = unixMs()
            val elapsed = (monoNow - startMonoMs).coerceAtLeast(0L)
            val obj = buildJsonObject {
                put("type", "user_fix")
                put("unix_ms", unixNow)
                put("monotonic_ms", monoNow)
                put("elapsed_ms", elapsed)
                put("kind", trimmedKind)
                put("payload", payload)
            }
            if (writeLineLocked(obj)) eventCount++
        }
    }

    override fun recordMark(
        label: String?,
        floorId: String?,
        xM: Double?,
        yM: Double?,
        gtLabel: String?,
        gtNodeId: Int?,
        gtFloorId: String?,
        gtXM: Double?,
        gtYM: Double?,
    ): Int? = synchronized(lock) {
        if (!isRecording) return null
        val monoNow = monotonicMs()
        val unixNow = unixMs()
        val elapsed = (monoNow - startMonoMs).coerceAtLeast(0L)
        val seq = marks + 1
        val resolvedLabel = label?.trim()?.takeIf { it.isNotEmpty() } ?: "mark_$seq"
        val validFloor = floorId?.takeIf { it.isNotBlank() }
        val obj = buildJsonObject {
            put("type", "mark")
            put("unix_ms", unixNow)
            put("monotonic_ms", monoNow)
            put("elapsed_ms", elapsed)
            put("seq", seq)
            put("label", resolvedLabel)
            validFloor?.let {
                put("floor_id", it)
                put("est_floor_id", it)
            }
            putFiniteDouble("x_m", xM)
            putFiniteDouble("y_m", yM)
            putFiniteDouble("est_x_m", xM)
            putFiniteDouble("est_y_m", yM)
            gtLabel?.trim()?.takeIf { it.isNotEmpty() }?.let { put("gt_label", it) }
            gtNodeId?.let { put("gt_node_id", it) }
            gtFloorId?.takeIf { it.isNotBlank() }?.let { put("gt_floor_id", it) }
            putFiniteDouble("gt_x_m", gtXM)
            putFiniteDouble("gt_y_m", gtYM)
        }
        if (!writeLineLocked(obj)) return null
        marks = seq
        markCount = seq
        eventCount++
        seq
    }

    private fun writeLineLocked(obj: JsonObject): Boolean {
        val out = writer ?: return false
        return runCatching {
            out.write(obj.toString())
            out.newLine()
            out.flush()
            true
        }.getOrDefault(false)
    }

    private fun JsonObjectBuilder.putFiniteDouble(key: String, value: Double?) {
        if (value != null && value.isFinite()) {
            put(key, value)
        }
    }

    private fun JsonObjectBuilder.putSystemTelemetry(
        thermalTier: Int?,
        thermalHeadroom: Float?,
        lowPowerMode: Boolean?,
        availMemMb: Int?,
    ) {
        thermalTier?.let { put("thermal_tier", it) }
        if (thermalHeadroom != null && thermalHeadroom.isFinite() && thermalHeadroom >= 0f) {
            put("thermal_headroom", thermalHeadroom.toDouble())
        }
        lowPowerMode?.let { put("low_power_mode", it) }
        availMemMb?.takeIf { it >= 0 }?.let { put("avail_mem_mb", it) }
    }

    private fun JsonObjectBuilder.putFiniteVec3(key: String, vec: List<Double>?) {
        if (vec != null && vec.size == 3 && vec.all { it.isFinite() }) {
            put(
                key,
                buildJsonArray {
                    add(vec[0])
                    add(vec[1])
                    add(vec[2])
                },
            )
        }
    }

    companion object {
        const val SCHEMA = "knz-field-trace-v2"
        const val TRACES_DIR_NAME = "traces"
        const val SNAPSHOT_MIN_INTERVAL_MS = 250L
        const val IMU_CHUNK_WIDTH = 8
        const val MAX_IMU_CHUNKS_PER_FLUSH = 64

        /** Sanitizes a station ID to `[A-Za-z0-9._-]` for safe filenames (fallback `"station"`). */
        fun sanitizeStationId(raw: String): String {
            val cleaned = buildString(raw.length) {
                for (ch in raw) {
                    val ok = (ch in 'A'..'Z') || (ch in 'a'..'z') || (ch in '0'..'9') || ch == '.' || ch == '_' || ch == '-'
                    append(if (ok) ch else '_')
                }
            }.trim { it == '.' || it == '_' || it == '-' }
            return cleaned.ifEmpty { "station" }
        }

        /** Formats monotonic elapsed milliseconds as `REC MM:SS.t` with tabular tenths. */
        fun formatRecClock(elapsedMs: Long): String {
            val clamped = elapsedMs.coerceAtLeast(0L)
            val minutes = clamped / 60_000L
            val seconds = (clamped % 60_000L) / 1_000L
            val tenths = (clamped % 1_000L) / 100L
            return String.format(Locale.US, "REC %02d:%02d.%d", minutes, seconds, tenths)
        }

        private fun utcFilenameStamp(unixMs: Long): String {
            val fmt = SimpleDateFormat("yyyyMMdd'T'HHmmss'Z'", Locale.US)
            fmt.timeZone = TimeZone.getTimeZone("UTC")
            return fmt.format(Date(unixMs))
        }

        /** Lightweight available system memory in MiB via `ActivityManager.MemoryInfo`. */
        fun readAvailableMemoryMb(context: Context): Int? = runCatching {
            val am = context.getSystemService(ActivityManager::class.java) ?: return null
            val info = ActivityManager.MemoryInfo()
            am.getMemoryInfo(info)
            (info.availMem / (1024L * 1024L)).toInt().takeIf { it >= 0 }
        }.getOrNull()

        private fun defaultSystemTelemetry(context: Context): SystemTelemetrySnapshot =
            SystemTelemetrySnapshot(availMemMb = readAvailableMemoryMb(context))

        private fun defaultOsVersion(): String {
            val release = runCatching { Build.VERSION.RELEASE }.getOrNull()?.takeIf { it.isNotBlank() }
            val sdk = runCatching { Build.VERSION.SDK_INT }.getOrDefault(0)
            return if (release != null) "Android $release (API $sdk)" else "android"
        }

        private fun defaultDeviceModel(): String {
            val mfg = runCatching { Build.MANUFACTURER }.getOrNull()?.trim().orEmpty()
            val model = runCatching { Build.MODEL }.getOrNull()?.trim().orEmpty()
            return when {
                mfg.isNotEmpty() && model.isNotEmpty() && model.startsWith(mfg, ignoreCase = true) -> model
                mfg.isNotEmpty() && model.isNotEmpty() -> "$mfg $model"
                model.isNotEmpty() -> model
                mfg.isNotEmpty() -> mfg
                else -> "unknown"
            }
        }
    }
}
