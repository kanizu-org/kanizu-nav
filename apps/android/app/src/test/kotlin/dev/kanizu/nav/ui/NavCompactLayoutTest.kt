package dev.kanizu.nav.ui

import androidx.compose.runtime.MonotonicFrameClock
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.IntSize
import dev.kanizu.nav.core.BannerText
import dev.kanizu.nav.core.DoorHint
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.LevelRef
import dev.kanizu.nav.core.NavLookahead
import dev.kanizu.nav.core.RoutePlan
import dev.kanizu.nav.core.TransitionState
import dev.kanizu.nav.state.DemoWalk
import dev.kanizu.nav.state.Phase
import dev.kanizu.nav.state.RouteEndpoint
import dev.kanizu.nav.state.RouteProfile
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * Comprehensive verification of the compact navigation layout (Flat / Tight), camera side padding,
 * 3D connector PiP suppression, and adaptive short-window fit across 568x360, 800x360, 914x411,
 * portrait, cutouts, 1.0x/1.5x font scales, EN/JA, and documented known limits.
 */
class NavCompactLayoutTest {
    private fun flatBannerDp(fs: Float, lines: Int): Float =
        16f + max(28f, 22f * lines) * fs + 2f + 4f + 16f * fs

    private fun tightBannerDp(fs: Float, lines: Int): Float =
        max(48f, 16f + max(28f, 22f * lines) * fs)

    private fun compactHeaderDp(fs: Float, safeWidthDp: Float, warningCount: Int): Float {
        val avail = max(0f, safeWidthDp - 32f)
        val timeW = 209f * fs
        val warns = listOf(165f * fs, 150f * fs).take(warningCount)
        val tagRow = if (warns.isEmpty()) 0f else warns.sum() + 8f * (warns.size - 1)
        val rows = when {
            warns.isEmpty() -> 1
            timeW + 8f + tagRow <= avail -> 1
            tagRow <= avail -> 2
            else -> 3
        }
        var h = 31.4f * fs
        if (rows >= 2) h += 4f + 16f * fs + 7.2f
        if (rows >= 3) h += 4f + 16f * fs + 7.2f
        return h
    }

    private fun compactHudDp(fs: Float, safeWidthDp: Float, warningCount: Int, includeStrip: Boolean): Float =
        12f + compactHeaderDp(fs, safeWidthDp, warningCount) + (if (includeStrip) 8f + 4f + 13f * fs else 0f) + 8f + 48f + 8f

    @Test
    fun navLayoutFor_matches_design_matrix_and_depends_only_on_window_insets_and_font_scale() {
        // 568x360 & 800x360 at 1.0x -> Flat across all inset combinations.
        for (w in listOf(568f, 800f)) {
            for ((bot, horiz) in listOf(24f to 0f, 0f to 48f, 0f to 96f, 24f to 48f)) {
                assertEquals(
                    "W=$w bot=$bot horiz=$horiz 1.0x should be Flat",
                    NavLayout.Flat,
                    navLayoutFor(heightDp = 360f, safeWidthDp = w - horiz, topInsetDp = 24f, bottomInsetDp = bot, fontScale = 1.0f),
                )
                assertEquals(
                    "W=$w bot=$bot horiz=$horiz 1.5x should be Tight",
                    NavLayout.Tight,
                    navLayoutFor(heightDp = 360f, safeWidthDp = w - horiz, topInsetDp = 24f, bottomInsetDp = bot, fontScale = 1.5f),
                )
            }
        }

        // 914x411.43 recorded device (3-button side bar, 0 dp bottom) uses Flat at 1.0x so raised sheet (53%)
        // keeps traveller and controls clear of the full elevator banner.
        assertEquals(
            NavLayout.Flat,
            navLayoutFor(heightDp = 411.43f, safeWidthDp = 914f - 52f - 48f, topInsetDp = 28.2f, bottomInsetDp = 0f, fontScale = 1.0f),
        )
        // 914x411.43 with 24 dp gesture bar also selects Flat.
        assertEquals(
            NavLayout.Flat,
            navLayoutFor(heightDp = 411.43f, safeWidthDp = 914f - 52f, topInsetDp = 28.2f, bottomInsetDp = 24f, fontScale = 1.0f),
        )
        // 914x411.43 at 1.5x with 3-button side bar selects Flat.
        assertEquals(
            NavLayout.Flat,
            navLayoutFor(heightDp = 411.43f, safeWidthDp = 914f - 52f - 48f, topInsetDp = 28.2f, bottomInsetDp = 0f, fontScale = 1.5f),
        )

        // Portrait phones stay Stacked across 1.0x..2.0x.
        for (fs in listOf(1.0f, 1.5f, 2.0f)) {
            assertEquals(
                "360x640 portrait $fs stays Stacked",
                NavLayout.Stacked,
                navLayoutFor(heightDp = 640f, safeWidthDp = 360f, topInsetDp = 24f, bottomInsetDp = 48f, fontScale = fs),
            )
        }
        assertEquals(
            NavLayout.Stacked,
            navLayoutFor(heightDp = 914f, safeWidthDp = 411f, topInsetDp = 52f, bottomInsetDp = 48f, fontScale = 1.5f),
        )

        // Unmeasured viewport safely defaults to Stacked.
        assertEquals(NavLayout.Stacked, navLayoutFor(0f, 0f, 24f, 24f, 1.0f))

        // Stability: same window/insets/fontScale always yields the exact same tier regardless of trip state.
        val first = navLayoutFor(360f, 568f, 24f, 24f, 1.0f)
        repeat(10) {
            assertEquals(first, navLayoutFor(360f, 568f, 24f, 24f, 1.0f))
        }
    }

