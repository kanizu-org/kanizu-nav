package dev.kanizu.nav.ui

import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.roundToInt

/**
 * Synthetic viewport geometry tests for [MapControls] placement across real portrait, landscape,
 * and small phone dimensions, combining actual [detentsFor] sheet heights with [planMapControls]
 * and [placeMapControls].
 */
class MapControlsLayoutTest {
    private data class Viewport(
        val name: String,
        val widthDp: Float,
        val heightDp: Float,
        val density: Float,
        val statusBarDp: Float,
        val bottomInsetDp: Float,
        val horizontalInsetDp: Float,
        val fontScale: Float = 1f,
        val topBarDp: Float = 56f,
    ) {
        val composeDensity: Density get() = Density(density = density, fontScale = fontScale)
        val widthPx: Float get() = widthDp * density
        val heightPx: Float get() = heightDp * density
        val statusBarPx: Float get() = statusBarDp * density
        val bottomInsetPx: Float get() = bottomInsetDp * density
        val chromeBottomPx: Float get() = (statusBarDp + 8f + topBarDp) * density
        val availableWidthDp: Float get() = widthDp - horizontalInsetDp - 24f // 2 * SnSpace.s3 (12 dp)
    }

    // Matches the PR 122 live emulator (Kanizu_API_36: 1080x2400 @ 420 dpi = 2.625 density).
    private val portraitPhone = Viewport(
        name = "portrait 411x914",
        widthDp = 1080f / 2.625f,
        heightDp = 2400f / 2.625f,
        density = 2.625f,
        statusBarDp = 48f,
        bottomInsetDp = 48f, // 3-button nav bar
        horizontalInsetDp = 0f,
    )
    private val landscapePhone = Viewport(
        name = "landscape 914x411 (3-button nav)",
        widthDp = 2400f / 2.625f,
        heightDp = 1080f / 2.625f,
        density = 2.625f,
        statusBarDp = 24f,
        bottomInsetDp = 0f,
        horizontalInsetDp = 48f, // 3-button nav bar on trailing edge in landscape
    )
    private val landscapePhoneGesture = Viewport(
        name = "landscape 914x411 (gesture bar)",
        widthDp = 2400f / 2.625f,
        heightDp = 1080f / 2.625f,
        density = 2.625f,
        statusBarDp = 24f,
        bottomInsetDp = 24f,
        horizontalInsetDp = 32f, // display cutout on one horizontal edge
    )
    private val smallPortrait = Viewport(
        name = "small portrait 360x640",
        widthDp = 360f,
        heightDp = 640f,
        density = 2f,
        statusBarDp = 24f,
        bottomInsetDp = 48f,
        horizontalInsetDp = 0f,
    )
    private val smallLandscape = Viewport(
        name = "small landscape 640x360",
        widthDp = 640f,
        heightDp = 360f,
        density = 2f,
        statusBarDp = 24f,
        bottomInsetDp = 0f,
        horizontalInsetDp = 48f,
    )

    private data class ScenarioResult(
        val plan: MapControlsPlan,
        val placement: MapControlsPlacement,
        val rects: List<IntRect>,
        val labels: List<String>,
        val availableHeightPx: Int,
        val availableWidthPx: Int,
    )

