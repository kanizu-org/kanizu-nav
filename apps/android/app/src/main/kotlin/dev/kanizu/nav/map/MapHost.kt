package dev.kanizu.nav.map

import android.content.ComponentCallbacks2
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.view.Choreographer
import android.view.Surface
import android.view.SurfaceHolder
import dev.kanizu.nav.core.FrameBuffer
import dev.kanizu.nav.core.JsonCaller
import dev.kanizu.nav.core.KnzException
import dev.kanizu.nav.core.KnzMap
import dev.kanizu.nav.core.MapFrame
import dev.kanizu.nav.core.Viewport
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * Target refresh rate and SurfaceFlinger compatibility hint for `Surface.setFrameRate`.
 */
internal data class FrameRateSpec(
    val hz: Float,
    val compatibility: Int,
)

/**
 * Selects the Android `Surface.setFrameRate` parameters for [pacing] and [thermalTier].
 *
 * - `PACING_FULL` (gestures/animations): capped at `60 Hz` at `Nominal`/`Fair` (never uncapped
 *   `120 Hz` for 3D map navigation) and `30 Hz` at `Serious`/`Critical`, using
 *   `FRAME_RATE_COMPATIBILITY_DEFAULT`.
 * - `PACING_SLOW` (walking cruise / chevrons): `30 Hz` at `Nominal`, `20 Hz` at `Fair`, and
 *   `15 Hz` at `Serious`/`Critical`, using `FRAME_RATE_COMPATIBILITY_FIXED_SOURCE` so LTPO panels
 *   lock cleanly onto exact cruise rates without hunting.
 */
@Suppress("InlinedApi")
internal fun surfaceFrameRateSpec(pacing: Int, thermalTier: Int): FrameRateSpec {
    val tier = thermalTier.coerceIn(ThermalLadder.TIER_NOMINAL, ThermalLadder.TIER_CRITICAL)
    return when (pacing) {
        MapFrame.PACING_SLOW -> {
            val hz = when (tier) {
                ThermalLadder.TIER_NOMINAL -> 30f
                ThermalLadder.TIER_FAIR -> 20f
                else -> 15f
            }
            FrameRateSpec(
                hz = hz,
                compatibility = Surface.FRAME_RATE_COMPATIBILITY_FIXED_SOURCE,
            )
        }
        MapFrame.PACING_FULL -> {
            val hz = when (tier) {
                ThermalLadder.TIER_NOMINAL,
                ThermalLadder.TIER_FAIR,
                -> 60f
                else -> 30f
            }
            FrameRateSpec(
                hz = hz,
                compatibility = Surface.FRAME_RATE_COMPATIBILITY_DEFAULT,
            )
        }
        else -> FrameRateSpec(
            hz = 0f,
            compatibility = Surface.FRAME_RATE_COMPATIBILITY_DEFAULT,
        )
    }
}

internal fun slowFrameDelayMs(thermalTier: Int): Long = when (thermalTier.coerceIn(ThermalLadder.TIER_NOMINAL, ThermalLadder.TIER_CRITICAL)) {
    ThermalLadder.TIER_NOMINAL -> 28L
    ThermalLadder.TIER_FAIR -> 45L
    else -> 62L
}

/**
 * Maps an Android `ComponentCallbacks2.TRIM_MEMORY_*` level to `map.trim_memory`'s
 * `"background"` or `"critical"` level (or `null` when no GPU trim is warranted).
 */
@Suppress("DEPRECATION")
internal fun trimMemoryLevelFor(androidLevel: Int): String? = when (androidLevel) {
    ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL,
    ComponentCallbacks2.TRIM_MEMORY_MODERATE,
    ComponentCallbacks2.TRIM_MEMORY_COMPLETE,
    -> "critical"
    ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN,
    ComponentCallbacks2.TRIM_MEMORY_BACKGROUND,
    -> "background"
    else -> null
}

/**
 * After a map's first attach, whose viewport framed the whole station: the controller's [opening] view if it shows
 * one, else the station framed once more, now clear of the controls sent since.
 */