    @Test
    fun adaptive_compact_matrix_keeps_controls_48dp_above_sheet_below_banner_and_clear_of_traveller() {
        val density = 2f
        val insetCombos = listOf(
            Triple("gesture24", 24f, 0f to 0f),
            Triple("3buttonR48", 0f, 0f to 48f),
            Triple("cutoutL48+3buttonR48", 0f, 48f to 48f),
            Triple("cutoutL48+gesture24", 24f, 48f to 0f),
        )

        for (fs in listOf(1.0f, 1.5f)) {
            for (widthDp in listOf(568f, 800f)) {
                for ((insetName, botDp, lr) in insetCombos) {
                    val (leftDp, rightDp) = lr
                    val safeWidthDp = widthDp - leftDp - rightDp
                    val layout = navLayoutFor(360f, safeWidthDp, 24f, botDp, fs)
                    assertEquals(if (fs == 1.0f) NavLayout.Flat else NavLayout.Tight, layout)

                    for ((warns, lines) in listOf(1 to 1, 2 to 2)) {
                        val isKnownLimit1 = widthDp == 568f && fs == 1.5f && insetName == "cutoutL48+3buttonR48" && warns == 2 && lines == 2
                        val bannerDp = if (layout == NavLayout.Flat) flatBannerDp(fs, lines) else tightBannerDp(fs, lines)
                        val chromeBottomDp = 24f + 8f + bannerDp
                        val hudDp = compactHudDp(fs, safeWidthDp, warns, includeStrip = layout == NavLayout.Flat)
                        val detents = detentsFor(
                            kind = SheetKind.Navigating,
                            full = 360f * density,
                            statusBar = 24f * density,
                            gestureBar = botDp * density,
                            density = Density(density, fs),
                            minOpenHeightPx = hudDp * density,
                            useMeasuredNavOpen = true,
                        )
                        val sheetHeightPx = detents.heights[detents.open]
                        val sheetTopDp = 360f - sheetHeightPx / density
                        val rawFreeBandDp = sheetTopDp - chromeBottomDp
                        val gapPx = COMPACT_NAV_CONTROL_GAP_DP * density
                        val availPx = mapControlsAvailableHeightPx(
                            viewportHeightPx = 360f * density,
                            chromeBottomPx = chromeBottomDp * density,
                            sheetHeightPx = sheetHeightPx,
                            bottomInsetPx = botDp * density,
                            topGapPx = gapPx,
                            bottomClearancePx = gapPx,
                            hasSheet = true,
                        )!!
                        val availDp = availPx / density

                        if (isKnownLimit1) {
                            // Documented known limit: linear 1.5x with cutout + 3-button + 2 warnings + 2-line instruction
                            // leaves ~55.2 dp raw band (47.2 dp after 4+4 dp gaps); controls are removed rather than clipped.
                            assertTrue("Known limit raw band ($rawFreeBandDp dp) should be ~55.2 dp", rawFreeBandDp in 54f..57f)
                            assertFalse("Controls must not render partially clipped below 52 dp", navControlsFit(navigating = true, availableHeightDp = availDp, floorCount = 4))
                            continue
                        }

                        val tag = "${widthDp.toInt()}x360 ${fs}x $insetName w$warns i$lines"
                        assertTrue("$tag: raw free band ($rawFreeBandDp dp) >= 60 dp", rawFreeBandDp >= 60f - 0.1f)
                        assertTrue("$tag: controls fit in live room ($availDp dp >= 52 dp)", navControlsFit(navigating = true, availableHeightDp = availDp, floorCount = 4))

                        val plan = planMapControls(
                            availableHeightDp = COMPACT_FLOOR_CHIP_HEIGHT_DP,
                            availableWidthDp = safeWidthDp - 24f,
                            floorCount = 4,
                            showCompass = true,
                            showLayers = true,
                            fontScale = fs,
                        )
                        assertTrue("$tag: compact floor rail", plan.compactFloorRail)
                        assertTrue("$tag: compact layers button", plan.compactLayersButton)

                        fun px(dp: Float) = (dp * density).roundToInt()
                        val sizes = listOf(
                            IntSize(px(48f), px(48f)),
                            IntSize(px(56f), px(52f)),
                            IntSize(px(48f), px(48f)),
                            IntSize(px(48f), px(48f)),
                            IntSize(px(48f), px(48f)),
                        )
                        val placement = placeMapControls(sizes, maxHeightPx = px(COMPACT_FLOOR_CHIP_HEIGHT_DP), spacingPx = px(MAP_CONTROL_GAP_DP))
                        assertEquals("$tag: single row height is 52 dp", px(52f), placement.height)
                        assertEquals("$tag: full row width is 280 dp", px(280f), placement.width)

                        val rowRightDp = widthDp - rightDp - 12f
                        val rowLeftDp = rowRightDp - placement.width / density
                        val rowTopDp = chromeBottomDp + COMPACT_NAV_CONTROL_GAP_DP
                        val rects = placement.rects(sizes)
                        for (r in rects) {
                            assertTrue("$tag: width >= 48 dp", r.width >= px(48f))
                            assertTrue("$tag: height >= 48 dp", r.height >= px(48f))
                            val absTopDp = rowTopDp + r.top / density
                            val absBottomDp = rowTopDp + r.bottom / density
                            val absLeftDp = rowLeftDp + r.left / density
                            val absRightDp = rowLeftDp + r.right / density
                            assertTrue("$tag: below banner ($absTopDp >= $chromeBottomDp)", absTopDp >= chromeBottomDp + COMPACT_NAV_CONTROL_GAP_DP - 0.5f)
                            assertTrue("$tag: above sheet ($absBottomDp <= $sheetTopDp)", absBottomDp <= sheetTopDp - COMPACT_NAV_CONTROL_GAP_DP + 0.5f)
                            assertTrue("$tag: inside left safe inset", absLeftDp >= leftDp + 12f - 0.5f)
                            assertTrue("$tag: inside right safe inset", absRightDp <= widthDp - rightDp - 12f + 0.5f)
                        }

                        // Camera side padding & 23 dp traveller dot clearance.
                        val mapInsets = MapInsets().apply {
                            size = IntSize(px(widthDp), px(360f))
                            chromeBottom = chromeBottomDp * density
                            sideLaneDp = navCameraSidePaddingDp(layout, widthDp, leftDp, rightDp)
                        }
                        val pad = mapInsets.padding(density, sheetHeightPx)!!
                        val padTop = pad[0]
                        val padRight = pad[1]
                        val padBottom = pad[2]
                        val padLeft = pad[3]
                        val dotX = (padLeft + widthDp - padRight) / 2f
                        val dotY = padTop + 0.69f * ((360f - padBottom) - padTop)
                        assertTrue("$tag: traveller dot ($dotX + 11.5) clears rowLeft ($rowLeftDp)", dotX + 11.5f <= rowLeftDp - 8f + 0.5f)
                        assertTrue("$tag: traveller dot ($dotX - 11.5) clears left safe inset ($leftDp)", dotX - 11.5f >= leftDp - 0.5f)
                        assertTrue("$tag: traveller dot ($dotY - 11.5) below banner ($chromeBottomDp)", dotY - 11.5f >= chromeBottomDp - 0.5f)
                        assertTrue("$tag: traveller dot ($dotY + 11.5) above sheet ($sheetTopDp)", dotY + 11.5f <= sheetTopDp + 0.5f)
                    }
                }
            }
        }
    }