    private fun runScenario(
        vp: Viewport,
        sheetHeightPx: Float,
        floorCount: Int = 4,
        is3D: Boolean = false,
        showCompass: Boolean = false,
        hasSheet: Boolean = true,
    ): ScenarioResult {
        val d = vp.density
        val gapPx = (MAP_CONTROL_GAP_DP * d).roundToInt()
        val availH = mapControlsAvailableHeightPx(
            viewportHeightPx = vp.heightPx,
            chromeBottomPx = vp.chromeBottomPx,
            sheetHeightPx = sheetHeightPx,
            bottomInsetPx = vp.bottomInsetPx,
            topGapPx = MAP_CONTROL_GAP_DP * d,
            bottomClearancePx = MAP_CONTROL_GAP_DP * d,
            hasSheet = hasSheet,
        )!!
        val availHDp = availH / d
        val plan = planMapControls(
            availableHeightDp = availHDp,
            availableWidthDp = vp.availableWidthDp,
            floorCount = floorCount,
            showCompass = showCompass,
            showLayers = is3D,
            fontScale = vp.fontScale,
        )

        val sizes = mutableListOf<IntSize>()
        val labels = mutableListOf<String>()
        fun px(dp: Float) = (dp * d).roundToInt()

        if (showCompass) {
            labels += "compass"
            sizes += IntSize(px(MAP_CONTROL_BUTTON_DP), px(MAP_CONTROL_BUTTON_DP))
        }
        if (floorCount > 0) {
            labels += if (plan.compactFloorRail) "floorChip" else "floorRail"
            val railH = if (plan.compactFloorRail) COMPACT_FLOOR_CHIP_HEIGHT_DP else fullFloorRailHeightDp(floorCount)
            sizes += IntSize(px(COMPACT_FLOOR_CHIP_WIDTH_DP), px(railH))
        }
        labels += "mode"
        sizes += IntSize(px(MAP_CONTROL_BUTTON_DP), px(MAP_CONTROL_BUTTON_DP))
        if (is3D) {
            labels += "layers"
            val layersW = if (plan.compactLayersButton) MAP_CONTROL_BUTTON_DP else 124f * maxOf(1f, vp.fontScale)
            sizes += IntSize(px(layersW), px(MAP_CONTROL_BUTTON_DP))
        }
        labels += "locate"
        sizes += IntSize(px(MAP_CONTROL_BUTTON_DP), px(MAP_CONTROL_BUTTON_DP))

        val placement = placeMapControls(sizes, maxHeightPx = availH.roundToInt(), spacingPx = gapPx)
        return ScenarioResult(
            plan = plan,
            placement = placement,
            rects = placement.rects(sizes),
            labels = labels,
            availableHeightPx = availH.roundToInt(),
            availableWidthPx = (vp.availableWidthDp * d).roundToInt(),
        )
    }

    private fun assertControlsValid(context: String, result: ScenarioResult, density: Float) {
        val minHitPx = (44f * density).roundToInt()
        for (i in result.rects.indices) {
            val r = result.rects[i]
            val name = result.labels[i]
            assertTrue("$context: $name top (${r.top}) must be >= 0", r.top >= 0)
            assertTrue(
                "$context: $name bottom (${r.bottom}) exceeds unobscured height (${result.availableHeightPx})",
                r.bottom <= result.availableHeightPx,
            )
            assertTrue("$context: $name left (${r.left}) must be >= 0", r.left >= 0)
            assertTrue(
                "$context: $name right (${r.right}) exceeds available width (${result.availableWidthPx})",
                r.right <= result.availableWidthPx,
            )
            assertTrue("$context: $name width (${r.width}) below accessible target ($minHitPx)", r.width >= minHitPx)
            assertTrue("$context: $name height (${r.height}) below accessible target ($minHitPx)", r.height >= minHitPx)
        }
        for (i in result.rects.indices) {
            for (j in i + 1 until result.rects.size) {
                val a = result.rects[i]
                val b = result.rects[j]
                val overlaps = a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
                assertFalse(
                    "$context: ${result.labels[i]} ($a) overlaps ${result.labels[j]} ($b)",
                    overlaps,
                )
            }
        }
    }

    @Test
    fun portrait_browse_and_peek_keep_full_rail_in_single_column() {
        val browse = detentsFor(SheetKind.Browse, portraitPhone.heightPx, portraitPhone.statusBarPx, portraitPhone.bottomInsetPx, portraitPhone.composeDensity)
        for (is3D in listOf(false, true)) {
            val res = runScenario(portraitPhone, browse.heights[browse.open], floorCount = 4, is3D = is3D, showCompass = is3D)
            assertFalse("portrait Browse should keep full rail (is3D=$is3D)", res.plan.compactFloorRail)
            assertFalse("portrait Browse should keep labeled layers (is3D=$is3D)", res.plan.compactLayersButton)
            assertControlsValid("portrait Browse is3D=$is3D", res, portraitPhone.density)
        }

        val results = detentsFor(SheetKind.Results, portraitPhone.heightPx, portraitPhone.statusBarPx, portraitPhone.bottomInsetPx, portraitPhone.composeDensity)
        val peekRes = runScenario(portraitPhone, results.heights.first(), floorCount = 4, is3D = true, showCompass = true)
        assertFalse("portrait Peek keeps full rail", peekRes.plan.compactFloorRail)
        assertControlsValid("portrait Peek 3D+compass", peekRes, portraitPhone.density)
    }

