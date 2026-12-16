package dev.kanizu.nav.ui

import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import dev.kanizu.nav.state.FloorRailModel
import kotlin.math.max
import kotlin.math.min

internal const val MAP_CONTROL_BUTTON_DP = 48f
internal const val MAP_CONTROL_GAP_DP = 8f
internal const val COMPACT_NAV_CONTROL_GAP_DP = 4f
internal const val COMPACT_FLOOR_CHIP_WIDTH_DP = 56f
internal const val COMPACT_FLOOR_CHIP_HEIGHT_DP = 52f
internal const val COMPACT_NAV_FULL_ROW_WIDTH_DP = 280f
internal const val COMPACT_NAV_PRIMARY_ROW_WIDTH_DP = 112f
internal const val COMPACT_NAV_PRIMARY_ONLY_SAFE_WIDTH_DP = 408f
internal const val MIN_FEASIBLE_SIDE_LANE_DP = 96f
internal const val TRAVELLER_DOT_RADIUS_DP = 11.5f
private const val STACKED_ELEVATOR_BANNER_EXTRA_DP = 36f
private const val TRAVELLER_CONTROL_CLEARANCE_DP = 20f
private const val TRAVELLER_PIP_MARGIN_DP = 4f
internal const val PIP_COLLAPSED_WIDTH_DP = 148f
internal const val PIP_COLLAPSED_HEIGHT_DP = 112f
internal const val PIP_EXPANDED_WIDTH_DP = 260f
internal const val PIP_EXPANDED_HEIGHT_DP = 200f
internal const val PIP_SHEET_GAP_DP = 12f
internal const val PIP_BANNER_GAP_DP = 8f
internal const val PIP_CONTROL_GAP_DP = 8f
internal const val PIP_HEIGHT_RESERVE_OVER_STACKED_DP = 64f
private const val FULL_RAIL_VERTICAL_PADDING_DP = 8f
private const val FULL_RAIL_ROW_HEIGHT_DP = 44f
private const val SCROLLABLE_RAIL_DIVIDER_DP = 7f
private const val SCROLLABLE_RAIL_GRID_BUTTON_DP = 36f
private const val ESTIMATED_LABELED_LAYERS_WIDTH_DP = 128f

/**
 * Navigation chrome/sheet density tier selected solely from stable window geometry, system insets,
 * and font scale so the layout never flips mid-trip when warnings or transitions arrive.
 */
enum class NavLayout {
    Stacked,
    Flat,
    Tight,
}

/** Snapshot-backed horizontal camera side lane (in dp) reserved beside a single-row compact control strip. */
internal data class SideLaneDp(
    val leftDp: Float = 0f,
    val rightDp: Float = 0f,
)

/** Visibility decision for the separate 3D connector PiP overlay (never disables the main 3D map). */
internal data class PipFit(
    val allowCollapsed: Boolean,
    val allowExpanded: Boolean,
)

/**
 * Minimum window height (dp) needed by the existing [NavLayout.Stacked] active navigation chrome,
 * controls band, and single-warning elevator approach sheet — including traveller clearance when
 * the sheet is raised to [SnSheet.MEDIUM] (53%).
 */
internal fun stackedNavNeedDp(
    topInsetDp: Float,
    bottomInsetDp: Float,
    fontScale: Float,
): Float {
    val fs = max(0.5f, fontScale)
    val stackedBannerDp = 48f + 95f * fs
    val collapsedNeed = topInsetDp + 8f + stackedBannerDp + 68f + (100f + 64f * fs) + bottomInsetDp
    val raisedNeed = (topInsetDp + 8f + stackedBannerDp + 30f) / (1f - SnSheet.MEDIUM)
    return max(collapsedNeed, raisedNeed)
}

/**
 * Budgeted header height (dp) for the combined `FlowRow` (time/distance + two worst-case warnings)
 * used in [NavLayout.Flat] so [navLayoutFor] never depends on live trip text or active warnings.
 */
