package dev.kanizu.nav

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTouchInput
import androidx.test.ext.junit.runners.AndroidJUnit4
import dev.kanizu.nav.core.FloorGroup
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.state.CutawayMode
import dev.kanizu.nav.state.FloorRailModel
import dev.kanizu.nav.state.RailFloor
import dev.kanizu.nav.ui.FloorRail
import dev.kanizu.nav.ui.MapControls
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** The compact rail and the Single floor / All floors toggle, driven in Compose on the device. */
@RunWith(AndroidJUnit4::class)
class FloorRailComposeTest {
    @get:Rule val compose = createComposeRule()

    // 12 storeys bottom-up as floor indices: B2 B1 1F 2F … 7F 28F 29F 30F.
    private val names = listOf("B2", "B1", "1F", "2F", "3F", "4F", "5F", "6F", "7F", "28F", "29F", "30F")
    private val ordinals = listOf(-2, -1, 1, 2, 3, 4, 5, 6, 7, 28, 29, 30)
    private val floors = names.mapIndexed { i, n -> FloorGroup(canonicalLevelId = "L$i", levelIds = listOf("L$i"), shortName = n, zM = i * 4.0) }
    private val rail = names.indices.reversed().map { RailFloor(it, ordinals[it]) }

    @Test
    fun a_tall_station_gets_a_scrollable_rail_without_steppers_and_pinned_all_floors() {
        var active by mutableIntStateOf(names.indexOf("5F"))
        compose.setContent {
            FloorRail(floors, rail, active, routeFloors = setOf(names.indexOf("30F")), counts = emptyMap(), stacked = emptySet(), lang = Lang.En, onFloor = { active = it })
        }
        // Stepper arrows are gone; all floors live inside the bounded scrollable rail.
        compose.onNodeWithTag("rail-step-up").assertDoesNotExist()
        compose.onNodeWithTag("rail-step-down").assertDoesNotExist()
        compose.onNodeWithTag("rail-scroll-list").assertIsDisplayed()
        compose.onNodeWithTag("rail-all-floors").assertIsDisplayed()
        compose.onNodeWithTag("rail-floor-5F").assertIsDisplayed().assertIsSelected()
        for (n in names) compose.onNodeWithTag("rail-floor-$n").assertExists()

        // The route touches 30F, scrolled off above the active 5F window: top edge cue shows route.
        compose.onNodeWithTag("rail-offscreen-above-route", useUnmergedTree = true).assertExists()
        compose.onNodeWithTag("rail-offscreen-below-route", useUnmergedTree = true).assertDoesNotExist()

        // Scroll directly to distant top and bottom floors without steppers.
        compose.onNodeWithTag("rail-floor-28F").performScrollTo().assertIsDisplayed().performClick()
        assertEquals(names.indexOf("28F"), active)
        compose.onNodeWithTag("rail-floor-B2").performScrollTo().assertIsDisplayed().performClick()
        assertEquals(names.indexOf("B2"), active)
    }

    @Test
    fun every_floor_is_one_tap_away_in_the_all_floors_sheet() {
        var active by mutableIntStateOf(names.indexOf("5F"))
        compose.setContent { FloorRail(floors, rail, active, emptySet(), emptyMap(), emptySet(), Lang.En, onFloor = { active = it }) }
        compose.onNodeWithTag("rail-all-floors").assertIsDisplayed().performClick()
        compose.onNodeWithTag("all-floors-sheet").assertIsDisplayed()
        compose.onNodeWithTag("grid-floor-B2").performClick()
        assertEquals(names.indexOf("B2"), active)
        compose.onNodeWithTag("all-floors-sheet").assertDoesNotExist()
    }

    @Test
    fun six_storeys_or_fewer_keep_the_full_rail_without_scroll_or_grid() {
        val short = rail.filter { it.index < 6 }
        compose.setContent { FloorRail(floors, short, 2, emptySet(), emptyMap(), emptySet(), Lang.En, onFloor = {}) }
        compose.onNodeWithTag("rail-step-up").assertDoesNotExist()
        compose.onNodeWithTag("rail-step-down").assertDoesNotExist()
        compose.onNodeWithTag("rail-scroll-list").assertDoesNotExist()
        compose.onNodeWithTag("rail-all-floors").assertDoesNotExist()
        for (n in names.take(6)) compose.onNodeWithTag("rail-floor-$n").assertIsDisplayed()
    }

