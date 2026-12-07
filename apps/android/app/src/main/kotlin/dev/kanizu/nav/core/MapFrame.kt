package dev.kanizu.nav.core

import java.nio.ByteBuffer

/**
 * One frame's report (`KnzFrameOut` + the label records), copied out of the
 * render thread's [FrameBuffer] so the UI thread can draw it. Records flagged
 * `KNZ_LABEL_MARKER` (ABI 3) are the shell's own markers and come apart from
 * the catalog labels: their ids are the shell's, not catalog indices.
 */
data class MapFrame(
    val pacing: Int,
    val activeFloor: Int,
    val viewMode: Int,
    val surfaceStatus: Int,
    val packageGeneration: Long,
    val position: PositionAnchor?,
    val labels: List<LabelAnchor>,
    val markers: List<MarkerAnchor> = emptyList(),
    val loadStage: Int = LOAD_STAGE_COMPLETE,
    val activeFloor3D: Boolean = true,
    val readyFloorsCount: Int = 0,
    val totalFloorsCount: Int = 0,
    val floors3dMask: Int = 0,
    val floorsPlanMask: Int = 0,
    val loadI: Float = 1f,
    val pipFlags: Int = 0,
    val pipTransitionIndex: Int = PIP_NONE,
) {
    val pipActive: Boolean get() = pipFlags and PIP_ACTIVE != 0
    val pipReady: Boolean get() = pipFlags and PIP_READY != 0
    val pipElevator: Boolean get() = pipFlags and PIP_ELEVATOR != 0
    val pipCachedHit: Boolean get() = pipFlags and PIP_CACHED_HIT != 0
    /** A marker set with `map.set_markers` or `map.set_result_set`, on show this frame: [id] is the shell's own (or catalog `labelId` for result pins), [markerClass] a `MARKER_*`. */
    data class MarkerAnchor(
        val id: Int,
        val markerClass: Int,
        val xPt: Float,
        val yPt: Float,
        val selected: Boolean = false,
    ) {
        val key: Long get() = (markerClass.toLong() shl 32) xor (id.toLong() and 0xffffffffL)
    }

    /** `KnzLabelAnchor`: where to draw catalog label [labelId], in points, at opacity [alpha] (set by [dev.kanizu.nav.map.LabelFader]). */
    data class LabelAnchor(val labelId: Int, val tier: Int, val flags: Int, val xPt: Float, val yPt: Float, val alpha: Float = 1f) {
        val selected: Boolean get() = flags and LABEL_SELECTED != 0
        val floorTag: Boolean get() = flags and LABEL_FLOOR_TAG != 0
        val degradeLevel: Int get() = (flags and LABEL_DEGRADE_MASK) shr LABEL_DEGRADE_SHIFT
        val leaving: Boolean get() = flags and LABEL_LEAVING != 0
        val routeFloor: Boolean get() = flags and LABEL_ROUTE_FLOOR != 0
        val stickyTier: Int get() = tier and 0x3F
        val stickySide: Int get() = (tier and LABEL_SIDE_MASK) shr LABEL_SIDE_SHIFT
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
        val stale: Boolean get() = flags and POSITION_STALE != 0
    }

    companion object {
        const val FRAME_BYTES = 96
        const val LABEL_BYTES = 20

        const val PIP_ACTIVE = 0x01
        const val PIP_READY = 0x02
        const val PIP_ELEVATOR = 0x04
        const val PIP_CACHED_HIT = 0x08
        const val PIP_NONE = -1

        const val PACING_IDLE = 0
        const val PACING_SLOW = 1
        const val PACING_FULL = 2

        const val LOAD_STAGE_0_ACTIVE_2D = 0
        const val LOAD_STAGE_1_PLANS = 1
        const val LOAD_STAGE_2_MESHES = 2
        const val LOAD_STAGE_COMPLETE = 3

        const val SURFACE_PRESENTED = 0
        const val SURFACE_SKIPPED = 1
        const val SURFACE_LOST = 2

        const val VIEW_PLAN_2D = 0
        const val VIEW_OBLIQUE_3D = 1

        const val LABEL_SELECTED = 0x01
        const val LABEL_FLOOR_TAG = 0x02
        const val LABEL_MARKER = 0x04

        /**
         * 4-level degradation (flags bits 3-4).
         * Note: `DEGRADE_*` are post-shift values (`(flags and LABEL_DEGRADE_MASK) shr LABEL_DEGRADE_SHIFT`),
         * unlike the pre-shifted C macros `KNZ_LABEL_DEGRADE_*` in `knz_ffi.h`.
         */
        const val LABEL_DEGRADE_MASK = 0x18
        const val LABEL_DEGRADE_SHIFT = 3
        const val DEGRADE_FULL = 0
        const val DEGRADE_NAME = 1
        const val DEGRADE_ICON = 2
        const val DEGRADE_DOT = 3

        const val LABEL_LEAVING = 0x20
        const val LABEL_ROUTE_FLOOR = 0x40

        /**
         * 4 sticky sides (tier bits 6-7).
         * Note: `SIDE_*` are post-shift values (`(tier and LABEL_SIDE_MASK) shr LABEL_SIDE_SHIFT`),
         * unlike the pre-shifted C macros `KNZ_LABEL_SIDE_*` in `knz_ffi.h`.
         * Always mask raw `tier` with `0x3F` (`stickyTier`) before comparing tier or marker class.
         */
        const val LABEL_TIER_MASK = 0x3F
        const val LABEL_SIDE_MASK = 0xC0
        const val LABEL_SIDE_SHIFT = 6
        const val SIDE_RIGHT = 0
        const val SIDE_LEFT = 1
        const val SIDE_TOP = 2
        const val SIDE_BOTTOM = 3

        /** `KNZ_MARKER_*`: a marker record's class, carried where a label's tier goes. */
        const val MARKER_DESIGNATED_POINT = 0
        const val MARKER_TRANSITION_NEXT = 1
        const val MARKER_TRANSITION_BACK = 2
        const val MARKER_RESULT_PIN = 3
        const val MARKER_SAVED_SPOT = 4

        const val POSITION_PRESENT = 0x01
        const val POSITION_FLOOR_SHOWN = 0x02
        const val POSITION_HAS_HEADING = 0x04
        const val POSITION_FLOOR_LOCKED = 0x08
        const val POSITION_ON_SCREEN = 0x10
        const val POSITION_STALE = 0x20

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
            val labels = ArrayList<LabelAnchor>(visible)
            val markers = ArrayList<MarkerAnchor>()
            for (i in 0 until visible) {
                val at = FRAME_BYTES + i * LABEL_BYTES
                val flags = u8(at + 3)
                if (flags and LABEL_MARKER != 0) {
                    markers += MarkerAnchor(
                        id = b.getInt(at + 4),
                        markerClass = u8(at + 2) and LABEL_TIER_MASK,
                        xPt = b.getFloat(at + 8),
                        yPt = b.getFloat(at + 12),
                        selected = flags and LABEL_SELECTED != 0,
                    )
                    continue
                }
                labels += LabelAnchor(
                    labelId = b.getInt(at + 4),
                    tier = u8(at + 2),
                    flags = flags,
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
                markers = markers,
                loadStage = u8(72),
                activeFloor3D = u8(73) != 0,
                readyFloorsCount = u8(74),
                totalFloorsCount = u8(75),
                floors3dMask = b.getInt(76),
                floorsPlanMask = b.getInt(80),
                loadI = b.getFloat(84),
                pipFlags = b.getInt(88),
                pipTransitionIndex = b.getInt(92),
            )
        }
    }
}