    @Test
    fun portrait_half_height_preview_and_results_keep_locate_above_sheet() {
        val preview = detentsFor(SheetKind.Preview, portraitPhone.heightPx, portraitPhone.statusBarPx, portraitPhone.bottomInsetPx, portraitPhone.composeDensity)
        // Reproduces 15-preview-half.png (3D Preview at medium detent on 1080x2400): Locate must stay above sheet.
        val preview3d = runScenario(portraitPhone, preview.medium, floorCount = 4, is3D = true, showCompass = false)
        assertTrue("portrait 3D Preview half height should collapse floor rail", preview3d.plan.compactFloorRail)
        assertControlsValid("portrait 3D Preview half", preview3d, portraitPhone.density)

        val preview3dCompass = runScenario(portraitPhone, preview.medium, floorCount = 4, is3D = true, showCompass = true)
        assertControlsValid("portrait 3D+Compass Preview half", preview3dCompass, portraitPhone.density)

        val results2d = runScenario(portraitPhone, preview.medium, floorCount = 4, is3D = false)
        assertControlsValid("portrait 2D Results half (4F)", results2d, portraitPhone.density)

        val resultsTall = runScenario(portraitPhone, preview.medium, floorCount = 12, is3D = false)
        assertTrue("portrait Results half on tall station collapses floor rail", resultsTall.plan.compactFloorRail)
        assertControlsValid("portrait 2D Results half (12F)", resultsTall, portraitPhone.density)
    }

    @Test
    fun landscape_browse_keeps_locate_mode_and_floor_selection_above_sheet() {
        // Reproduces 43-land-station-b-settled.png: Browse in landscape must not hide Locate, 2D/3D, or floors.
        for (vp in listOf(landscapePhone, landscapePhoneGesture)) {
            val browse = detentsFor(SheetKind.Browse, vp.heightPx, vp.statusBarPx, vp.bottomInsetPx, vp.composeDensity)
            for (is3D in listOf(false, true)) {
                val res = runScenario(vp, browse.heights[browse.open], floorCount = 4, is3D = is3D, showCompass = is3D)
                assertTrue("${vp.name} Browse should use compact floor chip", res.plan.compactFloorRail)
                assertControlsValid("${vp.name} Browse is3D=$is3D", res, vp.density)
            }
        }
    }

    @Test
    fun landscape_half_results_preview_and_low_peek_keep_all_controls_unobscured() {
        for (vp in listOf(landscapePhone, landscapePhoneGesture)) {
            val detents = detentsFor(SheetKind.Preview, vp.heightPx, vp.statusBarPx, vp.bottomInsetPx, vp.composeDensity)
            // Reproduces 40-land-after-chip.png (half height).
            for (is3D in listOf(false, true)) {
                val half = runScenario(vp, detents.medium, floorCount = 4, is3D = is3D, showCompass = is3D)
                assertTrue("${vp.name} half height collapses floor rail", half.plan.compactFloorRail)
                assertControlsValid("${vp.name} half is3D=$is3D", half, vp.density)

                // Reproduces 41-land-results-peek.png (low handle / peek).
                val peek = runScenario(vp, detents.heights.first(), floorCount = 4, is3D = is3D, showCompass = is3D)
                assertControlsValid("${vp.name} peek is3D=$is3D", peek, vp.density)
            }
        }
    }