internal fun flatNavHeaderBudgetDp(safeWidthDp: Float, fontScale: Float): Float {
    val fs = max(0.5f, fontScale)
    val avail = max(0f, safeWidthDp - 32f)
    val timeW = 209f * fs
    val warn1W = 165f * fs
    val warn2W = 150f * fs
    val tagRowW = warn1W + 8f + warn2W
    val rows = when {
        timeW + 8f + tagRowW <= avail -> 1
        tagRowW <= avail -> 2
        else -> 3
    }
    var h = 31.4f * fs
    if (rows >= 2) h += 4f + 16f * fs + 7.2f
    if (rows >= 3) h += 4f + 16f * fs + 7.2f
    return h
}

/**
 * Minimum window height (dp) needed by [NavLayout.Flat], budgeted for a two-line instruction and
 * two warnings so the tier depends only on window size, insets, and font scale.
 */
internal fun flatNavNeedDp(
    safeWidthDp: Float,
    topInsetDp: Float,
    bottomInsetDp: Float,
    fontScale: Float,
): Float {
    val fs = max(0.5f, fontScale)
    val bannerFlat = 22f + 60f * fs
    val hudFlat = 88f + 13f * fs + flatNavHeaderBudgetDp(safeWidthDp, fs)
    return topInsetDp + 8f + bannerFlat + 60f + hudFlat + bottomInsetDp
}

/**
 * Chooses [NavLayout.Stacked], [NavLayout.Flat], or [NavLayout.Tight] purely from stable window
 * dimensions, insets, and font scale. Never pass trip text, warnings, language, or live sheet height.
 */
internal fun navLayoutFor(
    heightDp: Float,
    safeWidthDp: Float,
    topInsetDp: Float,
    bottomInsetDp: Float,
    fontScale: Float,
): NavLayout {
    if (heightDp <= 0f || safeWidthDp <= 0f) return NavLayout.Stacked
    val top = max(0f, topInsetDp)
    val bottom = max(0f, bottomInsetDp)
    return when {
        stackedNavNeedDp(top, bottom, fontScale) <= heightDp -> NavLayout.Stacked
        flatNavNeedDp(safeWidthDp, top, bottom, fontScale) <= heightDp -> NavLayout.Flat
        else -> NavLayout.Tight
    }
}

/**
 * True when a narrow navigation window (`< 408 dp` safe width) cannot fit all five controls in a
 * single horizontal row alongside a feasible 96 dp traveller lane. Always applies in compact
 * ([NavLayout.Flat]/[NavLayout.Tight]) single-row mode, and in [NavLayout.Stacked] only when
 * vertical room forces all five controls into a single horizontal row (e.g. `360×640` at `2.0×`).
 */
internal fun navPrimaryControlsOnly(
    layout: NavLayout,
    safeWidthDp: Float,
    navigating: Boolean = layout != NavLayout.Stacked,
    viewportHeightDp: Float = 0f,
    topInsetDp: Float = 0f,
    bottomInsetDp: Float = 0f,
    fontScale: Float = 1f,
): Boolean {
    if (!navigating || safeWidthDp <= 0f || safeWidthDp >= COMPACT_NAV_PRIMARY_ONLY_SAFE_WIDTH_DP) {
        return false
    }
    if (layout != NavLayout.Stacked) return true
    if (viewportHeightDp <= 0f) return false
    return stackedControlBlockReservedWidthDp(
        viewportHeightDp = viewportHeightDp,
        topInsetDp = topInsetDp,
        bottomInsetDp = bottomInsetDp,
        fontScale = fontScale,
    ) >= COMPACT_NAV_FULL_ROW_WIDTH_DP - 0.5f
}

/** Reserved width (dp) of the compact navigation control row, invariant to compass/layers/following toggles. */
internal fun navControlRowReservedWidthDp(safeWidthDp: Float): Float =
    if (safeWidthDp < COMPACT_NAV_PRIMARY_ONLY_SAFE_WIDTH_DP) {
        COMPACT_NAV_PRIMARY_ROW_WIDTH_DP
    } else {
        COMPACT_NAV_FULL_ROW_WIDTH_DP
    }