internal fun showOpeningView(map: JsonCaller, opening: () -> Boolean) {
    if (!opening()) runCatching { map.call("map.frame_station", "") }
}

/**
 * Synchronized lifecycle gate shared by the UI thread and render thread inside [MapHost].
 *
 * Prevents Android 16 Vulkan `vkAcquireNextImageKHR()` crashes and `Surface.setFrameRate()` races
 * by serializing `paused`, `hasSurface`, `attached`, `scheduled`, and cached frame-rate state
 * under a single [lock].
 */
internal class SurfaceRenderGate(val lock: Any = Any()) {
    @Volatile var isPaused: Boolean = false
        private set
    @Volatile var isAttached: Boolean = false
        private set

    var hasSurface: Boolean = false
        private set
    var isScheduled: Boolean = false
        private set
    var appliedFrameRate: Float = -1f
        private set
    var appliedCompatibility: Int = -1
        private set

    fun canAttach(): Boolean = synchronized(lock) { !isPaused && hasSurface && !isAttached }

    /**
     * Cancels scheduled callbacks BEFORE taking [lock] (so teardown can never deadlock against
     * an in-flight render frame), then marks paused under [lock].
     */
    fun <T> beginPause(cancelScheduled: () -> Unit, underLock: () -> T): T {
        cancelScheduled()
        return synchronized(lock) {
            isPaused = true
            isScheduled = false
            underLock()
        }
    }

    /**
     * Cancels scheduled callbacks BEFORE taking [lock], then clears surface/attached/rate state
     * under [lock] so any in-flight `drawFrame` or `setFrameRate` finishes before detach.
     */
    fun <T> beginSurfaceDestroyed(cancelScheduled: () -> Unit, underLock: () -> T): T {
        cancelScheduled()
        return synchronized(lock) {
            hasSurface = false
            isAttached = false
            isScheduled = false
            resetFrameRateLocked()
            underLock()
        }
    }

    /** Clears paused under [lock] and returns true when a valid surface is waiting for attach. */
    fun onResumeLocked(): Boolean {
        isPaused = false
        return hasSurface && !isAttached
    }

    fun onSurfaceAvailableLocked() {
        hasSurface = true
        resetFrameRateLocked()
    }

    fun onAttachedLocked() {
        isAttached = true
    }

    fun onDetachedLocked() {
        isAttached = false
        resetFrameRateLocked()
    }

    /** Marks the swapchain detached after `SURFACE_LOST`; returns true only if safe to re-attach now. */
    fun onSurfaceLostLocked(): Boolean {
        isAttached = false
        resetFrameRateLocked()
        return !isPaused && hasSurface
    }

    fun onMapReplacedLocked() {
        isAttached = false
        resetFrameRateLocked()
    }

    fun resetFrameRateLocked() {
        appliedFrameRate = -1f
        appliedCompatibility = -1
    }

    fun clearScheduledLocked() {
        isScheduled = false
    }

    /** Returns true if a frame callback should be posted to Choreographer. */
    fun trySchedule(): Boolean = synchronized(lock) {
        if (isPaused || isScheduled) return false
        isScheduled = true
        true
    }

    /** Returns true if a delayed slow-pacing callback should be posted to Choreographer. */
    fun tryScheduleDelayed(): Boolean = synchronized(lock) {
        if (isPaused || !hasSurface || !isAttached) return false
        isScheduled = true
        true
    }

    /** Marks the fired callback unscheduled and returns true iff rendering is permitted now. */
    fun consumeScheduledAndCanRenderLocked(): Boolean {
        isScheduled = false
        return !isPaused && hasSurface && isAttached
    }

    /**
     * Applies [spec] under [lock] so `Surface.setFrameRate` can never race `surfaceDestroyed()`.
     * Returns true iff [apply] was invoked and succeeded.
     */
    fun tryApplyFrameRate(spec: FrameRateSpec, apply: (FrameRateSpec) -> Boolean): Boolean = synchronized(lock) {
        if (isPaused || !hasSurface) return false
        if (spec.hz == appliedFrameRate && spec.compatibility == appliedCompatibility) return false
        val applied = apply(spec)
        if (applied) {
            appliedFrameRate = spec.hz
            appliedCompatibility = spec.compatibility
        }
        applied
    }
}