    @Test
    fun landscape_navigating_with_taller_banner_stays_above_nav_sheet() {
        // On 914x411 with a side 3-button bar (0 dp bottom inset), navLayoutFor selects Flat so both
        // collapsed and raised (53%) sheets clear the elevator banner, controls, and traveller dot.
        val flatNavVp = landscapePhone.copy(topBarDp = 82f)
        assertEquals(
            NavLayout.Flat,
            navLayoutFor(
                heightDp = flatNavVp.heightDp,
                safeWidthDp = flatNavVp.widthDp - flatNavVp.horizontalInsetDp,
                topInsetDp = flatNavVp.statusBarDp,
                bottomInsetDp = flatNavVp.bottomInsetDp,
                fontScale = flatNavVp.fontScale,
            ),
        )
        val flatSideDetents = detentsFor(
            SheetKind.Navigating,
            flatNavVp.heightPx,
            flatNavVp.statusBarPx,
            flatNavVp.bottomInsetPx,
            flatNavVp.composeDensity,
            minOpenHeightPx = 132.4f * flatNavVp.density,
            useMeasuredNavOpen = true,
        )
        val flatSideRes = runScenario(flatNavVp, flatSideDetents.heights[flatSideDetents.open], floorCount = 4, is3D = true, showCompass = true)
        assertTrue("landscape Flat Navigating forces compact floor chip (AllFloorsSheet on tap)", flatSideRes.plan.compactFloorRail)
        assertControlsValid("landscape Flat Navigating 3D+compass (914x411)", flatSideRes, flatNavVp.density)

        // Taller landscape (>= 437 dp at top=24, bot=0, 1.0x) stays Stacked and fits all controls above the collapsed sheet.
        val stackedNavVp = landscapePhone.copy(heightDp = 450f, topBarDp = 143f)
        assertEquals(
            NavLayout.Stacked,
            navLayoutFor(
                heightDp = stackedNavVp.heightDp,
                safeWidthDp = stackedNavVp.widthDp - stackedNavVp.horizontalInsetDp,
                topInsetDp = stackedNavVp.statusBarDp,
                bottomInsetDp = stackedNavVp.bottomInsetDp,
                fontScale = stackedNavVp.fontScale,
            ),
        )
        val navDetents = detentsFor(SheetKind.Navigating, stackedNavVp.heightPx, stackedNavVp.statusBarPx, stackedNavVp.bottomInsetPx, stackedNavVp.composeDensity)
        val res = runScenario(stackedNavVp, navDetents.heights[navDetents.open], floorCount = 4, is3D = true, showCompass = true)
        assertTrue("landscape Stacked Navigating forces compact floor chip", res.plan.compactFloorRail)
        assertControlsValid("landscape Stacked Navigating 3D+compass (175 dp chrome)", res, stackedNavVp.density)

        val warnDetents = detentsFor(
            SheetKind.Navigating,
            stackedNavVp.heightPx,
            stackedNavVp.statusBarPx,
            stackedNavVp.bottomInsetPx,
            stackedNavVp.composeDensity,
            minOpenHeightPx = 164f * stackedNavVp.density,
        )
        val warnRes = runScenario(stackedNavVp, warnDetents.heights[warnDetents.open], floorCount = 4, is3D = true, showCompass = true)
        assertTrue("landscape Stacked Navigating with warning uses compact floor chip", warnRes.plan.compactFloorRail)
        assertControlsValid("landscape Stacked Navigating warning 3D+compass (175 dp chrome)", warnRes, stackedNavVp.density)

        // With a 24 dp gesture bar on 914x411, navLayoutFor selects Flat (66 dp 1-line / 82 dp 2-line banner, 132.4 dp HUD, 4 dp gaps).
        val gestureNavVp = landscapePhoneGesture.copy(topBarDp = 82f)
        assertEquals(
            NavLayout.Flat,
            navLayoutFor(
                heightDp = gestureNavVp.heightDp,
                safeWidthDp = gestureNavVp.widthDp - gestureNavVp.horizontalInsetDp,
                topInsetDp = gestureNavVp.statusBarDp,
                bottomInsetDp = gestureNavVp.bottomInsetDp,
                fontScale = gestureNavVp.fontScale,
            ),
        )
        val flatDetents = detentsFor(
            SheetKind.Navigating,
            gestureNavVp.heightPx,
            gestureNavVp.statusBarPx,
            gestureNavVp.bottomInsetPx,
            gestureNavVp.composeDensity,
            minOpenHeightPx = 132.4f * gestureNavVp.density,
            useMeasuredNavOpen = true,
        )
        val flatRes = runScenario(gestureNavVp, flatDetents.heights[flatDetents.open], floorCount = 4, is3D = true, showCompass = true)
        assertControlsValid("landscape gesture Flat Navigating 3D+compass", flatRes, gestureNavVp.density)
    }

    @Test
    fun small_portrait_and_small_landscape_viewports_fit_all_sheet_states() {
        for (vp in listOf(smallPortrait, smallLandscape)) {
            val browse = detentsFor(SheetKind.Browse, vp.heightPx, vp.statusBarPx, vp.bottomInsetPx, vp.composeDensity)
            val preview = detentsFor(SheetKind.Preview, vp.heightPx, vp.statusBarPx, vp.bottomInsetPx, vp.composeDensity)
            for (is3D in listOf(false, true)) {
                assertControlsValid(
                    "${vp.name} Browse is3D=$is3D",
                    runScenario(vp, browse.heights[browse.open], floorCount = 4, is3D = is3D, showCompass = is3D),
                    vp.density,
                )
                assertControlsValid(
                    "${vp.name} half is3D=$is3D",
                    runScenario(vp, preview.medium, floorCount = 4, is3D = is3D, showCompass = is3D),
                    vp.density,
                )
                assertControlsValid(
                    "${vp.name} peek is3D=$is3D",
                    runScenario(vp, preview.heights.first(), floorCount = 4, is3D = is3D, showCompass = is3D),
                    vp.density,
                )
            }
        }
    }