    @Test
    fun layers_popover_starts_collapsed_and_toggles() {
        var mode by mutableStateOf(CutawayMode.Stack)
        var explode by mutableFloatStateOf(FloorRailModel.DEFAULT_EXPLODE)
        compose.setContent {
            MapControls(
                floors = floors, rail = rail, activeFloor = names.indexOf("5F"), routeFloors = emptySet(), railFloors = null,
                is3D = true, showRecenter = false, lang = Lang.En, onFloor = {}, onMode = {}, onRecenter = {}, onObstacle = { _, _ -> },
                cutawayMode = mode, explode = explode, onCutawayMode = { mode = it }, onExplode = { explode = it },
            )
        }
        // Starts collapsed even when mode is Stack.
        compose.onNodeWithTag("layers-spread").assertDoesNotExist()

        // Tap toggle opens the popover with both mode buttons.
        compose.onNodeWithTag("layers-toggle").performClick()
        compose.onNodeWithTag("layers-mode-single").assertIsDisplayed()
        compose.onNodeWithTag("layers-mode-stack").assertIsDisplayed()
        // Already in Stack mode: spread slider and hint are shown.
        compose.onNodeWithTag("layers-spread").assertIsDisplayed()
        compose.onNodeWithTag("layers-hint").assertIsDisplayed()

        // Tap toggle again: popover collapses, mode stays Stack.
        compose.onNodeWithTag("layers-toggle").performClick()
        compose.onNodeWithTag("layers-spread").assertDoesNotExist()
        assertEquals(CutawayMode.Stack, mode)
    }

    @Test
    fun layers_popover_switches_to_single_floor_and_collapses() {
        var mode by mutableStateOf(CutawayMode.Stack)
        var explode by mutableFloatStateOf(FloorRailModel.DEFAULT_EXPLODE)
        compose.setContent {
            MapControls(
                floors = floors, rail = rail, activeFloor = names.indexOf("5F"), routeFloors = emptySet(), railFloors = null,
                is3D = true, showRecenter = false, lang = Lang.En, onFloor = {}, onMode = {}, onRecenter = {}, onObstacle = { _, _ -> },
                cutawayMode = mode, explode = explode, onCutawayMode = { mode = it }, onExplode = { explode = it },
            )
        }
        compose.onNodeWithTag("layers-toggle").performClick()
        compose.onNodeWithTag("layers-mode-single").performClick()
        assertEquals(CutawayMode.SingleFloor, mode)
        compose.onNodeWithTag("layers-spread").assertDoesNotExist()
        compose.onNodeWithTag("layers-popup").assertDoesNotExist()
    }

    @Test
    fun layers_popover_collapses_on_active_floor_change() {
        var active by mutableIntStateOf(names.indexOf("5F"))
        var mode by mutableStateOf(CutawayMode.Stack)
        var explode by mutableFloatStateOf(FloorRailModel.DEFAULT_EXPLODE)
        compose.setContent {
            MapControls(
                floors = floors, rail = rail, activeFloor = active, routeFloors = emptySet(), railFloors = null,
                is3D = true, showRecenter = false, lang = Lang.En, onFloor = { active = it }, onMode = {}, onRecenter = {}, onObstacle = { _, _ -> },
                cutawayMode = mode, explode = explode, onCutawayMode = { mode = it }, onExplode = { explode = it },
            )
        }
        compose.onNodeWithTag("layers-toggle").performClick()
        compose.onNodeWithTag("layers-spread").assertIsDisplayed()
        // Pick a different floor from the rail.
        compose.onNodeWithTag("rail-floor-4F").performClick()
        compose.onNodeWithTag("layers-spread").assertDoesNotExist()
        assertEquals(CutawayMode.Stack, mode)
    }

    @Test
    fun real_touch_with_sub_slop_move_selects_rail_cell() {
        var active by mutableIntStateOf(names.indexOf("5F"))
        compose.setContent {
            FloorRail(floors, rail, active, emptySet(), emptyMap(), emptySet(), Lang.En, onFloor = { active = it })
        }
        compose.onNodeWithTag("rail-floor-4F").assertIsDisplayed().performTouchInput {
            down(center)
            moveBy(Offset(0f, 1f))
            up()
        }
        assertEquals(names.indexOf("4F"), active)
    }

    @Test
    fun real_touch_with_sub_slop_move_expands_nav_floor_chip() {
        var active by mutableIntStateOf(names.indexOf("5F"))
        compose.setContent {
            FloorRail(floors, rail, active, emptySet(), emptyMap(), emptySet(), Lang.En, onFloor = { active = it }, navigating = true)
        }
        compose.onNodeWithTag("nav.floorChip").assertIsDisplayed().performTouchInput {
            down(center)
            moveBy(Offset(0f, 1f))
            up()
        }
        compose.onNodeWithTag("floor-rail").assertIsDisplayed()
        compose.onNodeWithTag("rail-floor-4F").assertIsDisplayed().performTouchInput {
            down(center)
            moveBy(Offset(0f, 1f))
            up()
        }
        assertEquals(names.indexOf("4F"), active)
    }
}
