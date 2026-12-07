package dev.kanizu.nav.sensors

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import android.location.Location
import android.location.LocationListener
import android.location.LocationManager
import android.os.Handler
import android.os.Looper
import androidx.core.content.ContextCompat
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

interface SensorCollecting {
    val isActive: Boolean
    fun start()
    fun stop()
}

interface SensorCollectorListener {
    fun onSensorFlush(payload: JsonObject)
}

class LiveSensorCollector(
    private val context: Context,
    private val listener: SensorCollectorListener,
) : SensorCollecting, SensorEventListener, LocationListener {

    override var isActive: Boolean = false
        private set

    private val sensorManager = context.getSystemService(Context.SENSOR_SERVICE) as SensorManager
    private val locationManager = context.getSystemService(Context.LOCATION_SERVICE) as? LocationManager
    private val handler = Handler(Looper.getMainLooper())

    private val pendingSteps = mutableListOf<JsonObject>()
    private val pendingBaro = mutableListOf<JsonObject>()
    private val pendingRadio = mutableListOf<JsonObject>()

    private var lastYawDeg: Float? = null
    private var lastGravityZ: Float? = null
    private var rotationVector: FloatArray? = null
    private val rotationMatrix = FloatArray(9)
    private val orientation = FloatArray(3)

    private val flushRunnable = object : Runnable {
        override fun run() {
            if (!isActive) return
            flush()
            handler.postDelayed(this, FLUSH_INTERVAL_MS)
        }
    }

    override fun start() {
        if (isActive) return
        isActive = true
        lastYawDeg = null
        lastGravityZ = null

        sensorManager.getDefaultSensor(Sensor.TYPE_STEP_DETECTOR)?.let {
            sensorManager.registerListener(this, it, SensorManager.SENSOR_DELAY_FASTEST)
        }
        sensorManager.getDefaultSensor(Sensor.TYPE_ROTATION_VECTOR)?.let {
            sensorManager.registerListener(this, it, SensorManager.SENSOR_DELAY_GAME)
        }
        sensorManager.getDefaultSensor(Sensor.TYPE_PRESSURE)?.let {
            sensorManager.registerListener(this, it, SensorManager.SENSOR_DELAY_NORMAL)
        }
        sensorManager.getDefaultSensor(Sensor.TYPE_GRAVITY)?.let {
            sensorManager.registerListener(this, it, SensorManager.SENSOR_DELAY_NORMAL)
        }

        startLocationIfPermitted()
        handler.postDelayed(flushRunnable, FLUSH_INTERVAL_MS)
    }

    override fun stop() {
        if (!isActive) return
        isActive = false
        handler.removeCallbacks(flushRunnable)
        sensorManager.unregisterListener(this)
        try { locationManager?.removeUpdates(this) } catch (_: SecurityException) {}
        pendingSteps.clear()
        pendingBaro.clear()
        pendingRadio.clear()
    }

    private fun startLocationIfPermitted() {
        val fine = ContextCompat.checkSelfPermission(context, Manifest.permission.ACCESS_FINE_LOCATION) == PackageManager.PERMISSION_GRANTED
        val coarse = ContextCompat.checkSelfPermission(context, Manifest.permission.ACCESS_COARSE_LOCATION) == PackageManager.PERMISSION_GRANTED
        if (fine || coarse) {
            try {
                locationManager?.requestLocationUpdates(LocationManager.GPS_PROVIDER, 1000L, 5f, this, Looper.getMainLooper())
            } catch (_: SecurityException) {}
        }
    }

    // MARK: - SensorEventListener

    override fun onSensorChanged(event: SensorEvent) {
        val ts = System.currentTimeMillis()
        when (event.sensor.type) {
            Sensor.TYPE_STEP_DETECTOR -> {
                val heading = computeHeadingDeg()
                val step = buildJsonObject {
                    put("timestamp_ms", ts)
                    put("step_length_m", 0.7)
                    put("heading_deg", heading.toDouble())
                    put("heading_accuracy_deg", 25.0)
                    lastYawDeg?.let { prev ->
                        val yaw = computeYawDeg()
                        put("yaw_rel_deg", (yaw - prev).toDouble())
                        lastYawDeg = yaw
                    } ?: run { lastYawDeg = computeYawDeg() }
                    lastGravityZ?.let { prevGz ->
                        val gz = event.values.getOrNull(0) ?: 0f
                        put("pose_changed", kotlin.math.abs(gz - prevGz) > 5.0)
                    }
                }
                pendingSteps.add(step)
            }
            Sensor.TYPE_ROTATION_VECTOR -> {
                rotationVector = event.values.copyOf()
            }
            Sensor.TYPE_PRESSURE -> {
                val entry = buildJsonObject {
                    put("timestamp_ms", ts)
                    put("pressure_hpa", event.values[0].toDouble())
                }
                pendingBaro.add(entry)
            }
            Sensor.TYPE_GRAVITY -> {
                lastGravityZ = event.values.getOrNull(2)
            }
        }
    }

    override fun onAccuracyChanged(sensor: Sensor?, accuracy: Int) {}

    // MARK: - LocationListener

    override fun onLocationChanged(location: Location) {
        if (location.accuracy > 30f || location.accuracy <= 0f) return
        val entry = buildJsonObject {
            put("timestamp_ms", location.time)
            put("lon", location.longitude)
            put("lat", location.latitude)
            put("accuracy_m", location.accuracy.toDouble())
            put("source", "gnss_outdoor")
        }
        pendingRadio.add(entry)
    }

    // MARK: - Heading

    private fun computeHeadingDeg(): Float {
        val rv = rotationVector ?: return 0f
        SensorManager.getRotationMatrixFromVector(rotationMatrix, rv)
        SensorManager.getOrientation(rotationMatrix, orientation)
        val deg = Math.toDegrees(orientation[0].toDouble()).toFloat()
        return if (deg < 0) deg + 360f else deg
    }

    private fun computeYawDeg(): Float {
        val rv = rotationVector ?: return 0f
        SensorManager.getRotationMatrixFromVector(rotationMatrix, rv)
        SensorManager.getOrientation(rotationMatrix, orientation)
        return Math.toDegrees(orientation[0].toDouble()).toFloat()
    }

    // MARK: - Flush

    private fun flush() {
        if (pendingSteps.isEmpty() && pendingBaro.isEmpty() && pendingRadio.isEmpty()) return

        val payload = buildJsonObject {
            if (pendingSteps.isNotEmpty()) put("steps", JsonArray(pendingSteps.toList()))
            if (pendingBaro.isNotEmpty()) put("baro", JsonArray(pendingBaro.toList()))
            if (pendingRadio.isNotEmpty()) put("radio", JsonArray(pendingRadio.toList()))
        }
        pendingSteps.clear()
        pendingBaro.clear()
        pendingRadio.clear()
        listener.onSensorFlush(payload)
    }

    companion object {
        private const val FLUSH_INTERVAL_MS = 250L
    }
}
