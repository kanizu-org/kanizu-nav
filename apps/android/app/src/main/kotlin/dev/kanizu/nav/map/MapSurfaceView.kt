package dev.kanizu.nav.map

import android.annotation.SuppressLint
import android.content.Context
import android.content.res.Configuration
import android.view.MotionEvent
import android.view.SurfaceView
import android.view.ViewConfiguration
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.hypot
import kotlin.math.ln
import kotlin.math.roundToInt

/**
 * The map's surface and its touch input, translated into `knz_map_gesture`
 * steps in logical points:
 *
 * - one finger drags the map;
 * - two fingers pinch (zoom about their centroid), twist (rotate) and drag
 *   together, all at once;
 * - two fingers sliding up or down side by side tilt the view (3D);
 * - a short tap with one finger picks.
 */
@SuppressLint("ViewConstructor")
class MapSurfaceView(
    context: Context,
    private val host: MapHost,
    private val onTap: (xPt: Float, yPt: Float) -> Unit,
    private val onUserGesture: () -> Unit,
    private val onPointerDownChanged: (Boolean) -> Unit = {},
) : SurfaceView(context) {
    private var density = resources.displayMetrics.density
    private var renderScaleCap = host.renderScaleCap
    private var fixedSizeApplied = false
    private var fixedWidthPx = 0
    private var fixedHeightPx = 0
    private val slop = ViewConfiguration.get(context).scaledTouchSlop.toFloat()

    private enum class TwoFinger { Undecided, Transform, Tilt }

    var isPointerDown = false
        private set

    private var downX = 0f
    private var downY = 0f
    private var downTime = 0L
    private var lastX = 0f
    private var lastY = 0f
    private var moved = false
    private var multi = false

    private var mode = TwoFinger.Undecided
    private var startCx = 0f
    private var startCy = 0f
    private var startDist = 1f
    private var startAngle = 0f
    private var lastCx = 0f
    private var lastCy = 0f
    private var lastDist = 1f
    private var lastAngle = 0f

    private val scaleCapObserver: (Float) -> Unit = { cap ->
        renderScaleCap = cap.coerceIn(1f, ThermalLadder.NATIVE_SCALE_CAP)
        if (width > 0 && height > 0) {
            applyBackingStoreScale(width, height)
        }
    }

    init {
        host.density = density
        holder.addCallback(host)
        contentDescription = "駅構内マップ / Station map"
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        density = resources.displayMetrics.density
        host.density = density
        renderScaleCap = host.renderScaleCap
        host.onRenderScaleCapChanged = scaleCapObserver
        if (width > 0 && height > 0) {
            applyBackingStoreScale(width, height)
        }
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        density = resources.displayMetrics.density
        host.density = density
        host.setViewSizePx(w, h)
        if (w > 0 && h > 0) {
            applyBackingStoreScale(w, h)
        }
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        // Surface-preserve on rotation/density change: update scale & backing store without tearing down the GPU.
        density = resources.displayMetrics.density
        host.density = density
        if (width > 0 && height > 0) {
            host.setViewSizePx(width, height)
            applyBackingStoreScale(width, height)
        }
    }

    /**
     * Gem #8 + Thermal Ladder backing-store cap: caps native backing-store pixels at
     * `density.coerceAtMost(renderScaleCap)` (<= 2.0x on 3x phones) via SurfaceHolder.setFixedSize,
     * while MapHost keeps logical dp / touch picking / label projection 100% consistent.
     */
    private fun applyBackingStoreScale(viewW: Int, viewH: Int) {
        val native = density.coerceAtLeast(0.5f)
        val targetScale = native.coerceAtMost(renderScaleCap)
        if (targetScale < native - 0.01f) {
            val ratio = targetScale / native
            val scaledW = (viewW * ratio).roundToInt().coerceAtLeast(1)
            val scaledH = (viewH * ratio).roundToInt().coerceAtLeast(1)
            if (!fixedSizeApplied || scaledW != fixedWidthPx || scaledH != fixedHeightPx) {
                fixedSizeApplied = true
                fixedWidthPx = scaledW
                fixedHeightPx = scaledH
                holder.setFixedSize(scaledW, scaledH)
            }
        } else if (fixedSizeApplied) {
            fixedSizeApplied = false
            fixedWidthPx = 0
            fixedHeightPx = 0
            holder.setSizeFromLayout()
        }
    }

    override fun onDetachedFromWindow() {
        if (host.onRenderScaleCapChanged === scaleCapObserver) {
            host.onRenderScaleCapChanged = {}
        }
        if (isPointerDown) {
            isPointerDown = false
            onPointerDownChanged(false)
        }
        super.onDetachedFromWindow()
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(e: MotionEvent): Boolean {
        when (e.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                if (!isPointerDown) {
                    isPointerDown = true
                    onPointerDownChanged(true)
                }
                downX = e.x
                downY = e.y
                downTime = e.eventTime
                lastX = e.x
                lastY = e.y
                moved = false
                multi = false
            }
            MotionEvent.ACTION_POINTER_DOWN, MotionEvent.ACTION_POINTER_UP -> {
                val wasTilt = mode == TwoFinger.Tilt
                multi = true
                moved = true
                val lifting = if (e.actionMasked == MotionEvent.ACTION_POINTER_UP) e.actionIndex else -1
                if (wasTilt && lifting >= 0 && e.pointerCount - 1 < 2) {
                    host.endTiltGesture()
                    mode = TwoFinger.Undecided
                }
                beginTwoFinger(e, lifting)
            }
            MotionEvent.ACTION_MOVE -> if (e.pointerCount == 1) drag(e) else twoFinger(e)
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                if (isPointerDown) {
                    isPointerDown = false
                    onPointerDownChanged(false)
                }
                if (mode == TwoFinger.Tilt) host.endTiltGesture()
                mode = TwoFinger.Undecided
                if (e.actionMasked == MotionEvent.ACTION_UP && !moved && !multi && e.eventTime - downTime < TAP_TIMEOUT_MS) {
                    onTap(e.x / density, e.y / density)
                }
            }
        }
        return true
    }

    private fun drag(e: MotionEvent) {
        if (!moved && hypot(e.x - downX, e.y - downY) > slop) {
            moved = true
            onUserGesture()
        }
        if (moved) host.gesture(e.x / density, e.y / density, (e.x - lastX) / density, (e.y - lastY) / density, 1f, 0f, 0f)
        lastX = e.x
        lastY = e.y
    }

    /** (Re)starts tracking the first two pointers, skipping the one being lifted. */
    private fun beginTwoFinger(e: MotionEvent, lifting: Int) {
        val ids = (0 until e.pointerCount).filter { it != lifting }
        if (ids.size == 1) {
            // Back to one finger: carry on dragging from where it is.
            mode = TwoFinger.Undecided
            lastX = e.getX(ids[0])
            lastY = e.getY(ids[0])
            return
        }
        if (ids.size < 2) {
            mode = TwoFinger.Undecided
            return
        }
        val (a, b) = ids
        lastCx = (e.getX(a) + e.getX(b)) / 2
        lastCy = (e.getY(a) + e.getY(b)) / 2
        lastDist = hypot(e.getX(b) - e.getX(a), e.getY(b) - e.getY(a)).coerceAtLeast(1f)
        lastAngle = atan2(e.getY(b) - e.getY(a), e.getX(b) - e.getX(a))
        startCx = lastCx
        startCy = lastCy
        startDist = lastDist
        startAngle = lastAngle
        mode = TwoFinger.Undecided
    }

    private fun twoFinger(e: MotionEvent) {
        val (ax, ay, bx, by) = listOf(e.getX(0), e.getY(0), e.getX(1), e.getY(1))
        val cx = (ax + bx) / 2
        val cy = (ay + by) / 2
        val dist = hypot(bx - ax, by - ay).coerceAtLeast(1f)
        val angle = atan2(by - ay, bx - ax)

        if (mode == TwoFinger.Undecided) {
            val dy = cy - startCy
            val dx = cx - startCx
            val pinched = abs(ln(dist / startDist)) > 0.08f
            val twisted = abs(wrap(angle - startAngle)) > 0.12f
            val sideBySide = abs(by - ay) < abs(bx - ax)
            mode = when {
                abs(dy) > slop && abs(dy) > 2 * abs(dx) && !pinched && !twisted && sideBySide -> TwoFinger.Tilt
                pinched || twisted || hypot(dx, dy) > slop -> TwoFinger.Transform
                else -> TwoFinger.Undecided
            }
            if (mode != TwoFinger.Undecided) onUserGesture()
        }
        when (mode) {
            TwoFinger.Transform -> host.gesture(
                cx / density, cy / density,
                (cx - lastCx) / density, (cy - lastCy) / density,
                (dist / lastDist).coerceIn(0.5f, 2f),
                // Fingers turning clockwise on screen turn the map with them.
                wrap(angle - lastAngle),
                0f,
            )
            // Sliding up tips the view towards the horizon.
            TwoFinger.Tilt -> host.gesture(cx / density, cy / density, 0f, 0f, 1f, 0f, -(cy - lastCy) / density * TILT_PER_PT)
            TwoFinger.Undecided -> Unit
        }
        lastCx = cx
        lastCy = cy
        lastDist = dist
        lastAngle = angle
    }

    private fun wrap(a: Float): Float {
        var x = a
        while (x > PI) x -= (2 * PI).toFloat()
        while (x < -PI) x += (2 * PI).toFloat()
        return x
    }

    companion object {
        private const val TAP_TIMEOUT_MS = 350L
        /** About 190 points of travel from the flattest 3D tilt to the steepest. */
        private const val TILT_PER_PT = 0.006f
    }
}