/**
 * Minimum live vertical room (dp) needed to render an unclipped row of [MapControls]:
 * `52 dp` when the compact floor chip is shown (`floorCount > 0`), or `48 dp` for buttons alone.
 */
internal fun minMapControlsRowHeightDp(floorCount: Int): Float =
    if (floorCount > 0) COMPACT_FLOOR_CHIP_HEIGHT_DP else MAP_CONTROL_BUTTON_DP

/**
 * True when live vertical room between top chrome and the sheet fits at least one unclipped row
 * of [MapControls]. Applies to every navigation tier (including [NavLayout.Stacked]) so raising
 * the sheet never draws clipped controls behind it; lowering the sheet restores them automatically.
 */
internal fun navControlsFit(
    navigating: Boolean,
    availableHeightDp: Float?,
    floorCount: Int = 1,
): Boolean =
    !navigating || availableHeightDp == null || availableHeightDp >= minMapControlsRowHeightDp(floorCount) - 0.5f

private fun stackedWorstBannerDp(fontScale: Float, includeElevatorExtra: Boolean): Float {
    val fs = max(0.5f, fontScale)
    return (48f + if (includeElevatorExtra) STACKED_ELEVATOR_BANNER_EXTRA_DP else 0f) + 95f * fs
}

private fun stackedControlSizes(primaryOnly: Boolean): List<IntSize> = if (primaryOnly) {
    listOf(
        IntSize(COMPACT_FLOOR_CHIP_WIDTH_DP.toInt(), COMPACT_FLOOR_CHIP_HEIGHT_DP.toInt()),
        IntSize(MAP_CONTROL_BUTTON_DP.toInt(), MAP_CONTROL_BUTTON_DP.toInt()),
    )
} else {
    listOf(
        IntSize(MAP_CONTROL_BUTTON_DP.toInt(), MAP_CONTROL_BUTTON_DP.toInt()),
        IntSize(COMPACT_FLOOR_CHIP_WIDTH_DP.toInt(), COMPACT_FLOOR_CHIP_HEIGHT_DP.toInt()),
        IntSize(MAP_CONTROL_BUTTON_DP.toInt(), MAP_CONTROL_BUTTON_DP.toInt()),
        IntSize(MAP_CONTROL_BUTTON_DP.toInt(), MAP_CONTROL_BUTTON_DP.toInt()),
        IntSize(MAP_CONTROL_BUTTON_DP.toInt(), MAP_CONTROL_BUTTON_DP.toInt()),
    )
}

/**
 * Worst-case horizontal width (dp) of the [NavLayout.Stacked] control block (4+ floors compact rail,
 * 3D + compass + layers + Locate) derived strictly from stable window geometry, insets, and font
 * scale — invariant to live warnings, banner content, or control toggles.
 */
internal fun stackedControlBlockReservedWidthDp(
    viewportHeightDp: Float,
    topInsetDp: Float,
    bottomInsetDp: Float,
    fontScale: Float,
): Float {
    if (viewportHeightDp <= 0f) return COMPACT_FLOOR_CHIP_WIDTH_DP
    val fs = max(0.5f, fontScale)
    val worstBannerDp = stackedWorstBannerDp(fs, includeElevatorExtra = true)
    val collapsedSheetDp = 100f + 64f * fs
    val worstAvailDp = max(
        COMPACT_FLOOR_CHIP_HEIGHT_DP,
        viewportHeightDp - (max(0f, topInsetDp) + 8f + worstBannerDp + collapsedSheetDp + max(0f, bottomInsetDp)) - 16f,
    )
    return placeMapControls(
        itemSizes = stackedControlSizes(primaryOnly = false),
        maxHeightPx = worstAvailDp.toInt(),
        spacingPx = MAP_CONTROL_GAP_DP.toInt(),
    ).width.toFloat()
}

/**
 * Computes horizontal camera side padding (dp) so the followed traveller dot stays clear of
 * trailing map controls in narrow navigation windows — across both compact ([NavLayout.Flat] /
 * [NavLayout.Tight]) and narrow [NavLayout.Stacked] windows.
 *
 * Uses 2D control-block clearance in [NavLayout.Stacked] and only reserves a lane when at least
 * [MIN_FEASIBLE_SIDE_LANE_DP] (96 dp) of usable map width remains, so narrow portrait screens
 * never collapse to a sliver or shove the traveller under the collapsed 3D PiP card.
 */
