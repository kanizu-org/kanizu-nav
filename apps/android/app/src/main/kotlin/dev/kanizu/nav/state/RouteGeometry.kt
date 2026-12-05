package dev.kanizu.nav.state

import dev.kanizu.nav.core.Guidance
import kotlin.math.atan2
import kotlin.math.hypot

/** Geometry along a route's guidance polyline (station ENU metres). */
object RouteGeometry {
    /** Segments shorter than this on the ground (a lift shaft, a stair landing) have no direction of their own. */
    private const val MIN_RUN_M = 0.5

    /**
     * The walking direction at [progressM], in degrees clockwise from north:
     * that of the segment under the traveller, or of the next one that runs
     * across the ground when that segment only goes up or down. Null for a
     * route that never moves horizontally.
     */
    fun headingDegAt(guidance: Guidance, progressM: Double): Double? {
        val points = guidance.points
        val cumulative = guidance.cumulativeM
        if (points.size < 2 || cumulative.size != points.size) return null
        var i = segmentAt(cumulative, progressM)
        while (i < points.size - 1) {
            val (e0, n0) = points[i].xyz.let { it.getOrElse(0) { 0.0 } to it.getOrElse(1) { 0.0 } }
            val (e1, n1) = points[i + 1].xyz.let { it.getOrElse(0) { 0.0 } to it.getOrElse(1) { 0.0 } }
            if (hypot(e1 - e0, n1 - n0) >= MIN_RUN_M) {
                val deg = Math.toDegrees(atan2(e1 - e0, n1 - n0))
                return if (deg < 0) deg + 360 else deg
            }
            i++
        }
        return null
    }

    /** Index of the segment `[i, i + 1]` that contains [progressM], clamped to the route. */
    fun segmentAt(cumulative: List<Double>, progressM: Double): Int {
        if (cumulative.size < 2) return 0
        var i = 0
        while (i < cumulative.size - 2 && cumulative[i + 1] <= progressM) i++
        return i
    }

    /** Index of the guidance step the traveller is on: the first whose end lies ahead. */
    fun stepAt(guidance: Guidance, progressM: Double): Int {
        val steps = guidance.steps
        if (steps.isEmpty()) return 0
        val i = steps.indexOfFirst { it.cumulativeM > progressM + 1e-6 }
        return if (i < 0) steps.lastIndex else i
    }
}
