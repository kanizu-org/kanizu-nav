package dev.kanizu.nav

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import dev.kanizu.nav.core.BannerText
import dev.kanizu.nav.core.DoorHint
import dev.kanizu.nav.core.FloorGroup
import dev.kanizu.nav.core.L10n
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.LevelRef
import dev.kanizu.nav.core.NavArrival
import dev.kanizu.nav.core.NavBannerState
import dev.kanizu.nav.core.NavHudState
import dev.kanizu.nav.core.NavLookahead
import dev.kanizu.nav.core.NavPrompt
import dev.kanizu.nav.core.NavState
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.core.RoutePlan
import dev.kanizu.nav.core.StripSegment
import dev.kanizu.nav.core.TransitionState
import dev.kanizu.nav.core.TripPhase
import dev.kanizu.nav.state.ContentRecord
import dev.kanizu.nav.state.DemoWalk
import dev.kanizu.nav.state.MySpot
import dev.kanizu.nav.state.Phase
import dev.kanizu.nav.state.RouteEndpoint
import dev.kanizu.nav.state.RouteProfile
import dev.kanizu.nav.ui.MapControls
import dev.kanizu.nav.ui.NavBanner
import dev.kanizu.nav.ui.NavHud
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Instrumented Compose UI tests verifying the Arena 0 Active Nav HUD:
 * landmark banner, Japanese physical-signage second line (`anchor_ja`),
 * `WrongStop` attention tone & stop strip & door hint, 3-control 132 dp nav HUD,
 * actionable reroute prompt, and single-chip collapsed floor rail.
 */
@RunWith(AndroidJUnit4::class)
class ActiveNavHudTest {
    @get:Rule
    val rule = createComposeRule()

    private fun navPhase(nav: NavState, optionsOpen: Boolean = false): Phase.Navigating =
        Phase.Navigating(
            destination = RouteEndpoint.CurrentLocation,
            profile = RouteProfile.Fastest,
            plan = RoutePlan(outcome = "route", distanceM = 180.0, durationS = 140.0),
            walk = DemoWalk(progressM = 20.0, totalM = 180.0, playing = true),
            nav = nav,
            optionsOpen = optionsOpen,
        )

    @Test
    fun landmark_banner_renders_countdown_anchor_ja_and_lookahead() {
        val nav = NavState(
            phase = TripPhase(kind = "guiding", maneuver = 1, stage = "prepare"),
            banner = NavBannerState(
                glyph = "turn_left",
                chained = "turn_right",
                countdownM = 24,
                approximate = true,
                primary = BannerText("Turn left at Cafe Sora", "en"),
                lookahead = NavLookahead("escalator_up", BannerText("Then escalator up to 2F", "en")),
                tone = "route",
                anchorJa = "カフェ・ソラ",
            ),
        )

        rule.setContent {
            NavBanner(nav = navPhase(nav), lang = Lang.En)
        }

        rule.onNodeWithTag("nav.banner").assertIsDisplayed()
        rule.onNodeWithText("~24 m").assertIsDisplayed()
        rule.onNodeWithText("Turn left at Cafe Sora").assertIsDisplayed()
        rule.onNodeWithText("カフェ・ソラ").assertIsDisplayed()
        rule.onNodeWithText("Then escalator up to 2F").assertIsDisplayed()
    }

    @Test
    fun wrong_stop_banner_shows_attention_cue_stop_strip_and_rear_door_hint() {
        val nav = NavState(
            phase = TripPhase(kind = "transition", transition = 0, stage = "wrong_stop"),
            banner = NavBannerState(
                glyph = "warning",
                primary = BannerText("Stay on for B1", "en"),
                tone = "attention",
            ),
            transition = TransitionState(
                kind = "elevator",
                direction = "down",
                from = LevelRef("level-2f", "2F"),
                to = LevelRef("level-b1", "B1"),
                stage = "wrong_stop",
                observedStop = LevelRef("level-1f", "1F"),
                door = DoorHint(entry = "front", exit = "rear"),
                stops = listOf("2F", "1F", "B1"),
            ),
        )

        rule.setContent {
            NavBanner(nav = navPhase(nav), lang = Lang.En)
        }

        rule.onNodeWithTag("nav.banner.transition", useUnmergedTree = true).assertIsDisplayed()
        rule.onNodeWithText("This is 1F · stay on for B1").assertIsDisplayed()
        rule.onNodeWithText("Rear doors open").assertIsDisplayed()
        rule.onNodeWithText("B1").assertIsDisplayed()
    }