internal fun navCameraSidePaddingDp(
    layout: NavLayout,
    viewportWidthDp: Float,
    safeLeftDp: Float,
    safeRightDp: Float,
    navigating: Boolean = layout != NavLayout.Stacked,
    viewportHeightDp: Float = 0f,
    topInsetDp: Float = 0f,
    bottomInsetDp: Float = 0f,
    fontScale: Float = 1f,
): SideLaneDp {
    if (!navigating || viewportWidthDp <= 0f) return SideLaneDp()
    val leftInset = max(0f, safeLeftDp)
    val rightInset = max(0f, safeRightDp)
    val safeWidthDp = max(0f, viewportWidthDp - leftInset - rightInset)
    val primaryOnly = navPrimaryControlsOnly(
        layout = layout,
        safeWidthDp = safeWidthDp,
        navigating = true,
        viewportHeightDp = viewportHeightDp,
        topInsetDp = topInsetDp,
        bottomInsetDp = bottomInsetDp,
        fontScale = fontScale,
    )
    if (layout != NavLayout.Stacked) {
        val rowWidthDp = if (primaryOnly) COMPACT_NAV_PRIMARY_ROW_WIDTH_DP else COMPACT_NAV_FULL_ROW_WIDTH_DP
        val rowLeftDp = viewportWidthDp - rightInset - 12f - rowWidthDp
        if (viewportWidthDp / 2f + 32f <= rowLeftDp) return SideLaneDp()
        val rightPad = max(0f, viewportWidthDp - rowLeftDp + 8f)
        return if (viewportWidthDp - leftInset - rightPad < MIN_FEASIBLE_SIDE_LANE_DP) {
            SideLaneDp()
        } else {
            SideLaneDp(leftDp = leftInset, rightDp = rightPad)
        }
    }

    if (viewportHeightDp <= 0f) return SideLaneDp()
    val fs = max(0.5f, fontScale)
    val top = max(0f, topInsetDp)
    val bottom = max(0f, bottomInsetDp)
    val items = stackedControlSizes(primaryOnly = primaryOnly)
    val unpaddedDotX = viewportWidthDp / 2f
    var neededRightPad = 0f
    for (includeExtra in booleanArrayOf(false, true)) {
        val chromeBottom = top + 8f + stackedWorstBannerDp(fs, includeElevatorExtra = includeExtra)
        val sheetTop = viewportHeightDp - ((100f + 64f * fs) + bottom)
        val freeH = max(0f, sheetTop - chromeBottom)
        val dotY = chromeBottom + 0.69f * freeH
        val availDp = max(COMPACT_FLOOR_CHIP_HEIGHT_DP, freeH - 16f)
        val placement = placeMapControls(
            itemSizes = items,
            maxHeightPx = availDp.toInt(),
            spacingPx = MAP_CONTROL_GAP_DP.toInt(),
        )
        val rowLeft = viewportWidthDp - rightInset - 12f - placement.width.toFloat()
        val rowTop = chromeBottom + 8f
        for (rect in placement.rects(items)) {
            val hitX = unpaddedDotX + TRAVELLER_CONTROL_CLEARANCE_DP > rowLeft + rect.left &&
                unpaddedDotX - TRAVELLER_CONTROL_CLEARANCE_DP < rowLeft + rect.right
            val hitY = dotY + TRAVELLER_CONTROL_CLEARANCE_DP > rowTop + rect.top &&
                dotY - TRAVELLER_CONTROL_CLEARANCE_DP < rowTop + rect.bottom
            if (hitX && hitY) {
                neededRightPad = max(neededRightPad, viewportWidthDp - rowLeft + 8f)
            }
        }
    }
    if (neededRightPad <= 0f) return SideLaneDp()
    return if (viewportWidthDp - leftInset - neededRightPad < MIN_FEASIBLE_SIDE_LANE_DP) {
        SideLaneDp()
    } else {
        SideLaneDp(leftDp = leftInset, rightDp = neededRightPad)
    }
}