/**
 * Binds a [KnzMap] to a SurfaceView's surface and drives its frames.
 *
 * Threads:
 * - The UI thread owns the surface: attach in `surfaceChanged`, detach in
 *   `surfaceDestroyed` (synchronous: the GPU is idle and the window released
 *   before the callback returns), suspend in `onPause`, and swapping or
 *   freeing the map. Gestures are sent from it too.
 * - A render thread runs a Choreographer of its own and calls
 *   `knz_map_render_frame`, paced by what the frame reports: every vsync while
 *   something animates, 30 fps while route chevrons flow, nothing when idle
 *   until [requestRender].
 *
 * [lock] is held around each frame, `Surface.setFrameRate`, taking the map away,
 * and `paused` / `surface` teardown so neither a frame nor a frame-rate hint can
 * race a destroyed Vulkan surface or freed map.
 */
class MapHost : SurfaceHolder.Callback {
    private val thread = HandlerThread("knz-render").apply { start() }
    private val handler = Handler(thread.looper)
    private val gate = SurfaceRenderGate()
    private val lock = gate.lock
    private val frameBuffer = FrameBuffer(MAX_LABELS)

    @Volatile private var map: KnzMap? = null
    @Volatile private var thermalTier = ThermalLadder.TIER_NOMINAL

    // UI thread (surface is read under [lock] on the render thread for drawFrame / setFrameRate)
    private val mainHandler = Handler(Looper.getMainLooper())
    @Volatile private var surface: Surface? = null
    private var widthPx = 0
    private var heightPx = 0
    private var viewWidthPx = 0
    private var viewHeightPx = 0
    /** The map last framed on its first attach: a map shows the whole station when it first appears, or [onFirstAttach]'s view. */
    private var framed: KnzMap? = null
    private var padding = floatArrayOf(0f, 0f, 0f, 0f)
    /** Set by the first [setPadding]. No surface is attached before: the first viewport frames the station, and must know what covers it. */
    private var paddingKnown = false
    /** The `map.set_obstacles` payload for the controls floating over the map ([obstaclesJson]), and the one the map has. */
    private var obstacles = obstaclesJson(emptyList(), 1f)
    private var sentObstacles: String? = null
    private var pipPayload = "{\"enabled\":false}"
    private var sentPip: String? = null
    /** The map's reply to [sentPip], handed back when the same payload comes again. */
    private var lastPipReply: String? = null
    private var sentThermalTier = -1
    var density = 1f
    /** Sticky Vulkan -> GLES fallback preferences, set by [dev.kanizu.nav.StationViewModel]. */
    var backendPrefs: GpuBackendPrefs? = null
    /** Called on the UI thread when the thermal ladder updates the native render scale cap (`<= 2.0x`). */
    var onRenderScaleCapChanged: (Float) -> Unit = {}

    val renderScaleCap: Float
        get() = ThermalLadder.scaleCapForTier(thermalTier)

    // Render thread (choreographer is also read safely on UI thread to remove callbacks)
    @Volatile private var choreographer: Choreographer? = null
    private var lastFrameNanos = 0L
    private val labelFader = LabelFader()
    private val frameCallback = Choreographer.FrameCallback { nanos ->
        drawFrame(nanos)
    }
    private val scheduleRunnable = Runnable { schedule() }
    private val cancelRunnable = Runnable {
        choreographer?.removeFrameCallback(frameCallback)
        synchronized(lock) {
            gate.clearScheduledLocked()
        }
        lastFrameNanos = 0L
    }

    private val _frames = MutableStateFlow<MapFrame?>(null)

    /** The latest frame's labels and position, for the overlay. Updated from the render thread. */
    val frames: StateFlow<MapFrame?> = _frames.asStateFlow()