    @Test
    fun nav_hud_renders_three_compact_controls_trip_strip_and_reroute_prompt() {
        var accepted = false
        var dismissed = false
        var optionsToggled = false
        val nav = NavState(
            phase = TripPhase(kind = "off_route"),
            hud = NavHudState(
                remainingM = 180.0,
                remainingS = 180.0,
                progress = 0.25f,
                floorChangesLeft = 1,
                strip = listOf(
                    StripSegment("level-b1", "B1", 0.4f, "escalator"),
                    StripSegment("level-2f", "2F", 0.6f, null),
                ),
                stripAt = 0.25f,
            ),
            prompt = NavPrompt(
                kind = "reroute_offer",
                deltaS = 120.0,
                deltaM = 85.0,
                fareGateChange = true,
            ),
        )

        rule.setContent {
            NavHud(
                phase = navPhase(nav),
                nowMs = 0L,
                lang = Lang.En,
                onOverview = {},
                onEnd = {},
                onToggleOptions = { optionsToggled = true },
                onAcceptReroute = { accepted = true },
                onDismissReroute = { dismissed = true },
            )
        }

        rule.onNodeWithTag("nav.hud.overview").assertIsDisplayed()
        rule.onNodeWithTag("nav.hud.options").assertIsDisplayed()
        rule.onNodeWithTag("nav.hud.end").assertIsDisplayed()
        rule.onNodeWithTag("nav.hud.strip").assertIsDisplayed()
        rule.onNodeWithTag("nav.prompt.reroute").assertIsDisplayed()
        rule.onNodeWithText("Changes fare gates").assertIsDisplayed()

        rule.onNodeWithTag("nav.hud.options").performClick()
        assertTrue(optionsToggled)
        rule.onNodeWithTag("nav.prompt.accept").performClick()
        assertTrue(accepted)
        rule.onNodeWithTag("nav.prompt.keep").performClick()
        assertTrue(dismissed)
    }

    @Test
    fun floor_rail_collapses_to_single_chip_during_active_nav_and_expands_on_tap() {
        var selectedFloor = -1
        val floors = listOf(
            FloorGroup("level-b1", listOf("level-b1"), "B1", -6.0),
            FloorGroup("level-1f", listOf("level-1f"), "1F", 0.0),
            FloorGroup("level-2f", listOf("level-2f"), "2F", 6.0),
        )

        rule.setContent {
            MapControls(
                floors = floors,
                activeFloor = 1,
                routeFloors = setOf(0, 1),
                railFloors = null,
                is3D = true,
                showRecenter = false,
                lang = Lang.En,
                onFloor = { selectedFloor = it },
                onMode = {},
                onRecenter = {},
                onObstacle = { _, _ -> },
                navigating = true,
            )
        }

        rule.onNodeWithTag("nav.floorChip").assertIsDisplayed()
        rule.onNodeWithText("1F").performClick()
        // Expanding reveals all floors; tapping 2F notifies onFloor(2).
        rule.onNodeWithText("2F").assertIsDisplayed().performClick()
        assertEquals(2, selectedFloor)
    }

    @Test
    fun arrival_card_renders_my_spot_toggle_conditional_sidecar_and_actions() {
        val cafe = Poi(
            poiId = "poi-cafe",
            name = L10n(ja = "カフェ・ソラ", en = "Cafe Sora"),
            category = "cafe",
            levelId = "level-2f",
        )
        val arrivedNav = NavState(
            phase = TripPhase(kind = "arrived"),
            arrival = NavArrival(arrived = true, level = LevelRef("level-2f", "2F"), distanceM = 120.0, floorChanges = 1),
        )
        val arrivedPhase = Phase.Navigating(
            destination = RouteEndpoint.Place(cafe),
            profile = RouteProfile.Fastest,
            plan = RoutePlan(outcome = "route", distanceM = 120.0, durationS = 90.0),
            walk = DemoWalk(progressM = 120.0, totalM = 120.0, playing = false),
            nav = arrivedNav,
        )
        val sidecar = ContentRecord(
            poiId = "poi-cafe",
            hours = "07:00-21:00",
            badges = listOf("wifi", "tax_free"),
        )
        var saveToggled = false
        var detailsTapped = false
        var doneTapped = false

        rule.setContent {
            NavHud(
                phase = arrivedPhase,
                nowMs = 0L,
                lang = Lang.En,
                onOverview = {},
                onEnd = { doneTapped = true },
                floorNames = { "2F" },
                savedSpot = null,
                destinationContent = sidecar,
                onToggleSaveDestination = { saveToggled = true },
                onViewDetails = { detailsTapped = true },
            )
        }

        rule.onNodeWithTag("nav.arrival.card").assertIsDisplayed()
        rule.onNodeWithText("You have arrived").assertIsDisplayed()
        rule.onNodeWithText("Cafe Sora").assertIsDisplayed()
        rule.onNodeWithText("カフェ・ソラ").assertIsDisplayed()
        rule.onNodeWithTag("nav.arrival.sidecar").assertIsDisplayed()
        rule.onNodeWithText("07:00-21:00").assertIsDisplayed()
        rule.onNodeWithText("Wi-Fi").assertIsDisplayed()
        rule.onNodeWithText("Tax-free").assertIsDisplayed()
        // Zero placeholder hero box when no hero bitmap is decoded.
        rule.onNodeWithTag("nav.arrival.hero").assertDoesNotExist()

        rule.onNodeWithTag("nav.arrival.save").performClick()
        assertTrue(saveToggled)
        rule.onNodeWithTag("nav.arrival.details").performClick()
        assertTrue(detailsTapped)
        rule.onNodeWithTag("nav.hud.done").performClick()
        assertTrue(doneTapped)
    }