/**
 * Synchronizes bottom-sheet detent/intent state when toggling the active navigation Options panel.
 * Closing Options calls [SheetState.lower] so both 2-detent expansion and 1-detent pending
 * expansion intent (`desiredOffset`) clear identically to pressing Back.
 */
internal fun applyNavOptionsToggleToSheet(opening: Boolean, sheet: SheetState) {
    if (opening) {
        if (!sheet.expanded) sheet.expand()
    } else {
        sheet.lower()
    }
}

/**
 * Determines whether the separate 3D connector PiP overlay fits cleanly in collapsed and/or expanded
 * form without overlapping the top banner, raised sheet, safe insets, map controls, or the
 * followed traveller dot. Never affects the main 3D map view.
 */
internal fun evaluateCutawayPipFit(
    viewportWidthDp: Float,
    viewportHeightDp: Float,
    safeLeftDp: Float,
    safeRightDp: Float,
    topInsetDp: Float,
    bottomInsetDp: Float,
    fontScale: Float,
    chromeBottomDp: Float,
    sheetHeightDp: Float,
    controlObstaclesDp: List<FloatArray> = emptyList(),
    sideLaneDp: SideLaneDp = SideLaneDp(),
): PipFit {
    if (viewportWidthDp <= 0f || viewportHeightDp <= 0f) {
        return PipFit(allowCollapsed = false, allowExpanded = false)
    }
    val top = max(0f, topInsetDp)
    val bottom = max(0f, bottomInsetDp)
    if (viewportHeightDp < stackedNavNeedDp(top, bottom, fontScale) + PIP_HEIGHT_RESERVE_OVER_STACKED_DP) {
        return PipFit(allowCollapsed = false, allowExpanded = false)
    }
    val leftInset = max(0f, safeLeftDp)
    val rightInset = max(0f, safeRightDp)
    val pipLeft = leftInset + 12f
    val pipBottom = viewportHeightDp - max(0f, sheetHeightDp) - PIP_SHEET_GAP_DP
    val maxRight = viewportWidthDp - rightInset - 12f

    fun cardFits(cardW: Float, cardH: Float): Boolean {
        val pipTop = pipBottom - cardH
        val pipRight = pipLeft + cardW
        if (pipRight > maxRight + 0.5f) return false
        if (chromeBottomDp > 0f && pipTop < chromeBottomDp + PIP_BANNER_GAP_DP - 0.5f) return false
        if (pipTop < top + 8f - 0.5f) return false
        for (rect in controlObstaclesDp) {
            if (rect.size < 4) continue
            val cLeft = rect[0]
            val cTop = rect[1]
            val cRight = rect[2]
            val cBottom = rect[3]
            val vOverlap = cTop < pipBottom + 4f && cBottom > pipTop - 4f
            val hOverlap = cLeft < pipRight + PIP_CONTROL_GAP_DP && cRight > pipLeft - PIP_CONTROL_GAP_DP
            if (vOverlap && hOverlap) return false
        }
        return true
    }

    val dotX = (sideLaneDp.leftDp + (viewportWidthDp - sideLaneDp.rightDp)) / 2f
    val liveTop = max(top + 8f, chromeBottomDp)
    val liveBottom = viewportHeightDp - max(0f, sheetHeightDp)
    val dotY = liveTop + 0.69f * max(0f, liveBottom - liveTop)
    val collapsedTop = pipBottom - PIP_COLLAPSED_HEIGHT_DP
    val collapsedRight = pipLeft + PIP_COLLAPSED_WIDTH_DP
    val collapsedHitsTraveller =
        dotX + TRAVELLER_DOT_RADIUS_DP > pipLeft - TRAVELLER_PIP_MARGIN_DP &&
            dotX - TRAVELLER_DOT_RADIUS_DP < collapsedRight + TRAVELLER_PIP_MARGIN_DP &&
            dotY + TRAVELLER_DOT_RADIUS_DP > collapsedTop - TRAVELLER_PIP_MARGIN_DP &&
            dotY - TRAVELLER_DOT_RADIUS_DP < pipBottom + TRAVELLER_PIP_MARGIN_DP

    val collapsedFits = cardFits(PIP_COLLAPSED_WIDTH_DP, PIP_COLLAPSED_HEIGHT_DP) && !collapsedHitsTraveller
    val expandedFits = collapsedFits && cardFits(PIP_EXPANDED_WIDTH_DP, PIP_EXPANDED_HEIGHT_DP)
    return PipFit(allowCollapsed = collapsedFits, allowExpanded = expandedFits)
}

