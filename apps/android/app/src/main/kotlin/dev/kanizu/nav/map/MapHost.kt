package dev.kanizu.nav.map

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
import dev.kanizu.nav.core.KnzException
import dev.kanizu.nav.core.KnzMap
import dev.kanizu.nav.core.MapFrame
import dev.kanizu.nav.core.Viewport
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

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
 * [lock] is held around each frame and around taking the map away, so a map
 * is never freed while the render thread is inside it. Detaching does not take
 * it: the library serialises a map's calls itself, and a frame after a detach
 * is simply skipped.
 */
class MapHost : SurfaceHolder.Callback {
    private val thread = HandlerThread("knz-render").apply { start() }
    private val handler = Handler(thread.looper)
    private val lock = Any()
    private val frameBuffer = FrameBuffer(MAX_LABELS)

    @Volatile private var map: KnzMap? = null
    @Volatile private var paused = false
    @Volatile private var thermalTier = ThermalLadder.TIER_NOMINAL
    @Volatile private var appliedFrameRate = -1f

    // UI thread (surface is also read from the render thread for Surface.setFrameRate)
    private val mainHandler = Handler(Looper.getMainLooper())
    @Volatile private var surface: Surface? = null
    private var widthPx = 0
    private var heightPx = 0
    private var viewWidthPx = 0
    private var viewHeightPx = 0
    private var attached = false
    /** The map last framed on its first attach: a map shows the whole station when it first appears. */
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

    // Render thread
    private lateinit var choreographer: Choreographer
    private var scheduled = false
    private var lastFrameNanos = 0L
    private val labelFader = LabelFader()
    private val frameCallback = Choreographer.FrameCallback { nanos ->
        scheduled = false
        drawFrame(nanos)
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

    /** Called on the UI thread when a two-finger twist changes camera azimuth by `dAzimuthRad`. */
    var onAzimuthDelta: (Float) -> Unit = {}

    init {
        handler.post { choreographer = Choreographer.getInstance() }
    }

    /** Replaces the map (on a package switch); the old one is detached and freed here. UI thread. */
    fun setMap(next: KnzMap?) {
        val old: KnzMap?
        synchronized(lock) {
            old = map
            map = next
        }
        old?.close()
        if (framed === old) framed = null
        sentObstacles = null
        sendObstacles()
        sentPip = null
        lastPipReply = null
        sendPip()
        sentThermalTier = -1
        sendThermalTier()
        attached = false
        appliedFrameRate = -1f
        _frames.value = null
        handler.post { labelFader.reset() }
        surface?.takeIf { it.isValid && widthPx > 0 && heightPx > 0 }?.let { attach(it) }
        requestRender()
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
        attached = false
        appliedFrameRate = -1f
        surface?.takeIf { it.isValid && widthPx > 0 && heightPx > 0 }?.let { attach(it) }
        requestRender()
    }

    /**
     * The controls floating over the map, as [obstaclesJson] gives them: no label is drawn under one, and framing keeps
     * clear of them. UI thread.
     */
    fun setObstacles(payload: String) {
        if (payload == obstacles) return
        obstacles = payload
        if (sendObstacles() && attached) onViewportChanged()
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
        if (attached) {
            updateViewport()
        } else if (!paddingKnown) {
            paddingKnown = true
            surface?.takeIf { it.isValid && widthPx > 0 && heightPx > 0 }?.let { attach(it) }
            requestRender()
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
        handler.post { schedule() }
    }

    /** Activity.onPause: returns once the GPU is idle. */
    fun onPause() {
        paused = true
        map?.setSuspended(true)
    }

    fun onResume() {
        paused = false
        map?.setSuspended(false)
        requestRender()
    }

    /** Frees the map and stops the render thread. UI thread, once. */
    fun release() {
        setMap(null)
        thread.quitSafely()
        thread.join(1_000)
    }

    // ── SurfaceHolder.Callback (UI thread) ───────────────────────────────

    override fun surfaceCreated(holder: SurfaceHolder) {
        surface = holder.surface
        appliedFrameRate = -1f
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
        surface = holder.surface
        widthPx = width
        heightPx = height
        if (!attached) {
            attach(holder.surface)
        } else {
            updateViewport()
        }
        requestRender()
    }

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        // Before returning: Android frees the window as soon as this callback is done.
        map?.detach()
        attached = false
        appliedFrameRate = -1f
        surface = null
    }

    private fun attach(surface: Surface) {
        if (!paddingKnown) return
        val m = map ?: return
        appliedFrameRate = -1f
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
        val vp = viewport()
        m.attach(surface, vp)
        attached = true
        // Before the station is framed: framing keeps clear of the controls.
        sendObstacles()
        sendThermalTier()
        if (framed !== m) {
            framed = m
            runCatching { m.call("map.frame_station", "") }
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

    private fun applySurfaceFrameRate(pacing: Int) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return
        val targetHz = when (pacing) {
            MapFrame.PACING_SLOW -> 30f
            MapFrame.PACING_FULL -> when (thermalTier) {
                ThermalLadder.TIER_NOMINAL -> 0f
                ThermalLadder.TIER_CRITICAL -> 30f
                else -> 60f
            }
            else -> 0f
        }
        if (targetHz == appliedFrameRate) return
        val s = surface ?: return
        if (!s.isValid) return
        runCatching {
            s.setFrameRate(targetHz, Surface.FRAME_RATE_COMPATIBILITY_DEFAULT)
            appliedFrameRate = targetHz
        }
    }

    // ── Render thread ────────────────────────────────────────────────────

    private fun schedule() {
        if (scheduled || paused || !::choreographer.isInitialized) return
        scheduled = true
        choreographer.postFrameCallback(frameCallback)
    }

    private fun drawFrame(nanos: Long) {
        val dt = if (lastFrameNanos == 0L) 1f / 60f else ((nanos - lastFrameNanos) / 1e9f).coerceIn(0f, 0.1f)
        lastFrameNanos = nanos
        val frame = synchronized(lock) {
            val m = map ?: return
            try {
                m.renderFrame(dt, frameBuffer)
                MapFrame.read(frameBuffer.buffer).let { it.copy(labels = labelFader.update(it.labels, dt)) }
            } catch (e: KnzException) {
                Log.e(TAG, "render_frame", e)
                if (e.code == "map_build_failed") Handler(android.os.Looper.getMainLooper()).post { onError(e, m) }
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
                    attached = false
                    appliedFrameRate = -1f
                    surface?.takeIf { it.isValid && widthPx > 0 && heightPx > 0 }?.let { attach(it) }
                    requestRender()
                }
            }
            // A label fading in or out runs at the full rate too.
            frame.pacing == MapFrame.PACING_FULL || labelFader.isFading -> {
                applySurfaceFrameRate(MapFrame.PACING_FULL)
                schedule()
            }
            frame.pacing == MapFrame.PACING_SLOW -> {
                applySurfaceFrameRate(MapFrame.PACING_SLOW)
                scheduled = true
                val delayMs = if (thermalTier >= ThermalLadder.TIER_CRITICAL) CRITICAL_FRAME_DELAY_MS else SLOW_FRAME_DELAY_MS
                choreographer.postFrameCallbackDelayed(frameCallback, delayMs)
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
        /** ~30 fps delay on 60/120 Hz panels for KNZ_PACING_SLOW (Cruise / chevrons). */
        private const val SLOW_FRAME_DELAY_MS = 28L
        /** ~20-25 fps survival delay at Critical thermal tier. */
        private const val CRITICAL_FRAME_DELAY_MS = 40L
    }
}
