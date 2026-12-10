package dev.kanizu.nav.ui

import dev.kanizu.nav.core.NavPrompt
import dev.kanizu.nav.core.NavState
import dev.kanizu.nav.core.RoutePlan
import dev.kanizu.nav.core.TripPhase
import dev.kanizu.nav.state.DemoWalk
import dev.kanizu.nav.state.Phase
import dev.kanizu.nav.state.RouteEndpoint
import dev.kanizu.nav.state.RouteProfile
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class NavSheetRaiseTest {
    private fun navigating(nav: NavState? = null, walk: DemoWalk = DemoWalk(totalM = 100.0)) = Phase.Navigating(
        destination = RouteEndpoint.CurrentLocation,
        profile = RouteProfile.Fastest,
        plan = RoutePlan(outcome = "route"),
        walk = walk,
        nav = nav,
    )

    @Test
    fun plain_guidance_keeps_the_collapsed_sheet() {
        assertNull(navRaiseReason(navigating()))
        assertNull(navRaiseReason(navigating(NavState(phase = TripPhase(kind = "guiding")))))
    }

    @Test
    fun urgent_prompts_raise_the_sheet() {
        for (kind in listOf("wrong_floor", "reroute_offer", "step_free_blocked")) {
            assertEquals(kind, navRaiseReason(navigating(NavState(prompt = NavPrompt(kind = kind)))))
        }
    }

    @Test
    fun arrival_raises_the_sheet_and_outranks_a_prompt() {
        assertEquals("arrived", navRaiseReason(navigating(NavState(phase = TripPhase(kind = "arrived")))))
        assertEquals("arrived", navRaiseReason(navigating(walk = DemoWalk(progressM = 100.0, totalM = 100.0))))
        assertEquals(
            "arrived",
            navRaiseReason(navigating(NavState(phase = TripPhase(kind = "arrived"), prompt = NavPrompt(kind = "reroute_offer")))),
        )
    }
}
