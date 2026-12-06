package dev.kanizu.nav.map

import dev.kanizu.nav.core.MapFrame

/**
 * Fades map labels in and out over [FADE_S], as the iOS shell's `LabelFader`
 * does. The library reports the labels on show in each frame; one that comes
 * or goes (decluttering, a floor tag held while it crosses another) would
 * otherwise pop. One that goes fades out where it was last placed, under the
 * labels on show. Render thread only.
 */
class LabelFader {
    /** The last frame's labels, those fading out included, with their opacity. */
    private var shown: List<MapFrame.LabelAnchor> = emptyList()

    /** A label is part way in or out: keep drawing frames. */
    val isFading: Boolean get() = shown.any { it.alpha < 1f }

    /** This frame's [labels], [dtS] seconds after the last, with their opacity, followed by those fading out. */
    fun update(labels: List<MapFrame.LabelAnchor>, dtS: Float): List<MapFrame.LabelAnchor> {
        val step = if (dtS.isFinite()) dtS.coerceAtLeast(0f) / FADE_S else 0f
        val before = HashMap<Int, Float>(shown.size * 2)
        for (label in shown) before.putIfAbsent(label.labelId, label.alpha)
        val next = ArrayList<MapFrame.LabelAnchor>(labels.size + shown.size)
        for (label in labels) next += label.copy(alpha = ((before.remove(label.labelId) ?: 0f) + step).coerceAtMost(1f))
        for (gone in shown) {
            if (before.remove(gone.labelId) == null) continue
            val alpha = gone.alpha - step
            if (alpha > 0f) next += gone.copy(alpha = alpha)
        }
        shown = next
        return next
    }

    fun reset() {
        shown = emptyList()
    }

    companion object {
        const val FADE_S = 0.15f
    }
}