    /**
     * Called on the UI thread when the map cannot draw: attaching a surface
     * failed (no usable GPU, a refused viewport), or the meshes the library
     * decodes and uploads after an attach could not be built. With the map
     * that failed: by then [setMap] may have replaced it.
     */
    var onError: (KnzException, KnzMap) -> Unit = { _, _ -> }

    /** Called on the UI thread when the map's size or the room the chrome and the sheet leave changed after the first attach. */
    var onViewportChanged: () -> Unit = {}

    /**
     * Called on the UI thread after a map's first attach, which framed the whole station: true when the map's
     * controller showed its opening view instead. Not called again for that map.
     */
    var onFirstAttach: (KnzMap) -> Boolean = { false }

    /** Called on the UI thread when a two-finger twist changes camera azimuth by `dAzimuthRad`. */
    var onAzimuthDelta: (Float) -> Unit = {}

    init {
        handler.post { choreographer = Choreographer.getInstance() }
    }

    /** Replaces the map (on a package switch); the old one is detached and freed here. UI thread. */
    fun setMap(next: KnzMap?) {
        val old: KnzMap?
        val isPaused: Boolean
        val currentSurface: Surface?
        synchronized(lock) {
            old = map
            map = next
            gate.onMapReplacedLocked()
            isPaused = gate.isPaused
            currentSurface = surface
        }
        old?.close()
        if (isPaused) {
            next?.setSuspended(true)
        }
        if (framed === old) framed = null
        sentObstacles = null
        sendObstacles()
        sentPip = null
        lastPipReply = null
        sendPip()
        sentThermalTier = -1
        sendThermalTier()
        _frames.value = null
        handler.post { labelFader.reset() }
        if (!gate.isPaused) {
            currentSurface?.takeIf { it.isValid && widthPx > 0 && heightPx > 0 }?.let { attach(it) }
            requestRender()
        }
    }

    /** Updates the native view size in physical display pixels so scaled backing stores keep exact dp coordinates. UI thread. */
    fun setViewSizePx(width: Int, height: Int) {
        if (width <= 0 || height <= 0) return
        viewWidthPx = width
        viewHeightPx = height
    }

    /**
     * Applies OS thermal ladder tier (`0..=3`, never toggles MSAA at runtime) and updates
     * the Gem #8 native backing-store scale cap (`2.0x` -> `1.75x` -> `1.5x` -> `1.25x`).
     */
    fun setThermalTier(tier: Int) {
        val clamped = tier.coerceIn(ThermalLadder.TIER_NOMINAL, ThermalLadder.TIER_CRITICAL)
        if (clamped == thermalTier && sentThermalTier == clamped) return
        thermalTier = clamped
        val apply = {
            sendThermalTier()
            onRenderScaleCapChanged(ThermalLadder.scaleCapForTier(clamped))
        }
        if (Looper.myLooper() == Looper.getMainLooper()) {
            apply()
        } else {
            mainHandler.post(apply)
        }
    }

    private fun sendThermalTier() {
        val m = map ?: return
        val tier = thermalTier
        if (tier == sentThermalTier) return
        runCatching { m.call("map.set_thermal_tier", """{"tier":$tier}""") }
            .onSuccess {
                sentThermalTier = tier
                requestRender()
            }
            .onFailure { Log.w(TAG, "set_thermal_tier", it) }
    }

    /** Clears sticky Vulkan -> GLES fallback and re-attaches on auto backend. UI thread. */
    fun resetGpuBackendFallback() {
        backendPrefs?.resetFallback()
        val m = map ?: return
        runCatching { m.call("map.recover", """{"backend":"auto"}""") }
        val currentSurface = synchronized(lock) {
            gate.onDetachedLocked()
            surface
        }
        if (!gate.isPaused) {
            currentSurface?.takeIf { it.isValid && widthPx > 0 && heightPx > 0 }?.let { attach(it) }
            requestRender()
        }
    }