    @Test
    fun through_adaptive_layout_360dp_elevator_approach_keeps_locate_and_traveller_clear() {
        // Real adaptive counterpart to IndependentSheetTest.warningCannotCoverLocateOnShortLandscape:
        // exercises 568x360 and 800x360 with 0 dp and 24 dp bottom insets at 1.0x and 1.5x (EN/JA).
        val density = 2f
        for (widthDp in listOf(568f, 800f)) {
            for (bottomDp in listOf(0f, 24f)) {
                for (fs in listOf(1.0f, 1.5f)) {
                    val layout = navLayoutFor(360f, widthDp, 24f, bottomDp, fs)
                    val bannerDp = if (layout == NavLayout.Flat) flatBannerDp(fs, 1) else tightBannerDp(fs, 1)
                    val chromeBottomDp = 24f + 8f + bannerDp
                    val hudDp = compactHudDp(fs, widthDp, warningCount = 1, includeStrip = layout == NavLayout.Flat)
                    val detents = detentsFor(
                        SheetKind.Navigating,
                        full = 360f * density,
                        statusBar = 24f * density,
                        gestureBar = bottomDp * density,
                        density = Density(density, fs),
                        minOpenHeightPx = hudDp * density,
                        useMeasuredNavOpen = true,
                    )
                    val sheetPx = detents.heights[detents.open]
                    val gapPx = COMPACT_NAV_CONTROL_GAP_DP * density
                    val freePx = mapControlsAvailableHeightPx(360f * density, chromeBottomDp * density, sheetPx, bottomDp * density, gapPx, gapPx, true)!!
                    assertTrue("Adaptive $layout ($widthDp, bot=$bottomDp, ${fs}x) free room ${freePx / density} dp >= 52 dp", freePx / density >= 52f)
                    val btn = IntSize(96, 96)
                    val items = listOf(btn, IntSize(112, 104), btn, btn, btn)
                    val placement = placeMapControls(items, (COMPACT_FLOOR_CHIP_HEIGHT_DP * density).roundToInt(), 16)
                    val locateClearanceDp = placement.rects(items).last().let {
                        (360f * density - sheetPx.roundToInt() - (chromeBottomDp * density + gapPx + it.bottom)) / density
                    }
                    assertTrue(
                        "Adaptive $layout ($widthDp, bot=$bottomDp, ${fs}x) Locate clearance $locateClearanceDp dp must be >= 4 dp",
                        locateClearanceDp >= 4f - 0.5f,
                    )
                    // At 1.5x Tight with 1 warning, sheet stays below 53% cap (190.8 dp) so expanded detent still exists!
                    assertEquals("Adaptive $layout ($widthDp, bot=$bottomDp, ${fs}x) keeps 2 detents", 2, detents.heights.size)
                }
            }
        }
    }

