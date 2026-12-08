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
import android.os.Build
import android.os.Handler
import android.os.Looper
import androidx.core.content.ContextCompat
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlin.math.acos
import kotlin.math.sqrt

interface SensorCollecting {
    val isActive: Boolean
    fun start()
    fun stop()
    fun refreshPermissions() {}
    fun setTraceSink(sink: FieldTraceRawSink?) {}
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
    private val pendingImuChunks = mutableListOf<List<Double>>()

    private var gameRotationVector: FloatArray? = null
    private var rotationVector: FloatArray? = null
    private var currentGravity: FloatArray? = null
    private var prevStepGravity: FloatArray? = null
    private var latestMagFieldUt: Double? = null
    private var rotationVectorAccuracy: Int = SensorManager.SENSOR_STATUS_ACCURACY_MEDIUM
    private var magneticFieldAccuracy: Int = SensorManager.SENSOR_STATUS_ACCURACY_MEDIUM
    private var hasRotationVectorAccuracy = false
    private var hasMagneticFieldAccuracy = false
    private var stepDetectorRegistered = false
    private var locationRegistered = false
    private var traceImuRegistered = false
    @Volatile private var traceSink: FieldTraceRawSink? = null
    private var latestBaroKpa: Double? = null
    private var latestAccelG: List<Double>? = null
    private var latestGyroRadS: List<Double>? = null
    private var latestLinAccelMps2: FloatArray? = null
    private var lastImuEventNs: Long? = null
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
        gameRotationVector = null
        rotationVector = null
        currentGravity = null
        prevStepGravity = null
        latestMagFieldUt = null
        rotationVectorAccuracy = SensorManager.SENSOR_STATUS_ACCURACY_MEDIUM
        magneticFieldAccuracy = SensorManager.SENSOR_STATUS_ACCURACY_MEDIUM
        hasRotationVectorAccuracy = false
        hasMagneticFieldAccuracy = false
        stepDetectorRegistered = false
        locationRegistered = false
        traceImuRegistered = false
        latestBaroKpa = null
        latestAccelG = null
        latestGyroRadS = null
        latestLinAccelMps2 = null
        lastImuEventNs = null
        pendingImuChunks.clear()

        registerStepDetectorIfPermitted()
        // Magnetometer-free gyro yaw for steel-immune yaw_rel_deg; fall back to TYPE_ROTATION_VECTOR only if absent.
        val gameRv = sensorManager.getDefaultSensor(Sensor.TYPE_GAME_ROTATION_VECTOR)
        if (gameRv != null) {
            sensorManager.registerListener(this, gameRv, SensorManager.SENSOR_DELAY_GAME, handler)
        }
        sensorManager.getDefaultSensor(Sensor.TYPE_ROTATION_VECTOR)?.let {
            sensorManager.registerListener(this, it, SensorManager.SENSOR_DELAY_GAME, handler)
        }
        sensorManager.getDefaultSensor(Sensor.TYPE_MAGNETIC_FIELD)?.let {
            sensorManager.registerListener(this, it, SensorManager.SENSOR_DELAY_NORMAL, handler)
        }
        sensorManager.getDefaultSensor(Sensor.TYPE_PRESSURE)?.let {
            sensorManager.registerListener(this, it, SensorManager.SENSOR_DELAY_NORMAL, handler)
        }
        sensorManager.getDefaultSensor(Sensor.TYPE_GRAVITY)?.let {
            sensorManager.registerListener(this, it, SensorManager.SENSOR_DELAY_NORMAL, handler)
        }
        syncTraceImuRegistration()