    @Test
    fun live_sheet_drag_keeps_controls_valid_at_every_intermediate_height() {
        for (vp in listOf(portraitPhone, landscapePhone)) {
            val detents = detentsFor(SheetKind.Preview, vp.heightPx, vp.statusBarPx, vp.bottomInsetPx, vp.composeDensity)
            val peek = detents.heights.first()
            val medium = detents.medium
            for (step in 0..10) {
                val h = peek + (medium - peek) * (step / 10f)
                val res = runScenario(vp, h, floorCount = 4, is3D = true, showCompass = false)
                assertControlsValid("${vp.name} drag step=$step h=$h", res, vp.density)
            }
        }
    }

    @Test
    fun full_sheet_large_detent_clamps_to_medium_without_jitter() {
        val detents = detentsFor(SheetKind.Preview, portraitPhone.heightPx, portraitPhone.statusBarPx, portraitPhone.bottomInsetPx, portraitPhone.composeDensity)
        val atMedium = mapControlsAvailableHeightPx(
            viewportHeightPx = portraitPhone.heightPx,
            chromeBottomPx = portraitPhone.chromeBottomPx,
            sheetHeightPx = detents.medium,
            bottomInsetPx = portraitPhone.bottomInsetPx,
            topGapPx = MAP_CONTROL_GAP_DP * portraitPhone.density,
            bottomClearancePx = MAP_CONTROL_GAP_DP * portraitPhone.density,
            hasSheet = true,
        )!!
        val atLarge = mapControlsAvailableHeightPx(
            viewportHeightPx = portraitPhone.heightPx,
            chromeBottomPx = portraitPhone.chromeBottomPx,
            sheetHeightPx = detents.large,
            bottomInsetPx = portraitPhone.bottomInsetPx,
            topGapPx = MAP_CONTROL_GAP_DP * portraitPhone.density,
            bottomClearancePx = MAP_CONTROL_GAP_DP * portraitPhone.density,
            hasSheet = true,
        )!!
        assertEquals(atMedium, atLarge, 0.01f)
    }

    @Test
    fun pick_on_map_and_unmeasured_viewport_handle_boundaries_cleanly() {
        assertNull(
            mapControlsAvailableHeightPx(
                viewportHeightPx = 0f,
                chromeBottomPx = 0f,
                sheetHeightPx = 0f,
                bottomInsetPx = 0f,
                topGapPx = 16f,
                bottomClearancePx = 16f,
                hasSheet = true,
            ),
        )
        // PickOnMap has no sheet; bottom boundary respects navigation bar inset only.
        val pickAvail = mapControlsAvailableHeightPx(
            viewportHeightPx = portraitPhone.heightPx,
            chromeBottomPx = portraitPhone.chromeBottomPx,
            sheetHeightPx = 1000f,
            bottomInsetPx = portraitPhone.bottomInsetPx,
            topGapPx = MAP_CONTROL_GAP_DP * portraitPhone.density,
            bottomClearancePx = MAP_CONTROL_GAP_DP * portraitPhone.density,
            hasSheet = false,
        )!!
        val expected = portraitPhone.heightPx - portraitPhone.bottomInsetPx - MAP_CONTROL_GAP_DP * portraitPhone.density - (portraitPhone.chromeBottomPx + MAP_CONTROL_GAP_DP * portraitPhone.density)
        assertEquals(expected, pickAvail, 0.01f)

        // Single-floor station never triggers compact floor chip even in tight landscape.
        val singleFloorPlan = planMapControls(
            availableHeightDp = 89f,
            availableWidthDp = 842f,
            floorCount = 1,
            showCompass = false,
            showLayers = false,
        )
        assertFalse(singleFloorPlan.compactFloorRail)
    }