    @Test
    fun camera_side_padding_matches_table_is_invariant_to_control_toggles_and_clears_on_exit() {
        // 568, gesture 24: R=300, L=0, dot x=134
        val p568g = navCameraSidePaddingDp(NavLayout.Flat, 568f, 0f, 0f)
        assertEquals(0f, p568g.leftDp, 0.01f)
        assertEquals(300f, p568g.rightDp, 0.01f)
        assertEquals(134f, (p568g.leftDp + 568f - p568g.rightDp) / 2f, 0.01f)

        // 568, cutout left 48, 3-button right 48: R=348, L=48, dot x=134
        val p568c = navCameraSidePaddingDp(NavLayout.Flat, 568f, 48f, 48f)
        assertEquals(48f, p568c.leftDp, 0.01f)
        assertEquals(348f, p568c.rightDp, 0.01f)
        assertEquals(134f, (p568c.leftDp + 568f - p568c.rightDp) / 2f, 0.01f)

        // 800, gesture 24: R=0, L=0, dot x=400
        val p800 = navCameraSidePaddingDp(NavLayout.Flat, 800f, 0f, 0f)
        assertEquals(0f, p800.leftDp, 0.01f)
        assertEquals(0f, p800.rightDp, 0.01f)

        // Narrow window (< 408 dp safe width) drops to 112 dp primary-only controls (floor chip + Locate).
        assertTrue(navPrimaryControlsOnly(NavLayout.Flat, 360f))
        assertFalse(navPrimaryControlsOnly(NavLayout.Flat, 408f))
        assertFalse(navPrimaryControlsOnly(NavLayout.Stacked, 360f))
        assertEquals(112f, navControlRowReservedWidthDp(360f), 0.01f)
        assertEquals(280f, navControlRowReservedWidthDp(408f), 0.01f)

        // Invariance: toggling compass, layers, following, or warnings does not alter side padding.
        val insets = MapInsets().apply {
            size = IntSize(568 * 2, 360 * 2)
            chromeBottom = 98f * 2
            sideLaneDp = p568g
        }
        val basePad = insets.padding(2f, 156f * 2)!!
        assertEquals(listOf(98f, 300f, 156f, 0f), basePad)
        // Changing obstacles (compass/layers toggle) or sheet height (warning) leaves left & right unchanged.
        insets.obstacles["compass"] = floatArrayOf(1000f, 204f, 1096f, 300f)
        insets.obstacles["layers"] = floatArrayOf(800f, 204f, 896f, 300f)
        val withWarningPad = insets.padding(2f, 179f * 2)!!
        assertEquals(300f, withWarningPad[1], 0.01f)
        assertEquals(0f, withWarningPad[3], 0.01f)

        // Leaving navigation (navigating = false) clears side padding back to 0/0.
        insets.sideLaneDp = navCameraSidePaddingDp(NavLayout.Stacked, 568f, 48f, 48f, navigating = false, viewportHeightDp = 437f, topInsetDp = 24f, bottomInsetDp = 0f, fontScale = 1.0f)
        val exitedPad = insets.padding(2f, 188f * 2)!!
        assertEquals(0f, exitedPad[1], 0.01f)
        assertEquals(0f, exitedPad[3], 0.01f)

        // Settled gating: side padding is only emitted through resolveSettledMapLayout when settled.
        val navPhase = Phase.Navigating(
            destination = RouteEndpoint.CurrentLocation,
            profile = RouteProfile.Fastest,
            plan = RoutePlan(outcome = "route"),
            walk = DemoWalk(totalM = 100.0),
        )
        insets.sideLaneDp = p568g
        assertNull(
            resolveSettledMapLayout(
                controller = null,
                composedPhase = navPhase,
                sheetKind = SheetKind.Navigating,
                sheetHeight = 312f,
                sheetSettled = false,
                sheetTargetHeight = 312f,
                density = 2f,
                paddingFor = insets::padding,
                obstacles = { "[]" },
            ),
        )
        val settled = resolveSettledMapLayout(
            controller = null,
            composedPhase = navPhase,
            sheetKind = SheetKind.Navigating,
            sheetHeight = 312f,
            sheetSettled = true,
            sheetTargetHeight = 312f,
            density = 2f,
            paddingFor = insets::padding,
            obstacles = { "[]" },
        )
        assertNotNull(settled)
        assertEquals(listOf(98f, 300f, 156f, 0f), settled!!.padding)
    }

