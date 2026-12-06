package dev.kanizu.nav.core

import java.nio.ByteBuffer

/**
 * One frame's report (`KnzFrameOut` + the label records), copied out of the
 * render thread's [FrameBuffer] so the UI thread can draw it.
 */
data class MapFrame(
    val pacing: Int,
    val activeFloor: Int,
    val viewMode: Int,
    val surfaceStatus: Int,
    val packageGeneration: Long,
    val position: PositionAnchor?,
    val labels: List<LabelAnchor>,
) {
    /** `KnzLabelAnchor`: where to draw catalog label [labelId], in points, at opacity [alpha] (set by [dev.kanizu.nav.map.LabelFader]). */
    data class LabelAnchor(val labelId: Int, val tier: Int, val flags: Int, val xPt: Float, val yPt: Float, val alpha: Float = 1f) {
        val selected: Boolean get() = flags and LABEL_SELECTED != 0
        val floorTag: Boolean get() = flags and LABEL_FLOOR_TAG != 0
    }

    /** `KnzPositionAnchor`, present only when the session has an estimate. */
    data class PositionAnchor(
        val flags: Int,
        val tier: Int,
        val floor: Int,
        val xPt: Float,
        val yPt: Float,
        val accuracyRadiusPt: Float,
        val headingScreenRad: Float?,
        val accuracyM: Float,
        val seq: Long,
    ) {
        val floorShown: Boolean get() = flags and POSITION_FLOOR_SHOWN != 0
        val onScreen: Boolean get() = flags and POSITION_ON_SCREEN != 0
    }

    companion object {
        const val FRAME_BYTES = 72
        const val LABEL_BYTES = 20

        const val PACING_IDLE = 0
        const val PACING_SLOW = 1
        const val PACING_FULL = 2

        const val SURFACE_PRESENTED = 0
        const val SURFACE_SKIPPED = 1
        const val SURFACE_LOST = 2

        const val VIEW_PLAN_2D = 0
        const val VIEW_OBLIQUE_3D = 1

        const val LABEL_SELECTED = 0x01
        const val LABEL_FLOOR_TAG = 0x02

        const val POSITION_PRESENT = 0x01
        const val POSITION_FLOOR_SHOWN = 0x02
        const val POSITION_HAS_HEADING = 0x04
        const val POSITION_ON_SCREEN = 0x10

        /** Reads a frame laid out as in `knz_ffi.h` (native byte order). Offsets are pinned by the header's static sizes. */
        fun read(b: ByteBuffer): MapFrame {
            val u8 = { at: Int -> b.get(at).toInt() and 0xff }
            val visible = b.getInt(8)
            val positionFlags = u8(36)
            val position = if (positionFlags and POSITION_PRESENT == 0) null else PositionAnchor(
                flags = positionFlags,
                tier = u8(37),
                floor = u8(38),
                xPt = b.getFloat(40),
                yPt = b.getFloat(44),
                accuracyRadiusPt = b.getFloat(48),
                headingScreenRad = if (positionFlags and POSITION_HAS_HEADING != 0) b.getFloat(52) else null,
                accuracyM = b.getFloat(56),
                seq = b.getLong(64),
            )
            val labels = List(visible) { i ->
                val at = FRAME_BYTES + i * LABEL_BYTES
                LabelAnchor(
                    labelId = b.getInt(at + 4),
                    tier = u8(at + 2),
                    flags = u8(at + 3),
                    xPt = b.getFloat(at + 8),
                    yPt = b.getFloat(at + 12),
                )
            }
            return MapFrame(
                pacing = u8(4),
                activeFloor = u8(5),
                viewMode = u8(6),
                surfaceStatus = u8(7),
                packageGeneration = b.getLong(16),
                position = position,
                labels = labels,
            )
        }
    }
}
