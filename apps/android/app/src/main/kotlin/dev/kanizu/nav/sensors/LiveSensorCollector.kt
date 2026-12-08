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
import android.os.SystemClock
import androidx.core.content.ContextCompat
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlin.math.abs
import kotlin.math.acos
import kotlin.math.pow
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
    private var traceAccelRegistered = false
    @Volatile private var traceSink: FieldTraceRawSink? = null
    private var latestBaroKpa: Double? = null
    private var latestAccelG: List<Double>? = null
    private var latestGyroRadS: List<Double>? = null
    private var latestLinAccelMps2: FloatArray? = null
    private var lastImuEventNs: Long? = null
    private var lastBaroTsMs: Long? = null
    private var lastStepTsMs: Long? = null
    private var lastLinAccelTsMs: Long? = null
    private var lastGyroTsMs: Long? = null
    private val eventClock = EventTimestampMapper()
    private val stepCoordinator = StepSourceCoordinator()
    private val zaruTracker = ZaruBiasTracker()
    private val elevatorImpulseDetector = ElevatorImpulseDetector()
    private var pendingElevatorImpulseMs: Long? = null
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
        traceAccelRegistered = false
        latestBaroKpa = null
        latestAccelG = null
        latestGyroRadS = null
        latestLinAccelMps2 = null
        lastImuEventNs = null
        lastBaroTsMs = null
        lastStepTsMs = null
        lastLinAccelTsMs = null
        lastGyroTsMs = null
        eventClock.anchor()
        stepCoordinator.reset()
        zaruTracker.reset()
        elevatorImpulseDetector.reset()
        pendingElevatorImpulseMs = null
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
        // Live vertical peak stepper + Weinberg stride length (~50 Hz while active).
        sensorManager.getDefaultSensor(Sensor.TYPE_LINEAR_ACCELERATION)?.let {
            sensorManager.registerListener(this, it, SensorManager.SENSOR_DELAY_GAME, handler)
        }
        // Live ZARU gyro bias tracker (~50 Hz while active); prefer calibrated TYPE_GYROSCOPE
        // (matching TYPE_GAME_ROTATION_VECTOR), falling back to TYPE_GYROSCOPE_UNCALIBRATED only if absent.
        val gyroSensor = sensorManager.getDefaultSensor(Sensor.TYPE_GYROSCOPE)
            ?: sensorManager.getDefaultSensor(Sensor.TYPE_GYROSCOPE_UNCALIBRATED)
        gyroSensor?.let {
            sensorManager.registerListener(this, it, SensorManager.SENSOR_DELAY_GAME, handler)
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
        val wantTraceAccel = isActive && traceSink != null
        if (wantTraceAccel && !traceAccelRegistered) {
            sensorManager.getDefaultSensor(Sensor.TYPE_ACCELEROMETER)?.let {
                sensorManager.registerListener(this, it, SensorManager.SENSOR_DELAY_GAME, handler)
            }
            traceAccelRegistered = true
        } else if (!wantTraceAccel && traceAccelRegistered) {
            sensorManager.getDefaultSensor(Sensor.TYPE_ACCELEROMETER)?.let {
                sensorManager.unregisterListener(this, it)
            }
            traceAccelRegistered = false
            latestAccelG = null
            latestGyroRadS = null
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
        traceAccelRegistered = false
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
        lastBaroTsMs = null
        lastStepTsMs = null
        lastLinAccelTsMs = null
        lastGyroTsMs = null
        eventClock.reset()
        stepCoordinator.reset()
        zaruTracker.reset()
        elevatorImpulseDetector.reset()
        pendingElevatorImpulseMs = null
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
        when (event.sensor.type) {
            Sensor.TYPE_STEP_DETECTOR -> {
                val ts = eventClock.eventEpochMs(event.timestamp, lastStepTsMs)
                stepCoordinator.onHardwareStepDetector(ts)?.let { detected ->
                    emitStep(detected.timestampMs, detected.stepLengthM)
                }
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
                val ts = eventClock.eventEpochMs(event.timestamp, lastBaroTsMs)
                lastBaroTsMs = ts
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
            Sensor.TYPE_GYROSCOPE_UNCALIBRATED -> {
                if (event.values.size >= 6 &&
                    event.values[3].isFinite() &&
                    event.values[4].isFinite() &&
                    event.values[5].isFinite()
                ) {
                    val gx = event.values[0].toDouble() - event.values[3].toDouble()
                    val gy = event.values[1].toDouble() - event.values[4].toDouble()
                    val gz = event.values[2].toDouble() - event.values[5].toDouble()
                    handleGyroSample(event.timestamp, gx, gy, gz)
                }
            }
            Sensor.TYPE_GYROSCOPE -> {
                if (event.values.size >= 3) {
                    handleGyroSample(
                        event.timestamp,
                        event.values[0].toDouble(),
                        event.values[1].toDouble(),
                        event.values[2].toDouble(),
                    )
                }
            }
            Sensor.TYPE_LINEAR_ACCELERATION -> {
                if (event.values.size >= 3) {
                    val lx = event.values[0]
                    val ly = event.values[1]
                    val lz = event.values[2]
                    if (lx.isFinite() && ly.isFinite() && lz.isFinite()) {
                        val linArr = floatArrayOf(lx, ly, lz)
                        latestLinAccelMps2 = linArr
                        val ts = eventClock.eventEpochMs(event.timestamp, lastLinAccelTsMs)
                        lastLinAccelTsMs = ts
                        val vertMps2 = verticalLinearAccelG(linArr, EMPTY_FLOAT_ARRAY, currentGravity) * GRAVITY_MPS2
                        stepCoordinator.onLinearAccelSample(ts, vertMps2)?.let { detected ->
                            emitStep(detected.timestampMs, detected.stepLengthM)
                        }
                        if (elevatorImpulseDetector.update(ts, vertMps2)) {
                            pendingElevatorImpulseMs = ts
                        }
                    }
                }
            }
        }
    }

    private fun handleGyroSample(eventTimestampNs: Long, gx: Double, gy: Double, gz: Double) {
        if (!gx.isFinite() || !gy.isFinite() || !gz.isFinite()) return
        val ts = eventClock.eventEpochMs(eventTimestampNs, lastGyroTsMs)
        lastGyroTsMs = ts
        val grav = currentGravity
        if (grav != null && grav.size >= 3) {
            zaruTracker.update(
                timestampMs = ts,
                gx = gx,
                gy = gy,
                gz = gz,
                gravX = grav[0].toDouble(),
                gravY = grav[1].toDouble(),
                gravZ = grav[2].toDouble(),
            )
        }
        if (traceSink != null) {
            latestGyroRadS = listOf(gx, gy, gz)
        }
    }

    private fun emitStep(timestampMs: Long, stepLengthM: Double) {
        lastStepTsMs = timestampMs
        zaruTracker.noteStep(timestampMs)
        elevatorImpulseDetector.noteStep(timestampMs)
        val rv = rotationVector
        val headingDeg = if (rv != null) computeClockwiseDeg(rv) else 0.0
        val headingAccDeg = if (rv != null) headingAccuracyDeg(rv, effectiveCompassStatus()) else 180.0
        val yawRelDeg = currentYawRelDeg(rv)

        val currG = currentGravity
        val poseChanged = if (currG != null) {
            val changed = prevStepGravity?.let { didPoseChange(it, currG) } ?: false
            prevStepGravity = currG.copyOf()
            changed
        } else {
            false
        }

        val step = buildJsonObject {
            put("timestamp_ms", timestampMs)
            put("step_length_m", stepLengthM)
            put("heading_deg", headingDeg)
            put("heading_accuracy_deg", headingAccDeg)
            put("heading_true", false)
            yawRelDeg?.let { put("yaw_rel_deg", it) }
            latestMagFieldUt?.let { put("mag_field_ut", it) }
            put("pose_changed", poseChanged)
        }
        pendingSteps.add(step)
    }

    private fun currentYawRelDeg(rv: FloatArray?): Double? {
        val gameRv = gameRotationVector
        if (gameRv != null) {
            val azimuthRad = computeAzimuthRad(gameRv)
            return correctGameAzimuthDeg(azimuthRad, zaruTracker.cumulativeDriftRad)
        }
        return rv?.let { computeClockwiseDeg(it) }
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
        val entry = radioEntry(
            timestampMs = location.time,
            lon = location.longitude,
            lat = location.latitude,
            accuracyM = location.accuracy,
            hasBearing = location.hasBearing(),
            bearing = location.bearing,
            bearingAccuracyDeg = if (location.hasBearingAccuracy()) location.bearingAccuracyDegrees else null,
            speedMps = if (location.hasSpeed()) location.speed else null,
        ) ?: return
        pendingRadio.add(entry)
    }

    // MARK: - Orientation

    private fun computeAzimuthRad(rv: FloatArray): Float {
        SensorManager.getRotationMatrixFromVector(rotationMatrix, rv)
        SensorManager.getOrientation(rotationMatrix, orientation)
        return orientation[0]
    }

    private fun computeClockwiseDeg(rv: FloatArray): Double =
        clockwiseDegFromAzimuthRad(computeAzimuthRad(rv))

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
            val yawRelDeg = currentYawRelDeg(rv)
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

        val hasBatch = stepsBatch != null || baroBatch != null || radioBatch != null
        val wallNowMs = System.currentTimeMillis()
        val nowMs = maxOf(lastLinAccelTsMs ?: wallNowMs, wallNowMs)
        val pendingMs = pendingElevatorImpulseMs
        val elevatorImpulse = if (pendingMs != null && ElevatorImpulseDetector.isPendingExpired(pendingMs, nowMs)) {
            pendingElevatorImpulseMs = null
            false
        } else if (pendingMs != null && hasBatch) {
            pendingElevatorImpulseMs = null
            true
        } else {
            false
        }

        if (!hasBatch) return

        val payload = buildJsonObject {
            if (stepsBatch != null) put("steps", stepsBatch)
            if (baroBatch != null) put("baro", baroBatch)
            if (radioBatch != null) put("radio", radioBatch)
            if (elevatorImpulse) put("elevator_impulse", true)
        }
        pendingSteps.clear()
        pendingBaro.clear()
        pendingRadio.clear()
        listener.onSensorFlush(payload)
    }

    companion object {
        private const val FLUSH_INTERVAL_MS = 250L
        private const val GRAVITY_MPS2 = 9.80665
        private val EMPTY_FLOAT_ARRAY = FloatArray(0)
        const val MAX_IMU_CHUNKS_PER_FLUSH = 64
        const val POSE_CHANGE_THRESHOLD_RAD = 0.7

        /**
         * Validates Android `Location.bearing` for GNSS course fusion, returning a normalised angle
         * in `[0, 360)` when `hasBearing` is true, `bearing` is finite in `[0, 360]` (normalising
         * `360.0 -> 0.0` per Android `Location.getBearing()` `(0.0, 360.0]`), and either
         * `bearingAccuracyDeg` is available and `<= 45°` or walking speed `speedMps >= 0.5 m/s`.
         */
        fun validBearingDeg(
            hasBearing: Boolean,
            bearing: Float,
            bearingAccuracyDeg: Float?,
            speedMps: Float?,
        ): Double? {
            if (!hasBearing || !bearing.isFinite()) return null
            val rawDeg = bearing.toDouble()
            if (rawDeg < 0.0 || rawDeg > 360.0) return null
            val deg = if (rawDeg == 360.0) 0.0 else rawDeg
            val hasAcc = bearingAccuracyDeg != null && bearingAccuracyDeg.isFinite() && bearingAccuracyDeg >= 0f
            val qualityOk = if (hasAcc) {
                bearingAccuracyDeg <= 45f
            } else {
                speedMps != null && speedMps.isFinite() && speedMps >= 0.5f
            }
            return if (qualityOk) deg else null
        }

        /**
         * Builds a `position.sensors` GNSS radio entry when horizontal accuracy is within `(0, 30] m`,
         * forwarding valid `bearing` as `heading_deg` for `HeadingFilter::observe_gnss_course()`.
         */
        fun radioEntry(
            timestampMs: Long,
            lon: Double,
            lat: Double,
            accuracyM: Float,
            hasBearing: Boolean,
            bearing: Float,
            bearingAccuracyDeg: Float?,
            speedMps: Float?,
        ): JsonObject? {
            if (!accuracyM.isFinite() || accuracyM <= 0f || accuracyM > 30f) return null
            if (!lon.isFinite() || !lat.isFinite()) return null
            val headingDeg = validBearingDeg(hasBearing, bearing, bearingAccuracyDeg, speedMps)
            return buildJsonObject {
                put("timestamp_ms", timestampMs)
                put("lon", lon)
                put("lat", lat)
                put("accuracy_m", accuracyM.toDouble())
                put("source", "gnss_outdoor")
                headingDeg?.let { put("heading_deg", it) }
            }
        }

        /**
         * Applies ZARU drift correction to Android `TYPE_GAME_ROTATION_VECTOR` azimuth.
         *
         * Android `SensorManager.getOrientation` azimuth is clockwise about `-Z`, whereas Android
         * `gyro.z` is CCW about `+Z`. A positive Z bias `+b` causes the game rotation vector to
         * drift CCW, reducing azimuth by `cumulativeDriftRad`, so adding `+cumulativeDriftRad`
         * cancels the drift.
         */
        fun correctGameAzimuthDeg(azimuthRad: Float, cumulativeDriftRad: Double): Double {
            if (!azimuthRad.isFinite()) return 0.0
            val drift = if (cumulativeDriftRad.isFinite()) cumulativeDriftRad else 0.0
            val deg = Math.toDegrees(azimuthRad.toDouble() + drift) % 360.0
            return if (deg < 0.0) deg + 360.0 else deg
        }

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

/**
 * Maps `SensorEvent.timestamp` nanoseconds into Unix epoch milliseconds, preserving true hardware
 * FIFO spacing across batched deliveries, re-anchoring on `> 5 s` wall jumps (NTP/timezone), and
 * auto-detecting OEM HAL clock domains (`elapsedRealtimeNanos`, `CLOCK_MONOTONIC` / `System.nanoTime`,
 * Unix epoch nanos, or arbitrary custom sensor-hub counters) whenever an offset diverges by `> 15 s`.
 */
class EventTimestampMapper(
    private val nowWallMs: () -> Long = { System.currentTimeMillis() },
    private val nowElapsedNanos: () -> Long = { SystemClock.elapsedRealtimeNanos() },
    private val nowMonoNanos: () -> Long = { System.nanoTime() },
) {
    private enum class ClockDomain { ELAPSED_REALTIME, MONOTONIC, UNIX_EPOCH, CUSTOM }

    private var domain: ClockDomain = ClockDomain.ELAPSED_REALTIME
    private var epochOffsetMs: Long? = null

    fun anchor() {
        domain = ClockDomain.ELAPSED_REALTIME
        epochOffsetMs = nowWallMs() - (nowElapsedNanos() / 1_000_000L)
    }

    fun reset() {
        domain = ClockDomain.ELAPSED_REALTIME
        epochOffsetMs = null
    }

    fun eventEpochMs(eventTimestampNanos: Long, lastStreamMs: Long? = null): Long {
        val wallMs = nowWallMs()
        if (eventTimestampNanos <= 0L) {
            return if (lastStreamMs != null && wallMs < lastStreamMs) lastStreamMs else wallMs
        }
        val eventMs = eventTimestampNanos / 1_000_000L
        val elapsedMs = nowElapsedNanos() / 1_000_000L
        val monoMs = nowMonoNanos() / 1_000_000L

        var reanchored = false
        var rawMs: Long = when (domain) {
            ClockDomain.ELAPSED_REALTIME -> {
                val prev = epochOffsetMs
                val need = prev == null || abs(wallMs - (prev + elapsedMs)) > REANCHOR_THRESHOLD_MS
                val off = if (need) {
                    reanchored = true
                    (wallMs - elapsedMs).also { epochOffsetMs = it }
                } else {
                    prev
                }
                off + eventMs
            }
            ClockDomain.MONOTONIC -> {
                val prev = epochOffsetMs
                val need = prev == null || abs(wallMs - (prev + monoMs)) > REANCHOR_THRESHOLD_MS
                val off = if (need) {
                    reanchored = true
                    (wallMs - monoMs).also { epochOffsetMs = it }
                } else {
                    prev
                }
                off + eventMs
            }
            ClockDomain.UNIX_EPOCH -> eventMs
            ClockDomain.CUSTOM -> {
                val off = epochOffsetMs ?: run {
                    reanchored = true
                    (wallMs - eventMs).also { epochOffsetMs = it }
                }
                off + eventMs
            }
        }

        // OEM clock-domain guard: detect mismatched HAL timestamp bases (> 15 s from wall clock).
        if (abs(rawMs - wallMs) > DOMAIN_MISMATCH_THRESHOLD_MS) {
            reanchored = true
            val monoOff = wallMs - monoMs
            val elapsedOff = wallMs - elapsedMs
            when {
                abs(eventMs - wallMs) <= DOMAIN_MISMATCH_THRESHOLD_MS -> {
                    domain = ClockDomain.UNIX_EPOCH
                    epochOffsetMs = 0L
                    rawMs = eventMs
                }
                abs((monoOff + eventMs) - wallMs) <= DOMAIN_MISMATCH_THRESHOLD_MS -> {
                    domain = ClockDomain.MONOTONIC
                    epochOffsetMs = monoOff
                    rawMs = monoOff + eventMs
                }
                abs((elapsedOff + eventMs) - wallMs) <= DOMAIN_MISMATCH_THRESHOLD_MS -> {
                    domain = ClockDomain.ELAPSED_REALTIME
                    epochOffsetMs = elapsedOff
                    rawMs = elapsedOff + eventMs
                }
                else -> {
                    domain = ClockDomain.CUSTOM
                    val customOff = wallMs - eventMs
                    epochOffsetMs = customOff
                    rawMs = wallMs
                }
            }
        }

        return if (!reanchored && lastStreamMs != null && rawMs < lastStreamMs) lastStreamMs else rawMs
    }

    companion object {
        const val REANCHOR_THRESHOLD_MS = 5_000L
        const val DOMAIN_MISMATCH_THRESHOLD_MS = 15_000L
    }
}

/**
 * Gravity-projected vertical linear-acceleration peak step detector with Weinberg stride length
 * estimation (`K * (a_max - a_min)^0.25`, `K = 0.48`, clamped to `[0.35, 1.20] m`).
 */
class AccelPeakStepDetector {
    data class DetectedStep(val timestampMs: Long, val stepLengthM: Double)

    private enum class State { SEEKING_PEAK, IN_PEAK, SEEKING_VALLEY }

    private var state = State.SEEKING_PEAK
    var adaptiveThreshold: Double = DEFAULT_THRESHOLD_MPS2
        private set
    private var peakVal = 0.0
    private var peakTsMs = 0L
    private var valleyVal = 0.0
    private var lastStepTsMs: Long? = null
    private var lastSampleTsMs: Long? = null

    fun reset() {
        state = State.SEEKING_PEAK
        adaptiveThreshold = DEFAULT_THRESHOLD_MPS2
        peakVal = 0.0
        peakTsMs = 0L
        valleyVal = 0.0
        lastStepTsMs = null
        lastSampleTsMs = null
    }

    fun onSample(timestampMs: Long, verticalLinAccelMps2: Double): DetectedStep? {
        if (!verticalLinAccelMps2.isFinite()) return null
        val prevSample = lastSampleTsMs
        lastSampleTsMs = timestampMs
        val prevStepForDecay = lastStepTsMs
        if (prevStepForDecay != null &&
            timestampMs - prevStepForDecay > THRESHOLD_DECAY_IDLE_MS &&
            adaptiveThreshold > DEFAULT_THRESHOLD_MPS2
        ) {
            val dtMs = if (prevSample != null) (timestampMs - prevSample).coerceIn(0L, 1_000L) else 20L
            val decay = (dtMs / THRESHOLD_DECAY_TAU_MS).coerceAtMost(1.0)
            adaptiveThreshold = (adaptiveThreshold + decay * (DEFAULT_THRESHOLD_MPS2 - adaptiveThreshold))
                .coerceAtLeast(DEFAULT_THRESHOLD_MPS2)
        }
        val a = verticalLinAccelMps2

        when (state) {
            State.SEEKING_PEAK -> {
                if (a >= adaptiveThreshold) {
                    state = State.IN_PEAK
                    peakVal = a
                    peakTsMs = timestampMs
                }
            }
            State.IN_PEAK -> {
                if (timestampMs - peakTsMs > MAX_PEAK_VALLEY_WINDOW_MS) {
                    state = State.SEEKING_PEAK
                    return null
                }
                if (a > peakVal) {
                    peakVal = a
                    peakTsMs = timestampMs
                } else if (peakVal - a >= PEAK_DROP_HYSTERESIS_MPS2) {
                    state = State.SEEKING_VALLEY
                    valleyVal = a
                }
            }
            State.SEEKING_VALLEY -> {
                if (timestampMs - peakTsMs > MAX_PEAK_VALLEY_WINDOW_MS) {
                    state = State.SEEKING_PEAK
                    if (a >= adaptiveThreshold) {
                        state = State.IN_PEAK
                        peakVal = a
                        peakTsMs = timestampMs
                    }
                    return null
                }
                if (a > peakVal) {
                    // Secondary higher peak before crossing valley: keep tracking the true peak.
                    state = State.IN_PEAK
                    peakVal = a
                    peakTsMs = timestampMs
                    return null
                }
                if (a < valleyVal) {
                    valleyVal = a
                    return null
                }
                val span = peakVal - valleyVal
                val valleyConfirmed = a >= valleyVal + VALLEY_RISE_HYSTERESIS_MPS2 &&
                    span >= adaptiveThreshold &&
                    valleyVal <= 0.0
                if (valleyConfirmed) {
                    state = State.SEEKING_PEAK
                    val prevStep = lastStepTsMs
                    if (prevStep != null && timestampMs - prevStep < MIN_STEP_INTERVAL_MS) {
                        return null
                    }
                    lastStepTsMs = timestampMs
                    val strideM = weinbergStrideM(peakVal, valleyVal)
                    adaptiveThreshold = (0.85 * adaptiveThreshold + 0.15 * (0.45 * peakVal))
                        .coerceIn(MIN_THRESHOLD_MPS2, MAX_THRESHOLD_MPS2)
                    return DetectedStep(timestampMs = timestampMs, stepLengthM = strideM)
                }
            }
        }
        return null
    }

    companion object {
        const val MIN_THRESHOLD_MPS2 = 1.0
        const val MAX_THRESHOLD_MPS2 = 2.0
        const val DEFAULT_THRESHOLD_MPS2 = 1.2
        const val MIN_STEP_INTERVAL_MS = 280L
        const val MAX_PEAK_VALLEY_WINDOW_MS = 750L
        const val THRESHOLD_DECAY_IDLE_MS = 2_000L
        private const val THRESHOLD_DECAY_TAU_MS = 500.0
        const val WEINBERG_K = 0.48
        const val MIN_STRIDE_M = 0.35
        const val MAX_STRIDE_M = 1.20
        private const val PEAK_DROP_HYSTERESIS_MPS2 = 0.15
        private const val VALLEY_RISE_HYSTERESIS_MPS2 = 0.15

        fun weinbergStrideM(aMaxMps2: Double, aMinMps2: Double): Double {
            val diff = (aMaxMps2 - aMinMps2).coerceAtLeast(0.0)
            if (diff <= 0.0 || !diff.isFinite()) return MIN_STRIDE_M
            return (WEINBERG_K * diff.pow(0.25)).coerceIn(MIN_STRIDE_M, MAX_STRIDE_M)
        }
    }
}

/**
 * Coordinates `TYPE_LINEAR_ACCELERATION` peak stepping with `TYPE_STEP_DETECTOR` fallback:
 * once any valid `TYPE_LINEAR_ACCELERATION` sample has arrived, `TYPE_STEP_DETECTOR` events
 * are suppressed to guarantee zero double-counting while still falling back automatically on
 * devices lacking `TYPE_LINEAR_ACCELERATION`.
 */
class StepSourceCoordinator(
    private val peakDetector: AccelPeakStepDetector = AccelPeakStepDetector(),
) {
    var linearAccelActive: Boolean = false
        private set

    fun reset() {
        linearAccelActive = false
        peakDetector.reset()
    }

    fun onLinearAccelSample(
        timestampMs: Long,
        verticalLinAccelMps2: Double,
    ): AccelPeakStepDetector.DetectedStep? {
        if (!verticalLinAccelMps2.isFinite()) return null
        linearAccelActive = true
        return peakDetector.onSample(timestampMs, verticalLinAccelMps2)
    }

    fun onHardwareStepDetector(timestampMs: Long): AccelPeakStepDetector.DetectedStep? {
        if (linearAccelActive) return null
        return AccelPeakStepDetector.DetectedStep(timestampMs, DEFAULT_STEP_LENGTH_M)
    }

    companion object {
        const val DEFAULT_STEP_LENGTH_M = 0.7
    }
}

/**
 * Zero-Angular-Rate Update (ZARU) tracker for stationary 3-axis body-frame gyro bias estimation.
 *
 * Tracks stationary windows (`||ω|| < 0.03 rad/s` sustained for `>= 1.5 s` with zero steps in the
 * last `1.5 s` and no sample gaps `> 250 ms`), learns deterministic body-frame bias `(bx, by, bz)`
 * via gentle EMA clamped to `±0.02 rad/s` per axis, and projects it onto Android's upward gravity
 * vector (`u_up = +g_hat`) to integrate world-vertical CCW `cumulativeDriftRad`.
 */
class ZaruBiasTracker {
    var biasXRadS: Double = 0.0
        private set
    var biasYRadS: Double = 0.0
        private set
    var biasZRadS: Double = 0.0
        private set
    var cumulativeDriftRad: Double = 0.0
        private set

    private var lastTimestampMs: Long? = null
    private var stationarySinceMs: Long? = null
    private var lastStepMs: Long? = null

    fun reset() {
        biasXRadS = 0.0
        biasYRadS = 0.0
        biasZRadS = 0.0
        cumulativeDriftRad = 0.0
        lastTimestampMs = null
        stationarySinceMs = null
        lastStepMs = null
    }

    fun noteStep(timestampMs: Long) {
        val prev = lastStepMs
        lastStepMs = if (prev == null) timestampMs else maxOf(prev, timestampMs)
        stationarySinceMs = null
    }

    fun update(
        timestampMs: Long,
        gx: Double,
        gy: Double,
        gz: Double,
        gravX: Double,
        gravY: Double,
        gravZ: Double,
    ): Double {
        if (!gx.isFinite() || !gy.isFinite() || !gz.isFinite() ||
            !gravX.isFinite() || !gravY.isFinite() || !gravZ.isFinite()
        ) {
            stationarySinceMs = null
            return cumulativeDriftRad
        }
        val gNorm = sqrt(gravX * gravX + gravY * gravY + gravZ * gravZ)
        if (!gNorm.isFinite() || gNorm <= 1e-6) {
            stationarySinceMs = null
            return cumulativeDriftRad
        }

        var gapOk = true
        val prev = lastTimestampMs
        if (prev != null) {
            val dtMs = timestampMs - prev
            if (dtMs <= 0L) {
                stationarySinceMs = null
                return cumulativeDriftRad
            }
            if (dtMs > MAX_SAMPLE_GAP_MS) {
                stationarySinceMs = null
                gapOk = false
            }
            val dtS = (dtMs / 1000.0).coerceAtMost(1.0)
            // Android TYPE_GRAVITY points UP, so world-up unit vector is +g_hat.
            val driftRateRadS = (biasXRadS * gravX + biasYRadS * gravY + biasZRadS * gravZ) / gNorm
            cumulativeDriftRad += driftRateRadS * dtS
        }
        lastTimestampMs = timestampMs

        val omegaNorm = sqrt(gx * gx + gy * gy + gz * gz)
        val lastStep = lastStepMs
        val stepQuiet = lastStep == null || (timestampMs - lastStep) >= STEP_QUIET_WINDOW_MS
        if (gapOk && omegaNorm < STATIONARY_OMEGA_THRESHOLD_RAD_S && stepQuiet) {
            val since = stationarySinceMs
            if (since != null) {
                if (timestampMs - since >= STATIONARY_MIN_DURATION_MS) {
                    biasXRadS = (biasXRadS + EMA_ALPHA * (gx - biasXRadS)).coerceIn(-MAX_BIAS_RAD_S, MAX_BIAS_RAD_S)
                    biasYRadS = (biasYRadS + EMA_ALPHA * (gy - biasYRadS)).coerceIn(-MAX_BIAS_RAD_S, MAX_BIAS_RAD_S)
                    biasZRadS = (biasZRadS + EMA_ALPHA * (gz - biasZRadS)).coerceIn(-MAX_BIAS_RAD_S, MAX_BIAS_RAD_S)
                }
            } else {
                stationarySinceMs = timestampMs
            }
        } else {
            stationarySinceMs = null
        }
        return cumulativeDriftRad
    }

    companion object {
        const val STATIONARY_OMEGA_THRESHOLD_RAD_S = 0.03
        const val STATIONARY_MIN_DURATION_MS = 1_500L
        const val STEP_QUIET_WINDOW_MS = 1_500L
        const val MAX_SAMPLE_GAP_MS = 250L
        const val MAX_BIAS_RAD_S = 0.02
        const val EMA_ALPHA = 0.02
    }
}

/**
 * Detects sustained smooth vertical acceleration pulses from elevator start/stop
 * (`|filtered| in [0.30, 2.50] m/s²` sustained for `>= 400 ms` with no walking steps
 * in the last `1 000 ms`, firing once per pulse with a `1 500 ms` cooldown).
 */
class ElevatorImpulseDetector {
    var filteredMps2: Double = 0.0
        private set

    private var lastTimestampMs: Long? = null
    private var sustainedSinceMs: Long? = null
    private var sustainedSign: Int = 0
    private var lastStepMs: Long? = null
    private var lastTriggerMs: Long? = null

    fun reset() {
        filteredMps2 = 0.0
        lastTimestampMs = null
        sustainedSinceMs = null
        sustainedSign = 0
        lastStepMs = null
        lastTriggerMs = null
    }

    fun noteStep(timestampMs: Long) {
        val prev = lastStepMs
        lastStepMs = if (prev == null) timestampMs else maxOf(prev, timestampMs)
        sustainedSinceMs = null
        sustainedSign = 0
    }

    fun update(timestampMs: Long, verticalLinAccelMps2: Double): Boolean {
        if (!verticalLinAccelMps2.isFinite()) {
            sustainedSinceMs = null
            sustainedSign = 0
            return false
        }
        val prev = lastTimestampMs
        if (prev == null) {
            lastTimestampMs = timestampMs
            filteredMps2 = 0.0
            return false
        }
        val dtMs = timestampMs - prev
        if (dtMs <= 0L) return false
        if (dtMs > MAX_SAMPLE_GAP_MS) {
            lastTimestampMs = timestampMs
            filteredMps2 = 0.0
            sustainedSinceMs = null
            sustainedSign = 0
            return false
        }
        lastTimestampMs = timestampMs

        val alpha = dtMs.toDouble() / (FILTER_TAU_MS + dtMs.toDouble())
        filteredMps2 += alpha * (verticalLinAccelMps2 - filteredMps2)

        val lastStep = lastStepMs
        val stepQuiet = lastStep == null || (timestampMs - lastStep) >= STEP_QUIET_WINDOW_MS
        val lastTrigger = lastTriggerMs
        val inCooldown = lastTrigger != null && (timestampMs - lastTrigger) < COOLDOWN_MS
        val mag = abs(filteredMps2)
        val sign = if (filteredMps2 >= 0.0) 1 else -1

        if (stepQuiet && !inCooldown && mag >= MIN_ACCEL_MPS2 && mag <= MAX_ACCEL_MPS2) {
            if (sustainedSign == sign) {
                val since = sustainedSinceMs
                if (since != null) {
                    if (timestampMs - since >= MIN_SUSTAINED_MS) {
                        lastTriggerMs = timestampMs
                        sustainedSinceMs = null
                        sustainedSign = 0
                        return true
                    }
                } else {
                    sustainedSinceMs = timestampMs
                }
            } else {
                sustainedSign = sign
                sustainedSinceMs = timestampMs
            }
        } else {
            sustainedSinceMs = null
            sustainedSign = 0
        }
        return false
    }

    companion object {
        const val FILTER_TAU_MS = 250.0
        const val MIN_ACCEL_MPS2 = 0.30
        const val MAX_ACCEL_MPS2 = 2.50
        const val MIN_SUSTAINED_MS = 400L
        const val STEP_QUIET_WINDOW_MS = 1_000L
        const val COOLDOWN_MS = 1_500L
        const val MAX_SAMPLE_GAP_MS = 250L
        const val PENDING_TTL_MS = 5_000L

        fun isPendingExpired(pendingMs: Long, nowMs: Long): Boolean =
            (nowMs - pendingMs) > PENDING_TTL_MS
    }
}