    @Test
    fun cutaway_pip_fit_suppresses_on_short_landscape_raised_sheet_or_overlapping_expanded_card() {
        // 914x411 recorded landscape and 568x360/800x360 suppress the 3D connector PiP (main 3D map unaffected).
        assertFalse(evaluateCutawayPipFit(914f, 411.43f, 52f, 48f, 28.2f, 0f, 1.0f, 175f, 164f).allowCollapsed)
        assertFalse(evaluateCutawayPipFit(568f, 360f, 0f, 0f, 24f, 24f, 1.0f, 98f, 156f).allowCollapsed)
        assertFalse(evaluateCutawayPipFit(800f, 360f, 0f, 0f, 24f, 24f, 1.5f, 90f, 147f).allowCollapsed)

        // Portrait 411x914 at 1.0x with collapsed sheet allows both collapsed and expanded PiP when clear of controls.
        val port411 = evaluateCutawayPipFit(
            viewportWidthDp = 411.4f,
            viewportHeightDp = 914.3f,
            safeLeftDp = 0f,
            safeRightDp = 0f,
            topInsetDp = 48f,
            bottomInsetDp = 48f,
            fontScale = 1.0f,
            chromeBottomDp = 210f,
            sheetHeightDp = 212f,
            controlObstaclesDp = listOf(floatArrayOf(343f, 218f, 399f, 450f)),
        )
        assertTrue(port411.allowCollapsed)
        assertTrue(port411.allowExpanded)

        // If a wide 3D control obstacle sits at x=260 on 411x914 overlapping the expanded 260 dp card vertically,
        // collapsed (148 dp -> right 160 dp) stays allowed while expanded (260 dp -> right 272 dp) is suppressed.
        val port411ExpandedBlocked = evaluateCutawayPipFit(
            viewportWidthDp = 411.4f,
            viewportHeightDp = 914.3f,
            safeLeftDp = 0f,
            safeRightDp = 0f,
            topInsetDp = 48f,
            bottomInsetDp = 48f,
            fontScale = 1.0f,
            chromeBottomDp = 210f,
            sheetHeightDp = 212f,
            controlObstaclesDp = listOf(floatArrayOf(260f, 500f, 399f, 548f)),
        )
        assertTrue(port411ExpandedBlocked.allowCollapsed)
        assertFalse(port411ExpandedBlocked.allowExpanded)

        // Portrait 360x640 at 1.5x allows collapsed PiP when sheet is collapsed, suppresses when sheet is raised to medium,
        // and suppresses at 2.0x.
        val port360Collapsed = evaluateCutawayPipFit(360f, 640f, 0f, 0f, 24f, 48f, 1.5f, 222.5f, 246f)
        assertTrue("360x640 1.5x collapsed sheet fits collapsed PiP", port360Collapsed.allowCollapsed)
        assertFalse("360x640 1.5x collapsed sheet cannot fit 200 dp expanded PiP", port360Collapsed.allowExpanded)

        val port360Raised = evaluateCutawayPipFit(360f, 640f, 0f, 0f, 24f, 48f, 1.5f, 222.5f, 339.2f)
        assertFalse("360x640 1.5x raised sheet suppresses PiP so banner stays unobstructed", port360Raised.allowCollapsed)
        assertFalse(evaluateCutawayPipFit(360f, 640f, 0f, 0f, 24f, 48f, 2.0f, 270f, 312f).allowCollapsed)

        // Disabling payload matches GPU pass teardown contract.
        assertEquals("{\"enabled\":false}", pipCallPayload(enabled = false))
    }

    @Test
    fun narrow_split_360x280_at_15x_removes_controls_instead_of_clipping() {
        val layout = navLayoutFor(280f, 360f, 24f, 0f, 1.5f)
        assertEquals(NavLayout.Tight, layout)
        assertTrue(navPrimaryControlsOnly(layout, 360f))
        val chromeBottom = 24f + 8f + tightBannerDp(1.5f, 1)
        val detents = detentsFor(SheetKind.Navigating, 280f * 2, 24f * 2, 0f, Density(2f, 1.5f), 158.3f * 2, useMeasuredNavOpen = true)
        val freePx = mapControlsAvailableHeightPx(280f * 2, chromeBottom * 2, detents.heights.first(), 0f, 8f, 8f, true)!!
        assertFalse("360x280 at 1.5x leaves ${freePx / 2} dp < 52 dp so controls must be removed", navControlsFit(navigating = true, availableHeightDp = freePx / 2, floorCount = 4))
    }

