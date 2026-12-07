package dev.kanizu.nav.sensors

import android.content.Context
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import java.io.BufferedWriter
import java.io.File
import java.io.FileWriter
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

interface TripRecording {
    val isRecording: Boolean
    fun start(stationId: String, packageGeneration: Int)
    fun stop(): File?
    fun recordSensors(payload: JsonObject)
    fun recordPin(levelId: String, timestampMs: Long)
    fun recordConfirmFloor(levelId: String, timestampMs: Long)
}

class TripRecorder(private val tripsDir: File) : TripRecording {
    constructor(context: Context) : this(File(context.cacheDir, "trips"))

    override var isRecording: Boolean = false
        private set

    private var writer: BufferedWriter? = null
    private var tripFile: File? = null

    override fun start(stationId: String, packageGeneration: Int) {
        if (isRecording) return
        val dir = tripsDir.apply { mkdirs() }
        val fmt = SimpleDateFormat("yyyy-MM-dd'T'HHmmss", Locale.US)
        val name = "${stationId}_${fmt.format(Date())}.knztrip"
        val file = File(dir, name)
        writer = BufferedWriter(FileWriter(file))
        tripFile = file
        isRecording = true

        val header = buildJsonObject {
            put("schema", "knztrip-v1")
            put("station_id", stationId)
            put("package_generation", packageGeneration)
            put("started_at", fmt.format(Date()))
        }
        writeLine(header)
    }

    override fun stop(): File? {
        if (!isRecording) return null
        isRecording = false
        runCatching { writer?.close() }
        writer = null
        return tripFile
    }

    override fun recordSensors(payload: JsonObject) {
        if (!isRecording) return
        val line = buildJsonObject {
            put("kind", "sensors")
            payload["steps"]?.let { steps ->
                if (steps is JsonArray) {
                    put("steps", JsonArray(steps.mapNotNull { (it as? JsonObject)?.let(::redactStep) }))
                }
            }
            payload["baro"]?.let { put("baro", it) }
        }
        writeLine(line)
    }

    override fun recordPin(levelId: String, timestampMs: Long) {
        if (!isRecording) return
        writeLine(buildJsonObject {
            put("kind", "pin")
            put("timestamp_ms", timestampMs)
            put("level_id", levelId)
        })
    }

    override fun recordConfirmFloor(levelId: String, timestampMs: Long) {
        if (!isRecording) return
        writeLine(buildJsonObject {
            put("kind", "confirm_floor")
            put("timestamp_ms", timestampMs)
            put("level_id", levelId)
        })
    }

    private fun redactStep(step: JsonObject): JsonObject = buildJsonObject {
        step["timestamp_ms"]?.let { put("timestamp_ms", it) }
        step["step_length_m"]?.let { put("step_length_m", it) }
        step["heading_deg"]?.let { put("heading_deg", it) }
        step["yaw_rel_deg"]?.let { put("yaw_rel_deg", it) }
        step["pose_changed"]?.let { put("pose_changed", it) }
    }

    private fun writeLine(obj: JsonObject) {
        runCatching {
            writer?.apply {
                write(obj.toString())
                newLine()
                flush()
            }
        }
    }
}