/** Width in dp for the 3D Layers popover: keeps its 210 dp base and widens modestly with font scale within screen bounds. */
internal fun layersPopupWidthDp(fontScale: Float, maxAvailableWidthDp: Float? = null): Float {
    val scaled = (210f * max(1f, fontScale)).coerceIn(210f, 300f)
    return if (maxAvailableWidthDp != null && maxAvailableWidthDp > 0f) {
        min(scaled, max(210f, maxAvailableWidthDp - 24f))
    } else {
        scaled
    }
}

internal data class MapControlsPlan(
    /** True when limited vertical space forces [FloorRail] into its compact chip (opening [AllFloorsSheet] on tap). */
    val compactFloorRail: Boolean,
    /** True when wrapping into multiple columns/rows or tight width needs the icon-only [LayersControl] button. */
    val compactLayersButton: Boolean,
)

internal data class MapControlsPlacement(
    val width: Int,
    val height: Int,
    val positions: List<IntOffset>,
) {
    fun rects(sizes: List<IntSize>): List<IntRect> =
        positions.zip(sizes) { pos, size -> IntRect(pos, size) }
}

/** Natural vertical height in dp of the full (or scrollable) [FloorRail] for [floorCount] floors. */
internal fun fullFloorRailHeightDp(floorCount: Int): Float = when {
    floorCount <= 0 -> 0f
    FloorRailModel.isScrollable(floorCount) ->
        FULL_RAIL_VERTICAL_PADDING_DP +
            FULL_RAIL_ROW_HEIGHT_DP * FloorRailModel.RAIL_VISIBLE_ROWS +
            SCROLLABLE_RAIL_DIVIDER_DP +
            SCROLLABLE_RAIL_GRID_BUTTON_DP
    else -> FULL_RAIL_VERTICAL_PADDING_DP + FULL_RAIL_ROW_HEIGHT_DP * floorCount
}

/**
 * Unobscured vertical pixels available for [MapControls] below [chromeBottomPx] + [topGapPx] and
 * above the live bottom boundary (the taller of the live sheet edge — capped at medium so a full
 * sheet rising over the dimmed map does not reflow controls behind the scrim — and bottom system
 * insets) minus [bottomClearancePx]. Returns null before the root and top chrome have been laid out.
 */
internal fun mapControlsAvailableHeightPx(
    viewportHeightPx: Float,
    chromeBottomPx: Float,
    sheetHeightPx: Float,
    bottomInsetPx: Float,
    topGapPx: Float,
    bottomClearancePx: Float,
    hasSheet: Boolean,
): Float? {
    if (viewportHeightPx <= 0f || chromeBottomPx <= 0f) return null
    val liveSheetPx = if (hasSheet) min(max(0f, sheetHeightPx), viewportHeightPx * SnSheet.MEDIUM) else 0f
    val bottomEdgePx = viewportHeightPx - max(liveSheetPx, max(0f, bottomInsetPx)) - max(0f, bottomClearancePx)
    val topEdgePx = chromeBottomPx + max(0f, topGapPx)
    return max(0f, bottomEdgePx - topEdgePx)
}

/**
 * Chooses whether [FloorRail] and [LayersControl] should reuse their compact presentations so all
 * controls remain inside the unobscured area above the live sheet edge and system insets:
 * - Full vertical stack fits -> unchanged single trailing column and full rail.
 * - Full stack overflows -> collapse [FloorRail] to its existing single-floor chip (tapping opens
 *   [AllFloorsSheet]).
 * - Compact vertical stack still overflows -> wrap into trailing columns (and use icon-only
 *   [LayersControl] so columns stay uniform and within horizontal safe bounds).
 */