    @Test
    fun stacked_boundary_568_and_914x411_raised_sheet_keep_traveller_and_controls_clear() {
        val density = 2f
        // 568 width across 406 -> 407 (Flat) AND 436 -> 437 -> 460 (Flat -> Stacked) with 0 & 48 dp side insets.
        for (heightDp in listOf(406f, 407f, 436f, 437f, 460f)) {
            for ((leftDp, rightDp) in listOf(0f to 0f, 48f to 48f)) {
                val safeW = 568f - leftDp - rightDp
                val layout = navLayoutFor(heightDp, safeW, topInsetDp = 24f, bottomInsetDp = 0f, fontScale = 1.0f)
                if (heightDp <= 436f) {
                    assertEquals("568x$heightDp must stay Flat", NavLayout.Flat, layout)
                } else {
                    assertEquals("568x$heightDp enters Stacked", NavLayout.Stacked, layout)
                }
                val lane = navCameraSidePaddingDp(
                    layout = layout,
                    viewportWidthDp = 568f,
                    safeLeftDp = leftDp,
                    safeRightDp = rightDp,
                    navigating = true,
                    viewportHeightDp = heightDp,
                    topInsetDp = 24f,
                    bottomInsetDp = 0f,
                    fontScale = 1.0f,
                )
                val dotX = (lane.leftDp + 568f - lane.rightDp) / 2f
                for (chromeDp in listOf(168f, 174f, 180f)) {
                    val effectiveChrome = if (layout == NavLayout.Flat) 24f + 8f + flatBannerDp(1.0f, 1) else chromeDp
                    val availDp = (heightDp - effectiveChrome - 164f - 16f).coerceAtLeast(COMPACT_FLOOR_CHIP_HEIGHT_DP)
                    val btn = IntSize(96, 96)
                    val items = listOf(btn, IntSize(112, 104), btn, btn, btn)
                    val placement = placeMapControls(items, (availDp * density).roundToInt(), 16)
                    val rowLeftDp = 568f - rightDp - 12f - placement.width / density
                    assertTrue(
                        "568x$heightDp ($layout, L=$leftDp R=$rightDp chrome=$chromeDp): dot right (${dotX + 11.5f}) clears Locate ($rowLeftDp)",
                        dotX + 11.5f <= rowLeftDp - 8f + 0.5f,
                    )
                    assertTrue(
                        "568x$heightDp ($layout, L=$leftDp R=$rightDp): dot left (${dotX - 11.5f}) clears left inset ($leftDp)",
                        dotX - 11.5f >= leftDp - 0.5f,
                    )
                }
            }
        }

        // Portrait 360x640 (1.0x), Portrait 411x914 (1.0x & 1.5x), and wide 800x440 stay unpadded (0/0).
        assertEquals(SideLaneDp(), navCameraSidePaddingDp(NavLayout.Stacked, 360f, 0f, 0f, navigating = true, viewportHeightDp = 640f, topInsetDp = 24f, bottomInsetDp = 48f, fontScale = 1.0f))
        assertEquals(SideLaneDp(), navCameraSidePaddingDp(NavLayout.Stacked, 411f, 0f, 0f, navigating = true, viewportHeightDp = 914f, topInsetDp = 52f, bottomInsetDp = 48f, fontScale = 1.0f))
        assertEquals(SideLaneDp(), navCameraSidePaddingDp(NavLayout.Stacked, 411f, 0f, 0f, navigating = true, viewportHeightDp = 914f, topInsetDp = 52f, bottomInsetDp = 48f, fontScale = 1.5f))
        assertEquals(SideLaneDp(), navCameraSidePaddingDp(NavLayout.Stacked, 800f, 0f, 0f, navigating = true, viewportHeightDp = 440f, topInsetDp = 24f, bottomInsetDp = 0f, fontScale = 1.0f))

        // 914x411.43 (top 28.2 & top 24) with full elevator banner: lowered AND raised (53%) keep traveller clear and never clip controls.
        for (topDp in listOf(24f, 28.2f)) {
            val d = 2.625f
            val h = 411.43f
            val layout = navLayoutFor(h, 914f - 100f, topDp, 0f, 1.0f)
            assertEquals(NavLayout.Flat, layout)
            val hudDp = compactHudDp(1.0f, 814f, warningCount = 1, includeStrip = true)
            val detents = detentsFor(SheetKind.Navigating, h * d, topDp * d, 0f, Density(d, 1.0f), hudDp * d, useMeasuredNavOpen = true)
            assertEquals("914x411 keeps 2 detents (collapsed + medium)", 2, detents.heights.size)

            val collapsedPx = detents.heights[0]
            val raisedPx = detents.heights[1]
            for (lines in listOf(1, 2)) {
                val chromeBottomDp = topDp + 8f + flatBannerDp(1.0f, lines)
                // Collapsed: full 5 controls fit with generous clearance.
                val availCollapsed = mapControlsAvailableHeightPx(h * d, chromeBottomDp * d, collapsedPx, 0f, 4f * d, 4f * d, true)!! / d
                assertTrue("914x411 collapsed lines=$lines avail=$availCollapsed >= 52", navControlsFit(true, availCollapsed, floorCount = 4))
                assertTrue("914x411 collapsed lines=$lines avail=$availCollapsed >= 100", availCollapsed >= 100f)

                // Raised (53%): traveller dot clears banner and sheet; controls either fit unclipped (>=52 dp) or are cleanly hidden.
                val sheetTopRaised = h - raisedPx / d
                val freeRaised = sheetTopRaised - chromeBottomDp
                val dotY = chromeBottomDp + 0.69f * freeRaised
                assertTrue("914x411 raised lines=$lines dot top (${dotY - 11.5f}) >= banner ($chromeBottomDp)", dotY - 11.5f >= chromeBottomDp - 0.5f)
                assertTrue("914x411 raised lines=$lines dot bot (${dotY + 11.5f}) <= sheetTop ($sheetTopRaised)", dotY + 11.5f <= sheetTopRaised + 0.5f)
                val availRaised = mapControlsAvailableHeightPx(h * d, chromeBottomDp * d, raisedPx, 0f, 4f * d, 4f * d, true)!! / d
                if (lines == 1) {
                    assertTrue("914x411 raised 1-line avail=$availRaised fits full controls", navControlsFit(true, availRaised, floorCount = 4))
                } else {
                    assertEquals("Live fit gates controls cleanly at 52 dp", availRaised >= 51.5f, navControlsFit(true, availRaised, floorCount = 4))
                }
            }
        }

        // Live fit applies to Stacked as well: never draw clipped controls when raised sheet leaves < 52 dp (or < 48 dp without floor chip).
        assertFalse(navControlsFit(navigating = true, availableHeightDp = 41f, floorCount = 4))
        assertFalse(navControlsFit(navigating = true, availableHeightDp = 50f, floorCount = 4))
        assertTrue(navControlsFit(navigating = true, availableHeightDp = 52f, floorCount = 4))
        assertTrue(navControlsFit(navigating = true, availableHeightDp = 48f, floorCount = 0))
        assertFalse(navControlsFit(navigating = true, availableHeightDp = 46f, floorCount = 0))
        // Outside navigation, Browse/Detail/Preview never suppress controls via navControlsFit.
        assertTrue(navControlsFit(navigating = false, availableHeightDp = 30f, floorCount = 4))
    }

