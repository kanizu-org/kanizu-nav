package dev.kanizu.nav.state

/**
 * Turns frame time into demo-walk time, as the iOS shell's `WalkPacer` does.
 *
 * The walk steps once a frame (at most about 60 times a second), and time a
 * stall of the UI thread cost is paid back over the next frames at
 * `1 + CATCH_UP` times the clock's pace, instead of in one step: the walk
 * keeps real time, up to [MAX_OWED_S] behind, and the traveller never jumps.
 */
class WalkPacer {
    /** Clock time the walk has not taken yet. */
    var owedS = 0.0
        private set

    /** What the frames since the last step may pay out of it. */
    private var allowanceS = 0.0

    /** The walk time to move on by in a frame [elapsedS] after the last one; zero skips the frame. */
    fun step(elapsedS: Double): Double {
        if (!elapsedS.isFinite() || elapsedS <= 0.0) return 0.0
        owedS = minOf(owedS + elapsedS, MAX_OWED_S)
        allowanceS += minOf(elapsedS, LONGEST_FRAME_S) * (1 + CATCH_UP)
        if (owedS < MIN_STEP_S) return 0.0
        val pay = minOf(owedS, allowanceS)
        owedS -= pay
        allowanceS = 0.0
        return pay
    }

    companion object {
        /**
         * The shortest step: on a 120 Hz screen the walk steps every other frame. Three quarters of a
         * 60 Hz frame, so a frame half a millisecond early at 60 Hz still steps.
         */
        const val MIN_STEP_S = 0.75 / 60
        /** The longest frame paid for in full in one step. */
        const val LONGEST_FRAME_S = 1.0 / 30
        const val CATCH_UP = 0.5
        const val MAX_OWED_S = 1.0
    }
}