        startLocationIfPermitted()
        handler.postDelayed(flushRunnable, FLUSH_INTERVAL_MS)
    }

    override fun setTraceSink(sink: FieldTraceRawSink?) {
        traceSink = sink
        handler.post { syncTraceImuRegistration() }
    }

    private fun syncTraceImuRegistration() {
        val wantImu = isActive && traceSink != null
        if (wantImu && !traceImuRegistered) {
            sensorManager.getDefaultSensor(Sensor.TYPE_ACCELEROMETER)?.let {
                sensorManager.registerListener(this, it, SensorManager.SENSOR_DELAY_GAME, handler)
            }
            sensorManager.getDefaultSensor(Sensor.TYPE_GYROSCOPE)?.let {
                sensorManager.registerListener(this, it, SensorManager.SENSOR_DELAY_GAME, handler)
            }
            sensorManager.getDefaultSensor(Sensor.TYPE_LINEAR_ACCELERATION)?.let {
                sensorManager.registerListener(this, it, SensorManager.SENSOR_DELAY_GAME, handler)
            }
            traceImuRegistered = true
        } else if (!wantImu && traceImuRegistered) {
            sensorManager.getDefaultSensor(Sensor.TYPE_ACCELEROMETER)?.let {
                sensorManager.unregisterListener(this, it)
            }
            sensorManager.getDefaultSensor(Sensor.TYPE_GYROSCOPE)?.let {
                sensorManager.unregisterListener(this, it)
            }
            sensorManager.getDefaultSensor(Sensor.TYPE_LINEAR_ACCELERATION)?.let {
                sensorManager.unregisterListener(this, it)
            }
            traceImuRegistered = false
            latestAccelG = null
            latestGyroRadS = null
            latestLinAccelMps2 = null
            lastImuEventNs = null
            pendingImuChunks.clear()
        }
    }

    override fun stop() {
        if (!isActive) return
        isActive = false
        handler.removeCallbacks(flushRunnable)
        sensorManager.unregisterListener(this)
        try { locationManager?.removeUpdates(this) } catch (_: SecurityException) {}
        stepDetectorRegistered = false
        locationRegistered = false
        traceImuRegistered = false
        pendingSteps.clear()
        pendingBaro.clear()
        pendingRadio.clear()
        pendingImuChunks.clear()
        gameRotationVector = null
        rotationVector = null
        currentGravity = null
        prevStepGravity = null
        latestMagFieldUt = null
        latestBaroKpa = null
        latestAccelG = null
        latestGyroRadS = null
        latestLinAccelMps2 = null
        lastImuEventNs = null
        rotationVectorAccuracy = SensorManager.SENSOR_STATUS_ACCURACY_MEDIUM
        magneticFieldAccuracy = SensorManager.SENSOR_STATUS_ACCURACY_MEDIUM
        hasRotationVectorAccuracy = false
        hasMagneticFieldAccuracy = false
    }

    override fun refreshPermissions() {
        if (!isActive) return
        if (!stepDetectorRegistered) {
            registerStepDetectorIfPermitted()
        }
        if (!locationRegistered) {
            startLocationIfPermitted()
        }
    }

    private fun registerStepDetectorIfPermitted() {
        val permitted = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            ContextCompat.checkSelfPermission(context, Manifest.permission.ACTIVITY_RECOGNITION) == PackageManager.PERMISSION_GRANTED
        } else {
            true
        }
        if (!permitted) return
        sensorManager.getDefaultSensor(Sensor.TYPE_STEP_DETECTOR)?.let {
            stepDetectorRegistered = sensorManager.registerListener(this, it, SensorManager.SENSOR_DELAY_FASTEST, handler)
        }
    }

    private fun startLocationIfPermitted() {
        val fine = ContextCompat.checkSelfPermission(context, Manifest.permission.ACCESS_FINE_LOCATION) == PackageManager.PERMISSION_GRANTED
        val coarse = ContextCompat.checkSelfPermission(context, Manifest.permission.ACCESS_COARSE_LOCATION) == PackageManager.PERMISSION_GRANTED
        if (fine || coarse) {
            try {
                locationManager?.requestLocationUpdates(LocationManager.GPS_PROVIDER, 1000L, 5f, this, Looper.getMainLooper())
                locationRegistered = true
            } catch (_: SecurityException) {
            } catch (_: IllegalArgumentException) {
            }
        }
    }

    // MARK: - SensorEventListener

    override fun onSensorChanged(event: SensorEvent) {
        if (!isActive) return
        val ts = System.currentTimeMillis()
        when (event.sensor.type) {
            Sensor.TYPE_STEP_DETECTOR -> {
                val rv = rotationVector
                val headingDeg = if (rv != null) computeClockwiseDeg(rv) else 0.0
                val headingAccDeg = if (rv != null) headingAccuracyDeg(rv, effectiveCompassStatus()) else 180.0
                val yawSource = gameRotationVector ?: rv
                val yawRelDeg = yawSource?.let { computeClockwiseDeg(it) }

                val currG = currentGravity
                val poseChanged = if (currG != null) {
                    val changed = prevStepGravity?.let { didPoseChange(it, currG) } ?: false
                    prevStepGravity = currG.copyOf()
                    changed
                } else {
                    false
                }

                val step = buildJsonObject {
                    put("timestamp_ms", ts)
                    put("step_length_m", 0.7)
                    put("heading_deg", headingDeg)
                    put("heading_accuracy_deg", headingAccDeg)
                    put("heading_true", false)
                    yawRelDeg?.let { put("yaw_rel_deg", it) }
                    latestMagFieldUt?.let { put("mag_field_ut", it) }
                    put("pose_changed", poseChanged)
                }
                pendingSteps.add(step)
            }
            Sensor.TYPE_GAME_ROTATION_VECTOR -> {
                gameRotationVector = event.values.copyOf()
            }
            Sensor.TYPE_ROTATION_VECTOR -> {
                rotationVector = event.values.copyOf()
                rotationVectorAccuracy = event.accuracy
                hasRotationVectorAccuracy = true
            }
            Sensor.TYPE_MAGNETIC_FIELD -> {
                magneticFieldMagnitudeUt(event.values)?.let { latestMagFieldUt = it }
                magneticFieldAccuracy = event.accuracy
                hasMagneticFieldAccuracy = true
            }
            Sensor.TYPE_PRESSURE -> {
                val hpa = event.values[0].toDouble()
                if (hpa.isFinite()) {
                    latestBaroKpa = hpa / 10.0
                }
                val entry = buildJsonObject {
                    put("timestamp_ms", ts)
                    put("pressure_hpa", hpa)
                }
                pendingBaro.add(entry)
            }
            Sensor.TYPE_GRAVITY -> {
                if (event.values.size >= 3) {
                    currentGravity = floatArrayOf(event.values[0], event.values[1], event.values[2])
                }
            }
            Sensor.TYPE_ACCELEROMETER -> {
                if (traceSink != null && event.values.size >= 3) {
                    val axG = event.values[0].toDouble() / GRAVITY_MPS2
                    val ayG = event.values[1].toDouble() / GRAVITY_MPS2
                    val azG = event.values[2].toDouble() / GRAVITY_MPS2
                    latestAccelG = listOf(axG, ayG, azG)
                    if (pendingImuChunks.size < MAX_IMU_CHUNKS_PER_FLUSH) {
                        val dtMs = lastImuEventNs?.let { prev ->
                            ((event.timestamp - prev).coerceAtLeast(0L)) / 1_000_000.0
                        } ?: 0.0
                        lastImuEventNs = event.timestamp
                        val gyro = latestGyroRadS
                        val gx = gyro?.getOrElse(0) { 0.0 } ?: 0.0
                        val gy = gyro?.getOrElse(1) { 0.0 } ?: 0.0
                        val gz = gyro?.getOrElse(2) { 0.0 } ?: 0.0
                        val linAzG = verticalLinearAccelG(latestLinAccelMps2, event.values, currentGravity)
                        pendingImuChunks.add(listOf(dtMs, axG, ayG, azG, gx, gy, gz, linAzG))
                    }
                }
            }
            Sensor.TYPE_GYROSCOPE -> {
                if (traceSink != null && event.values.size >= 3) {
                    latestGyroRadS = listOf(
                        event.values[0].toDouble(),
                        event.values[1].toDouble(),
                        event.values[2].toDouble(),
                    )
                }
            }
            Sensor.TYPE_LINEAR_ACCELERATION -> {
                if (traceSink != null && event.values.size >= 3) {
                    latestLinAccelMps2 = floatArrayOf(event.values[0], event.values[1], event.values[2])
                }
            }
        }
    }

    override fun onAccuracyChanged(sensor: Sensor?, accuracy: Int) {
        if (!isActive || sensor == null) return
        when (sensor.type) {
            Sensor.TYPE_ROTATION_VECTOR -> {
                rotationVectorAccuracy = accuracy
                hasRotationVectorAccuracy = true
            }
            Sensor.TYPE_MAGNETIC_FIELD -> {
                magneticFieldAccuracy = accuracy
                hasMagneticFieldAccuracy = true
            }
        }
    }

    private fun effectiveCompassStatus(): Int = when {
        hasRotationVectorAccuracy && hasMagneticFieldAccuracy -> minOf(rotationVectorAccuracy, magneticFieldAccuracy)
        hasRotationVectorAccuracy -> rotationVectorAccuracy
        hasMagneticFieldAccuracy -> magneticFieldAccuracy
        else -> SensorManager.SENSOR_STATUS_ACCURACY_MEDIUM
    }

    // MARK: - LocationListener

    override fun onLocationChanged(location: Location) {
        if (!isActive) return
        traceSink?.onRawLocation(
            RawLocationSample(
                lat = location.latitude,
                lon = location.longitude,
                horizontalAccuracyM = location.accuracy.toDouble(),
                altitudeM = if (location.hasAltitude()) location.altitude else null,
                verticalAccuracyM = if (location.hasVerticalAccuracy()) location.verticalAccuracyMeters.toDouble() else null,
                speedMps = if (location.hasSpeed()) location.speed.toDouble() else null,
                courseDeg = if (location.hasBearing()) location.bearing.toDouble() else null,
                provider = location.provider,
            ),
        )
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

    // MARK: - Orientation

    private fun computeClockwiseDeg(rv: FloatArray): Double {
        SensorManager.getRotationMatrixFromVector(rotationMatrix, rv)
        SensorManager.getOrientation(rotationMatrix, orientation)
        return clockwiseDegFromAzimuthRad(orientation[0])
    }

    // MARK: - Flush

    private fun flush() {
        val sink = traceSink
        val stepsBatch = if (pendingSteps.isNotEmpty()) JsonArray(pendingSteps.toList()) else null
        val baroBatch = if (pendingBaro.isNotEmpty()) JsonArray(pendingBaro.toList()) else null
        val radioBatch = if (pendingRadio.isNotEmpty()) JsonArray(pendingRadio.toList()) else null
        val imuChunks = if (pendingImuChunks.isNotEmpty()) pendingImuChunks.toList() else null
        val freshBaroKpa = latestBaroKpa
        latestBaroKpa = null
        pendingImuChunks.clear()

        if (sink != null) {
            val rv = rotationVector
            val headingDeg = rv?.let { computeClockwiseDeg(it) }
            val headingAccDeg = rv?.let { headingAccuracyDeg(it, effectiveCompassStatus()) }
            val yawRelDeg = (gameRotationVector ?: rv)?.let { computeClockwiseDeg(it) }
            val gravityG = currentGravity?.let {
                listOf(
                    it[0].toDouble() / GRAVITY_MPS2,
                    it[1].toDouble() / GRAVITY_MPS2,
                    it[2].toDouble() / GRAVITY_MPS2,
                )
            }
            val accelG = latestAccelG ?: gravityG
            sink.onRawSensors(
                RawSensorsSample(
                    headingDeg = headingDeg,
                    headingAccuracyDeg = headingAccDeg,
                    magFieldUt = latestMagFieldUt,
                    magAccuracy = if (hasMagneticFieldAccuracy) magneticFieldAccuracy else null,
                    yawRelDeg = yawRelDeg,
                    gravityG = gravityG,
                    baroKpa = freshBaroKpa,
                    accelG = accelG,
                    gyroRadS = latestGyroRadS,
                    stepsBatch = stepsBatch,
                    baroBatch = baroBatch,
                    radioBatch = radioBatch,
                    imuChunks = imuChunks,
                ),
            )
        }

        if (stepsBatch == null && baroBatch == null && radioBatch == null) return

        val payload = buildJsonObject {
            if (stepsBatch != null) put("steps", stepsBatch)
            if (baroBatch != null) put("baro", baroBatch)
            if (radioBatch != null) put("radio", radioBatch)
        }
        pendingSteps.clear()
        pendingBaro.clear()
        pendingRadio.clear()
        listener.onSensorFlush(payload)
    }

    companion object {
        private const val FLUSH_INTERVAL_MS = 250L
        private const val GRAVITY_MPS2 = 9.80665
        const val MAX_IMU_CHUNKS_PER_FLUSH = 64
        const val POSE_CHANGE_THRESHOLD_RAD = 0.7

        /**
         * Projects linear acceleration onto Android's upward gravity vector (which points toward +up
         * on Android), returning vertical linear acceleration in g's (positive = upward acceleration).
         */
        fun verticalLinearAccelG(
            linearAccelMps2: FloatArray?,
            accelMps2: FloatArray,
            gravityMps2: FloatArray?,
        ): Double {
            if (gravityMps2 != null && gravityMps2.size >= 3) {
                val gx = gravityMps2[0].toDouble()
                val gy = gravityMps2[1].toDouble()
                val gz = gravityMps2[2].toDouble()
                val magG = sqrt(gx * gx + gy * gy + gz * gz)
                if (magG.isFinite() && magG > 1e-6) {
                    val lx: Double
                    val ly: Double
                    val lz: Double
                    if (linearAccelMps2 != null && linearAccelMps2.size >= 3) {
                        lx = linearAccelMps2[0].toDouble()
                        ly = linearAccelMps2[1].toDouble()
                        lz = linearAccelMps2[2].toDouble()
                    } else if (accelMps2.size >= 3) {
                        lx = accelMps2[0].toDouble() - gx
                        ly = accelMps2[1].toDouble() - gy
                        lz = accelMps2[2].toDouble() - gz
                    } else {
                        return 0.0
                    }
                    val projMps2 = (lx * gx + ly * gy + lz * gz) / magG
                    val g = projMps2 / GRAVITY_MPS2
                    return if (g.isFinite()) g else 0.0
                }
            }
            if (linearAccelMps2 != null && linearAccelMps2.size >= 3) {
                val g = linearAccelMps2[2].toDouble() / GRAVITY_MPS2
                return if (g.isFinite()) g else 0.0
            }
            return 0.0
        }

        /**
         * Normalises Android `SensorManager.getOrientation` azimuth (radians clockwise from reference
         * axis) to a direct orientation angle in `[0, 360)` degrees — NOT a per-step delta.
         */
        fun clockwiseDegFromAzimuthRad(azimuthRad: Float): Double {
            if (!azimuthRad.isFinite()) return 0.0
            val deg = Math.toDegrees(azimuthRad.toDouble()) % 360.0
            return if (deg < 0.0) deg + 360.0 else deg
        }

        /** True when the 3D angle between previous and current `TYPE_GRAVITY` vectors exceeds 40° (0.7 rad). */
        fun didPoseChange(
            prev: FloatArray,
            curr: FloatArray,
            thresholdRad: Double = POSE_CHANGE_THRESHOLD_RAD,
        ): Boolean {
            if (prev.size < 3 || curr.size < 3) return false
            val magPrev = sqrt((prev[0] * prev[0] + prev[1] * prev[1] + prev[2] * prev[2]).toDouble())
            val magCurr = sqrt((curr[0] * curr[0] + curr[1] * curr[1] + curr[2] * curr[2]).toDouble())
            if (magPrev <= 1e-6 || magCurr <= 1e-6) return false
            val dot = ((prev[0] * curr[0] + prev[1] * curr[1] + prev[2] * curr[2]).toDouble()) / (magPrev * magCurr)
            return acos(dot.coerceIn(-1.0, 1.0)) > thresholdRad
        }

        /**
         * Resolves 1-sigma heading accuracy in degrees from `TYPE_ROTATION_VECTOR`:
         * prefers `values[4]` (estimated heading accuracy in radians when present, finite, and `>= 0`),
         * clamped to `[5.0, 180.0]`, falling back to `onAccuracyChanged` status mapping when unavailable.
         */
        fun headingAccuracyDeg(rotationVectorValues: FloatArray, fallbackStatus: Int): Double {
            if (rotationVectorValues.size >= 5) {
                val rad = rotationVectorValues[4]
                if (rad.isFinite() && rad >= 0f) {
                    return Math.toDegrees(rad.toDouble()).coerceIn(5.0, 180.0)
                }
            }
            return headingAccuracyDegForStatus(fallbackStatus)
        }

        /** Maps Android `SensorManager.SENSOR_STATUS_*` accuracy levels to 1-sigma heading uncertainty in degrees. */
        fun headingAccuracyDegForStatus(status: Int): Double = when (status) {
            SensorManager.SENSOR_STATUS_ACCURACY_HIGH -> 10.0
            SensorManager.SENSOR_STATUS_ACCURACY_MEDIUM -> 20.0
            SensorManager.SENSOR_STATUS_ACCURACY_LOW -> 40.0
            else -> 90.0
        }

        /** Computes total magnetic field magnitude `|B|` in microteslas (µT) from calibrated `TYPE_MAGNETIC_FIELD` `(x, y, z)`. */
        fun magneticFieldMagnitudeUt(values: FloatArray): Double? {
            if (values.size < 3) return null
            val x = values[0].toDouble()
            val y = values[1].toDouble()
            val z = values[2].toDouble()
            if (!x.isFinite() || !y.isFinite() || !z.isFinite()) return null
            val mag = sqrt(x * x + y * y + z * z)
            return if (mag.isFinite() && mag > 1e-6) mag else null
        }
    }
}