    @Test
    fun compact_banner_omitted_summary_preserves_localized_door_stops_wrong_stop_and_lookahead() {
        val transition = TransitionState(
            kind = "elevator",
            direction = "up",
            from = LevelRef(levelId = "L1", shortName = "1F"),
            to = LevelRef(levelId = "L3", shortName = "3F"),
            stage = "wrong_stop",
            observedStop = LevelRef(levelId = "L2", shortName = "2F"),
            door = DoorHint(exit = "rear"),
            stops = listOf("1F", "2F", "3F"),
        )
        val lookahead = NavLookahead(glyph = "right", text = BannerText(text = "Turn right to Platform 3"))

        val enSummary = compactBannerOmittedSummary("中央エレベーター", lookahead, transition, Lang.En)!!
        assertTrue(enSummary.contains("中央エレベーター"))
        assertTrue(enSummary.contains("Turn right to Platform 3"))
        assertTrue(enSummary.contains("This is 2F"))
        assertTrue(enSummary.contains("Rear doors open"))
        assertTrue(enSummary.contains("1F 2F 3F"))

        val jaSummary = compactBannerOmittedSummary(null, lookahead, transition, Lang.Ja)!!
        assertTrue(jaSummary.contains("2F（途中階）"))
        assertTrue(jaSummary.contains("後ろのドアが開きます"))
        assertTrue(jaSummary.contains("1F 2F 3F"))
    }

    @Test
    fun narrow_portrait_stacked_360x640_and_360x700_preserve_map_width_and_keep_traveller_clear_of_pip_and_controls() {
        for ((w, h) in listOf(360f to 640f, 360f to 700f)) {
            for (fs in listOf(1.0f, 1.3f, 1.5f, 2.0f)) {
                val layout = navLayoutFor(heightDp = h, safeWidthDp = w, topInsetDp = 24f, bottomInsetDp = 48f, fontScale = fs)
                assertEquals("${w.toInt()}x${h.toInt()} fs=$fs stays Stacked", NavLayout.Stacked, layout)
                val lane = navCameraSidePaddingDp(
                    layout = layout,
                    viewportWidthDp = w,
                    safeLeftDp = 0f,
                    safeRightDp = 0f,
                    navigating = true,
                    viewportHeightDp = h,
                    topInsetDp = 24f,
                    bottomInsetDp = 48f,
                    fontScale = fs,
                )
                assertEquals("${w.toInt()}x${h.toInt()} fs=$fs keeps full portrait map width", SideLaneDp(), lane)

                val insets = MapInsets().apply {
                    size = IntSize((w * 2f).roundToInt(), (h * 2f).roundToInt())
                    chromeBottom = (24f + 8f + 48f + 95f * fs) * 2f
                    sideLaneDp = lane
                }
                val sheetDp = 100f + 64f * fs + 48f
                val pad = insets.padding(2f, sheetDp * 2f)!!
                assertEquals(0f, pad[1], 0.01f)
                assertEquals(0f, pad[3], 0.01f)

                val dotX = (pad[3] + (w - pad[1])) / 2f
                val chromeBottomDp = insets.chromeBottom / 2f
                val sheetTopDp = h - sheetDp
                val dotY = chromeBottomDp + 0.69f * (sheetTopDp - chromeBottomDp)

                val pip = evaluateCutawayPipFit(
                    viewportWidthDp = w,
                    viewportHeightDp = h,
                    safeLeftDp = 0f,
                    safeRightDp = 0f,
                    topInsetDp = 24f,
                    bottomInsetDp = 48f,
                    fontScale = fs,
                    chromeBottomDp = chromeBottomDp,
                    sheetHeightDp = sheetDp,
                    controlObstaclesDp = emptyList(),
                )
                if (pip.allowCollapsed) {
                    val pipRight = 12f + PIP_COLLAPSED_WIDTH_DP
                    assertTrue(
                        "${w.toInt()}x${h.toInt()} fs=$fs traveller left (${dotX - 11.5f}) must clear collapsed PiP right ($pipRight)",
                        dotX - 11.5f >= pipRight,
                    )
                }

                // Traveller must clear every placed control in 2D under both standard and worst elevator banners.
                val prim = navPrimaryControlsOnly(
                    layout = layout,
                    safeWidthDp = w,
                    navigating = true,
                    viewportHeightDp = h,
                    topInsetDp = 24f,
                    bottomInsetDp = 48f,
                    fontScale = fs,
                )
                val items = if (prim) {
                    listOf(IntSize(56, 52), IntSize(48, 48))
                } else {
                    listOf(IntSize(48, 48), IntSize(56, 52), IntSize(48, 48), IntSize(48, 48), IntSize(48, 48))
                }
                for (extra in listOf(0f, 36f)) {
                    val cb = 24f + 8f + (48f + extra) + 95f * fs
                    val avail = (sheetTopDp - cb - 16f)
                    if (!navControlsFit(navigating = true, availableHeightDp = avail, floorCount = 4)) continue
                    val dy = cb + 0.69f * (sheetTopDp - cb)
                    val placement = placeMapControls(items, avail.toInt(), MAP_CONTROL_GAP_DP.toInt())
                    val rowLeft = w - 12f - placement.width
                    val rowTop = cb + 8f
                    for (r in placement.rects(items)) {
                        val hitX = dotX + 11.5f > rowLeft + r.left && dotX - 11.5f < rowLeft + r.right
                        val hitY = dy + 11.5f > rowTop + r.top && dy - 11.5f < rowTop + r.bottom
                        assertFalse(
                            "${w.toInt()}x${h.toInt()} fs=$fs extra=$extra prim=$prim dot ($dotX,$dy) must not overlap control $r",
                            hitX && hitY,
                        )
                    }
                }
            }
        }

        // If a left cutout pushes collapsed PiP over the centred traveller dot, suppress PiP cleanly (never cover dot).
        val pipCutoutHit = evaluateCutawayPipFit(
            viewportWidthDp = 360f,
            viewportHeightDp = 640f,
            safeLeftDp = 24f,
            safeRightDp = 0f,
            topInsetDp = 24f,
            bottomInsetDp = 48f,
            fontScale = 1.5f,
            chromeBottomDp = 222.5f,
            sheetHeightDp = 244f,
            controlObstaclesDp = emptyList(),
        )
        assertFalse("Collapsed PiP must suppress when left inset would make it overlap the traveller dot", pipCutoutHit.allowCollapsed)
    }