    @Test
    fun locate_is_unobscured_and_tappable_at_tested_landscape_browse_height() {
        // Matches nav-122-landscape OpeningCameraTest LANDSCAPE geometry: 800x360 dp, chromeBottom 88 dp,
        // Browse sheet 180 dp (sheet top at 180 dp, 92 dp free between chrome and sheet), Peek 60 dp.
        val testedLandscape = Viewport(
            name = "tested landscape 800x360 (Browse 180 dp)",
            widthDp = 800f,
            heightDp = 360f,
            density = 2f,
            statusBarDp = 24f,
            bottomInsetDp = 0f,
            horizontalInsetDp = 48f,
            topBarDp = 56f, // statusBar 24 + pad 8 + topBar 56 = chromeBottom 88 dp
        )
        assertEquals(88f * testedLandscape.density, testedLandscape.chromeBottomPx, 0.01f)
        for (sheetDp in listOf(180f, 60f)) {
            for (is3D in listOf(false, true)) {
                val res = runScenario(testedLandscape, sheetHeightPx = sheetDp * testedLandscape.density, floorCount = 4, is3D = is3D, showCompass = is3D)
                assertControlsValid("tested landscape sheet=${sheetDp}dp is3D=$is3D", res, testedLandscape.density)
                val locateIdx = res.labels.indexOf("locate")
                assertTrue("Locate control must be present", locateIdx >= 0)
                val locateRect = res.rects[locateIdx]
                val minTapPx = (MAP_CONTROL_BUTTON_DP * testedLandscape.density).roundToInt()
                assertTrue("Locate width (${locateRect.width}) must retain 48 dp hit target", locateRect.width >= minTapPx)
                assertTrue("Locate height (${locateRect.height}) must retain 48 dp hit target", locateRect.height >= minTapPx)
                val locateRootBottomPx = testedLandscape.chromeBottomPx + (MAP_CONTROL_GAP_DP * testedLandscape.density) + locateRect.bottom
                val sheetTopPx = testedLandscape.heightPx - sheetDp * testedLandscape.density
                assertTrue(
                    "Locate bottom ($locateRootBottomPx px) must clear sheet top ($sheetTopPx px)",
                    locateRootBottomPx <= sheetTopPx - (MAP_CONTROL_GAP_DP * testedLandscape.density) + 1f,
                )
            }
        }
    }

    @Test
    fun layers_popover_width_scales_with_font_scale_within_screen_bounds() {
        assertEquals(210f, layersPopupWidthDp(1.0f, maxAvailableWidthDp = 890f), 0.01f)
        // At 1.5x font scale in landscape, 210 dp leaves only ~77 dp per tab and clips "Single floor" to "Single".
        val wide15 = layersPopupWidthDp(1.5f, maxAvailableWidthDp = 890f)
        assertTrue("1.5x landscape layers popover ($wide15 dp) must widen to fit 'Single floor'", wide15 >= 280f)
        assertTrue("1.5x layers popover ($wide15 dp) must stay compact (<= 300 dp)", wide15 <= 300f)
        // On a narrow 320 dp screen, stay within available width minus margin.
        val narrow15 = layersPopupWidthDp(1.5f, maxAvailableWidthDp = 296f)
        assertTrue("narrow screen popover ($narrow15 dp) must fit inside available width", narrow15 <= 272f)
    }

    @Test
    fun navigating_drag_and_warning_remeasurement_keep_controls_non_overlapping_across_heights() {
        val navPortrait = portraitPhone.copy(topBarDp = 92f)
        val navLandscape = landscapePhone.copy(topBarDp = 92f)
        for (vp in listOf(navPortrait, navLandscape)) {
            val d132 = detentsFor(SheetKind.Navigating, vp.heightPx, vp.statusBarPx, vp.bottomInsetPx, vp.composeDensity, minOpenHeightPx = 132f * vp.density)
            val d164 = detentsFor(SheetKind.Navigating, vp.heightPx, vp.statusBarPx, vp.bottomInsetPx, vp.composeDensity, minOpenHeightPx = 164f * vp.density)
            val heights = listOf(
                d132.heights.first(),
                d164.heights.first(),
                (d164.heights.first() + d164.medium) / 2f,
                d164.medium,
            )
            for (h in heights) {
                val res = runScenario(vp, sheetHeightPx = h, floorCount = 4, is3D = true, showCompass = true)
                assertControlsValid("${vp.name} nav h=${h / vp.density}dp", res, vp.density)
            }
        }
    }
}
