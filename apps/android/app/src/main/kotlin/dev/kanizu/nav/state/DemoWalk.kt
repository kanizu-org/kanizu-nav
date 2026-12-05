package dev.kanizu.nav.state

/**
 * The demo walk: a traveller moving along the active route at a walking
 * pace, so that guidance can be shown without real positioning. Pure state;
 * whoever owns the clock calls [advance].
 */
data class DemoWalk(
    val progressM: Double = 0.0,
    val totalM: Double = 0.0,
    val playing: Boolean = false,
    val speed: Float = 1f,
) {
    /** At the end of the route. A zero-length route (the destination is where the traveller stands) starts there. */
    val arrived: Boolean get() = progressM >= totalM

    /** Moves on by `dtS` seconds when playing; stops at the destination. */
    fun advance(dtS: Double): DemoWalk {
        if (arrived) return if (playing) copy(playing = false) else this
        if (!playing || dtS <= 0 || !dtS.isFinite()) return this
        val next = (progressM + WALK_MPS * speed * dtS.coerceAtMost(MAX_STEP_S)).coerceAtMost(totalM)
        return copy(progressM = next, playing = next < totalM)
    }

    fun withSpeed(speed: Float) = copy(speed = speed.coerceIn(MIN_SPEED, MAX_SPEED))

    companion object {
        /** A relaxed walking pace through a station, metres per second. */
        const val WALK_MPS = 1.3
        const val MIN_SPEED = 0.5f
        const val MAX_SPEED = 8f
        /** A frame that arrives late (the app was paused) does not teleport the traveller. */
        const val MAX_STEP_S = 0.25
    }
}