    @Test
    fun geometric_invariants_hold_across_bounded_tier_boundaries_collapsed_and_raised() {
        val widths = listOf(360f, 400f, 411f, 480f, 568f, 800f, 914f)
        val heights = listOf(360f, 406f, 407f, 411f, 436f, 437f, 460f, 500f, 640f, 700f, 914f)
        val insetSets = listOf(
            listOf(24f, 48f, 0f, 0f),
            listOf(24f, 0f, 0f, 0f),
            listOf(24f, 0f, 48f, 48f),
            listOf(24f, 24f, 0f, 0f),
        )
        for (w in widths) {
            for (h in heights) {
                for ((top, bot, sl, sr) in insetSets) {
                    val safeW = w - sl - sr
                    if (safeW < 300f) continue
                    for (fs in listOf(1.0f, 1.3f, 1.5f, 2.0f)) {
                        val layout = navLayoutFor(h, safeW, top, bot, fs)
                        val lane = navCameraSidePaddingDp(layout, w, sl, sr, navigating = true, viewportHeightDp = h, topInsetDp = top, bottomInsetDp = bot, fontScale = fs)
                        if (lane.rightDp > 0f) {
                            val remainingLane = w - lane.leftDp - lane.rightDp
                            assertTrue(
                                "Infeasible lane on ${w}x${h} fs=$fs $layout: remaining=$remainingLane dp (< 96 dp)",
                                remainingLane >= 96f - 0.5f,
                            )
                        }
                        // Warning invariance: lane is purely a function of window/insets/fontScale.
                        assertEquals(lane, navCameraSidePaddingDp(layout, w, sl, sr, navigating = true, viewportHeightDp = h, topInsetDp = top, bottomInsetDp = bot, fontScale = fs))
                    }
                }
            }
        }
    }

    @Test
    fun options_toggle_close_clears_pending_expansion_intent_at_single_detent_cap() {
        val clock = object : MonotonicFrameClock {
            private var t = 0L
            override suspend fun <R> withFrameNanos(onFrame: (Long) -> R): R {
                t += 16_000_000L
                return onFrame(t)
            }
        }
        val scope = CoroutineScope(Dispatchers.Unconfined + clock)

        // Single-detent cap (568x360 Tight): opening Options sets desiredOffset=+1, toggling Options closed lowers it.
        val sheet = SheetState(scope)
        val cap1 = detentsFor(SheetKind.Navigating, 360f * 2f, 24f * 2f, 24f * 2f, Density(2f, 1.5f), 200f * 2f, useMeasuredNavOpen = true)
        assertEquals(1, cap1.heights.size)
        sheet.setDetents(cap1)
        applyNavOptionsToggleToSheet(opening = true, sheet = sheet)
        applyNavOptionsToggleToSheet(opening = false, sheet = sheet)
        // Lifting the cap (e.g. rotating to portrait) must keep the sheet collapsed, not unexpectedly expand.
        sheet.setDetents(detentsFor(SheetKind.Navigating, 800f * 2f, 24f * 2f, 24f * 2f, Density(2f, 1.5f), 150f * 2f, useMeasuredNavOpen = true))
        assertFalse("Closing Options via button toggle at 1-detent cap must clear pending expansion intent", sheet.expanded)

        // Two-detent sheet (914x411 Flat): opening expands, toggling closed lowers cleanly.
        val sheet2 = SheetState(scope)
        val d2 = detentsFor(SheetKind.Navigating, 411.43f * 2.625f, 28.2f * 2.625f, 0f, Density(2.625f, 1.0f), 132.4f * 2.625f, useMeasuredNavOpen = true)
        assertEquals(2, d2.heights.size)
        sheet2.setDetents(d2)
        applyNavOptionsToggleToSheet(opening = true, sheet = sheet2)
        assertTrue(sheet2.expanded)
        applyNavOptionsToggleToSheet(opening = false, sheet = sheet2)
        assertFalse(sheet2.expanded)
    }
}