    /**
     * The controls floating over the map, as [obstaclesJson] gives them: no label is drawn under one, and framing keeps
     * clear of them. UI thread.
     */
    fun setObstacles(payload: String) {
        if (payload == obstacles) return
        obstacles = payload
        if (sendObstacles() && gate.isAttached) onViewportChanged()
    }

    /**
     * Configures the live 3D cutaway PiP (`map.set_pip`). Returns the map's JSON reply, the cached one when the
     * payload is unchanged (as iOS and Web do), or null without a map or on failure. UI thread.
     */
    fun setPip(payload: String): String? {
        pipPayload = payload
        return sendPip()
    }

    private fun sendPip(): String? {
        val m = map ?: return null
        if (pipPayload == sentPip) return lastPipReply
        return runCatching { m.call("map.set_pip", pipPayload) }
            .onSuccess {
                sentPip = pipPayload
                lastPipReply = it
                requestRender()
            }
            .onFailure { Log.w(TAG, "set_pip", it) }
            .getOrNull()
    }

    /** Hands the map the obstacles it does not have yet; true when that changed them. */
    private fun sendObstacles(): Boolean {
        val m = map ?: return false
        if (obstacles == sentObstacles) return false
        return runCatching { m.call("map.set_obstacles", obstacles) }
            .onSuccess {
                sentObstacles = obstacles
                requestRender()
            }
            .onFailure { Log.w(TAG, "set_obstacles", it) }
            .isSuccess
    }

    /** The points the chrome and the sheet cover at each edge; framing fits the rest. UI thread. */
    fun setPadding(top: Float, right: Float, bottom: Float, left: Float) {
        val next = floatArrayOf(top, right, bottom, left)
        if (paddingKnown && next.contentEquals(padding)) return
        padding = next
        if (gate.isAttached) {
            if (!gate.isPaused) updateViewport()
        } else if (!paddingKnown) {
            paddingKnown = true
            if (!gate.isPaused) {
                surface?.takeIf { it.isValid && widthPx > 0 && heightPx > 0 }?.let { attach(it) }
                requestRender()
            }
        }
    }

    private fun updateViewport() {
        runCatching { map?.setViewport(viewport()) }
            .onSuccess {
                requestRender()
                onViewportChanged()
            }
            .onFailure { Log.w(TAG, "set_viewport", it) }
    }

    fun gesture(cxPt: Float, cyPt: Float, panDxPt: Float, panDyPt: Float, zoom: Float, dAzimuthRad: Float, dTiltRad: Float) {
        map?.gesture(cxPt, cyPt, panDxPt, panDyPt, zoom, dAzimuthRad, dTiltRad)
        if (dAzimuthRad.isFinite() && dAzimuthRad != 0f) onAzimuthDelta(dAzimuthRad)
        requestRender()
    }

    /** Finalises a tilt gesture, snapping pitch < 8° cleanly back to exact 2D ortho. */
    fun endTiltGesture() {
        runCatching { map?.call("map.gesture_end", "") }
        requestRender()
    }

    /** Wakes the frame loop after anything that may change the picture. Any thread. */
    fun requestRender() {
        if (gate.isPaused) return
        handler.post(scheduleRunnable)
    }

    private fun cancelPendingFrames() {
        handler.removeCallbacks(scheduleRunnable)
        choreographer?.let { ch ->
            runCatching { ch.removeFrameCallback(frameCallback) }
        }
        handler.post(cancelRunnable)
    }

    /** Activity.onPause: cancels scheduled frames, halts rendering, and returns once the GPU is idle. */
    fun onPause() {
        val m = gate.beginPause(cancelScheduled = ::cancelPendingFrames) { map }
        m?.setSuspended(true)
    }

    /**
     * Releases offscreen GPU targets (`"background"`) or also evicts non-active 3D floor meshes
     * (`"critical"`) via `map.trim_memory`. Best-effort; safe when no map is attached. UI thread.
     */
    fun trimMemory(level: String) {
        val m = synchronized(lock) { map } ?: return
        if (m.isClosed) return
        runCatching { m.call("map.trim_memory", """{"level":"$level"}""") }
            .onFailure { Log.w(TAG, "trim_memory($level)", it) }
    }