    @Test
    fun arrival_card_hides_sidecar_container_when_no_sidecar_is_loaded() {
        val cafe = Poi(
            poiId = "poi-cafe",
            name = L10n(ja = "カフェ・ソラ", en = "Cafe Sora"),
            category = "cafe",
            levelId = "level-1f",
        )
        val arrivedNav = NavState(
            phase = TripPhase(kind = "arrived"),
            arrival = NavArrival(arrived = true, level = LevelRef("level-1f", "1F"), distanceM = 60.0, floorChanges = 0),
        )
        val arrivedPhase = Phase.Navigating(
            destination = RouteEndpoint.Place(cafe),
            profile = RouteProfile.Fastest,
            plan = RoutePlan(outcome = "route", distanceM = 60.0, durationS = 45.0),
            walk = DemoWalk(progressM = 60.0, totalM = 60.0, playing = false),
            nav = arrivedNav,
        )
        val saved = MySpot(id = "spot-1", stationId = "demo", poiId = "poi-cafe", levelId = "level-1f", eastM = 1.0, northM = 2.0, upM = 0.0, name = "Cafe Sora", createdAtMs = 0L)

        rule.setContent {
            NavHud(
                phase = arrivedPhase,
                nowMs = 0L,
                lang = Lang.En,
                onOverview = {},
                onEnd = {},
                floorNames = { "1F" },
                savedSpot = saved,
                destinationContent = null,
                onToggleSaveDestination = {},
            )
        }

        rule.onNodeWithTag("nav.arrival.card").assertIsDisplayed()
        rule.onNodeWithTag("nav.arrival.sidecar").assertDoesNotExist()
        rule.onNodeWithTag("nav.arrival.hero").assertDoesNotExist()
        rule.onNodeWithText("Saved").assertIsDisplayed()
    }

    @Test
    fun demo_walk_hides_scrubber_by_default_and_shows_when_toggled_on() {
        val nav = NavState(
            phase = TripPhase(kind = "guiding"),
            hud = NavHudState(remainingM = 120.0, remainingS = 90.0, progress = 0.25f),
        )

        rule.setContent {
            NavHud(
                phase = navPhase(nav),
                nowMs = 0L,
                lang = Lang.En,
                onOverview = {},
                onEnd = {},
                showDemoControls = false,
                liveSensorsEnabled = false,
            )
        }

        rule.onNodeWithTag("nav.hud.overview").assertIsDisplayed()
        rule.onNodeWithTag("nav.hud.options").assertIsDisplayed()
        rule.onNodeWithTag("nav.hud.end").assertIsDisplayed()
        rule.onNodeWithTag("nav.demo.controls").assertDoesNotExist()
        rule.onNodeWithTag("nav.demo.scrubber").assertDoesNotExist()
        rule.onNodeWithTag("nav.hud.progress").assertDoesNotExist()
    }

    @Test
    fun demo_controls_scrubber_appears_when_opted_in() {
        val nav = NavState(
            phase = TripPhase(kind = "guiding"),
            hud = NavHudState(remainingM = 120.0, remainingS = 90.0, progress = 0.25f),
        )

        rule.setContent {
            NavHud(
                phase = navPhase(nav),
                nowMs = 0L,
                lang = Lang.En,
                onOverview = {},
                onEnd = {},
                showDemoControls = true,
                liveSensorsEnabled = false,
            )
        }

        rule.onNodeWithTag("nav.demo.controls").assertIsDisplayed()
        rule.onNodeWithTag("nav.demo.scrubber").assertIsDisplayed()
        rule.onNodeWithTag("nav.hud.progress").assertIsDisplayed()
    }
}