internal fun planMapControls(
    availableHeightDp: Float?,
    availableWidthDp: Float?,
    floorCount: Int,
    showCompass: Boolean,
    showLayers: Boolean,
    fontScale: Float = 1f,
): MapControlsPlan {
    if (availableHeightDp == null) {
        return MapControlsPlan(compactFloorRail = false, compactLayersButton = false)
    }
    val fixedButtons = 2 + (if (showCompass) 1 else 0) + (if (showLayers) 1 else 0)
    val hasFloor = floorCount > 0
    val totalCount = fixedButtons + (if (hasFloor) 1 else 0)
    val fixedButtonsHeight = fixedButtons * MAP_CONTROL_BUTTON_DP + max(0, totalCount - 1) * MAP_CONTROL_GAP_DP

    val fullRailHeight = fullFloorRailHeightDp(floorCount)
    val fullColumnHeight = fixedButtonsHeight + fullRailHeight
    val compactFloorRail = floorCount > 1 && fullColumnHeight > availableHeightDp + 0.5f

    val effectiveRailHeight = if (compactFloorRail) COMPACT_FLOOR_CHIP_HEIGHT_DP else fullRailHeight
    val compactColumnHeight = fixedButtonsHeight + effectiveRailHeight
    val wrapsColumns = compactColumnHeight > availableHeightDp + 0.5f

    val estimatedLabeledLayersWidth = ESTIMATED_LABELED_LAYERS_WIDTH_DP * max(1f, fontScale)
    val compactLayersButton = showLayers && (
        wrapsColumns || (availableWidthDp != null && estimatedLabeledLayersWidth > availableWidthDp)
    )
    return MapControlsPlan(
        compactFloorRail = compactFloorRail,
        compactLayersButton = compactLayersButton,
    )
}

/**
 * Places map overlay controls top-to-bottom in columns packed from the trailing edge inward.
 * When all items fit within [maxHeightPx] (or [maxHeightPx] is [Int.MAX_VALUE]), this produces
 * the exact same single trailing-aligned column as `Column(horizontalAlignment = Alignment.End)`.
 * When vertical space is tighter, overflow controls start a new column to the leading side so
 * every control remains above the live bottom boundary without overlapping.
 */
internal fun placeMapControls(
    itemSizes: List<IntSize>,
    maxHeightPx: Int,
    spacingPx: Int,
): MapControlsPlacement {
    if (itemSizes.isEmpty()) return MapControlsPlacement(0, 0, emptyList())
    val gap = max(0, spacingPx)
    val limitH = max(0, maxHeightPx)

    val columns = mutableListOf<MutableList<Int>>()
    var current = mutableListOf<Int>()
    var currentH = 0
    for (i in itemSizes.indices) {
        val h = itemSizes[i].height
        val candidateH = if (current.isEmpty()) h else currentH + gap + h
        if (current.isNotEmpty() && candidateH > limitH) {
            columns += current
            current = mutableListOf(i)
            currentH = h
        } else {
            current += i
            currentH = candidateH
        }
    }
    if (current.isNotEmpty()) columns += current

    val colWidths = columns.map { col -> col.maxOf { itemSizes[it].width } }
    val colHeights = columns.map { col ->
        col.sumOf { itemSizes[it].height } + gap * (col.size - 1)
    }
    val totalWidth = colWidths.sum() + gap * (columns.size - 1)
    val totalHeight = colHeights.maxOrNull() ?: 0

    val positions = Array(itemSizes.size) { IntOffset.Zero }
    var colRight = totalWidth
    for (c in columns.indices) {
        var y = 0
        for (idx in columns[c]) {
            val sz = itemSizes[idx]
            positions[idx] = IntOffset(x = colRight - sz.width, y = y)
            y += sz.height + gap
        }
        colRight -= colWidths[c] + gap
    }
    return MapControlsPlacement(
        width = totalWidth,
        height = totalHeight,
        positions = positions.asList(),
    )
}