    fun onResume() {
        handler.removeCallbacks(cancelRunnable)
        val m: KnzMap?
        val currentSurface: Surface?
        val needsAttach: Boolean
        synchronized(lock) {
            needsAttach = gate.onResumeLocked()
            m = map
            currentSurface = surface
        }
        m?.setSuspended(false)
        if (needsAttach) {
            currentSurface?.takeIf { it.isValid && widthPx > 0 && heightPx > 0 }?.let { attach(it) }
        } else if (gate.isAttached && widthPx > 0 && heightPx > 0) {
            updateViewport()
        }
        requestRender()
    }

    /** Frees the map and stops the render thread. UI thread, once. */
    fun release() {
        cancelPendingFrames()
        setMap(null)
        thread.quitSafely()
        thread.join(1_000)
    }

    // ── SurfaceHolder.Callback (UI thread) ───────────────────────────────

    override fun surfaceCreated(holder: SurfaceHolder) {
        synchronized(lock) {
            surface = holder.surface
            gate.onSurfaceAvailableLocked()
        }
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
        val wasAttached: Boolean
        synchronized(lock) {
            surface = holder.surface
            widthPx = width
            heightPx = height
            gate.onSurfaceAvailableLocked()
            wasAttached = gate.isAttached
        }
        if (!wasAttached) {
            attach(holder.surface)
        } else if (!gate.isPaused) {
            updateViewport()
        }
        if (!gate.isPaused) requestRender()
    }

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        // Cancel scheduled frames and drain any in-flight drawFrame / setFrameRate BEFORE
        // detaching the swapchain: Android frees the native window as soon as this returns.
        val m = gate.beginSurfaceDestroyed(cancelScheduled = ::cancelPendingFrames) {
            surface = null
            map
        }
        m?.detach()
    }

    private fun attach(surface: Surface) {
        if (gate.isPaused || !paddingKnown || widthPx <= 0 || heightPx <= 0) return
        val m = map ?: return
        synchronized(lock) {
            gate.resetFrameRateLocked()
        }
        if (backendPrefs?.preferGles == true) {
            runCatching { m.call("map.set_backend", """{"backend":"gles"}""") }
        }
        try {
            attachAndConfigure(m, surface)
        } catch (e: KnzException) {
            if (backendPrefs?.recordAttachFailure(e.code) == true) {
                Log.w(TAG, "Vulkan attach failed (${e.code}); persisting sticky GLES fallback and retrying", e)
                runCatching { m.call("map.recover", """{"backend":"gles"}""") }
                try {
                    attachAndConfigure(m, surface)
                    return
                } catch (retryErr: KnzException) {
                    Log.e(TAG, "GLES fallback attach failed", retryErr)
                    onError(retryErr, m)
                    return
                }
            }
            Log.e(TAG, "attach failed", e)
            onError(e, m)
        }
    }

    private fun attachAndConfigure(m: KnzMap, surface: Surface) {
        if (gate.isPaused) return
        // Ensure Rust Map suspended state matches host pause state before swapchain attach.
        m.setSuspended(gate.isPaused)
        val vp = viewport()
        m.attach(surface, vp)
        synchronized(lock) {
            gate.onAttachedLocked()
        }
        // Before the station is framed: framing keeps clear of the controls.
        sendObstacles()
        sendThermalTier()
        if (framed !== m) {
            framed = m
            showOpeningView(m) { onFirstAttach(m) }
        }
        Log.i(TAG, "attached ${vp.widthPx}x${vp.heightPx} @ ${vp.scale} (native=$density, cap=$renderScaleCap)")
    }

    private fun effectiveScale(): Float {
        val native = density.coerceAtLeast(0.5f)
        if (viewWidthPx > 0 && widthPx > 0) {
            return ((widthPx.toFloat() / viewWidthPx.toFloat()) * native).coerceIn(0.5f, native)
        }
        return native
    }

    private fun viewport() = Viewport(widthPx, heightPx, effectiveScale(), padding[0], padding[1], padding[2], padding[3])

    @Suppress("InlinedApi")
    private fun applySurfaceFrameRate(pacing: Int) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return
        val spec = surfaceFrameRateSpec(pacing, thermalTier)
        gate.tryApplyFrameRate(spec) { target ->
            val s = surface ?: return@tryApplyFrameRate false
            if (!s.isValid) return@tryApplyFrameRate false
            runCatching {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                    s.setFrameRate(target.hz, target.compatibility, Surface.CHANGE_FRAME_RATE_ONLY_IF_SEAMLESS)
                } else {
                    s.setFrameRate(target.hz, target.compatibility)
                }
            }.isSuccess
        }
    }

    // ── Render thread ────────────────────────────────────────────────────

    private fun schedule() {
        val ch = choreographer ?: return
        if (!gate.trySchedule()) return
        ch.postFrameCallback(frameCallback)
    }

    private fun drawFrame(nanos: Long) {
        if (gate.isPaused) return
        val dt = if (lastFrameNanos == 0L) 1f / 60f else ((nanos - lastFrameNanos) / 1e9f).coerceIn(0f, 0.1f)
        lastFrameNanos = nanos
        val frame = synchronized(lock) {
            if (!gate.consumeScheduledAndCanRenderLocked()) return
            val m = map ?: return
            if (surface == null) return
            try {
                m.renderFrame(dt, frameBuffer)
                MapFrame.read(frameBuffer.buffer).let { it.copy(labels = labelFader.update(it.labels, dt)) }
            } catch (e: KnzException) {
                Log.e(TAG, "render_frame", e)
                if (e.code == "map_build_failed") mainHandler.post { onError(e, m) }
                null
            }
        } ?: return
        if (frame != _frames.value) _frames.value = frame
        if (frame.surfaceStatus == MapFrame.SURFACE_PRESENTED) {
            backendPrefs?.recordPresented()
        }
        when {
            frame.surfaceStatus == MapFrame.SURFACE_LOST -> {
                // The device or window went away under the swapchain: recover and attach again on the UI thread.
                mainHandler.post {
                    val tripGles = backendPrefs?.recordSurfaceLost(SystemClock.elapsedRealtime()) == true
                    if (tripGles) {
                        Log.w(TAG, "Repeated SURFACE_LOST; switching to sticky GLES fallback")
                        runCatching { map?.call("map.recover", """{"backend":"gles"}""") }
                    } else {
                        runCatching { map?.call("map.recover", "") }
                    }
                    val currentSurface = synchronized(lock) {
                        if (gate.onSurfaceLostLocked()) surface else null
                    }
                    if (gate.isPaused) return@post
                    currentSurface?.takeIf { it.isValid && widthPx > 0 && heightPx > 0 }?.let { attach(it) }
                    requestRender()
                }
            }
            gate.isPaused -> {
                lastFrameNanos = 0L
            }
            // A label fading in or out runs at the full rate too.
            frame.pacing == MapFrame.PACING_FULL || labelFader.isFading -> {
                applySurfaceFrameRate(MapFrame.PACING_FULL)
                schedule()
            }
            frame.pacing == MapFrame.PACING_SLOW -> {
                applySurfaceFrameRate(MapFrame.PACING_SLOW)
                val ch = choreographer
                if (ch != null && gate.tryScheduleDelayed()) {
                    ch.postFrameCallbackDelayed(frameCallback, slowFrameDelayMs(thermalTier))
                }
            }
            // Idle: nothing moves. The next requestRender starts the clock afresh.
            else -> {
                applySurfaceFrameRate(MapFrame.PACING_IDLE)
                lastFrameNanos = 0L
            }
        }
    }

    companion object {
        private const val TAG = "KnzMapHost"
        /** Room for every label a busy view shows; the library keeps the most important first. */
        const val MAX_LABELS = 96
    }
}
