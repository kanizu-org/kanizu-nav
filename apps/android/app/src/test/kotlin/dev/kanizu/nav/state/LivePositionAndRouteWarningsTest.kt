package dev.kanizu.nav.state

import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.core.RoutePlan
import dev.kanizu.nav.core.RouteWarnings
import dev.kanizu.nav.i18n.Str
import kotlinx.serialization.json.double
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Live mode never takes the demo's made-up position as the traveller's, and every route shows
 * what it cannot vouch for: outage data that is not fresh, and widths it does not state.
 */
class LivePositionAndRouteWarningsTest {
    private var session = FakeSession()
    private var map = FakeMap()
    private var screenReader = false
    private val announced = mutableListOf<String>()

    private fun controller(live: Boolean): StationController {
        val prefs = object : GuidancePrefsStore {
            private var liveSensors = live
            override fun getLiveSensorsEnabled() = liveSensors
            override fun setLiveSensorsEnabled(enabled: Boolean) { liveSensors = enabled }
        }
        return StationController(
            session,
            prefs = prefs,
            isScreenReaderActive = { screenReader },
            onAnnounce = { text, _, _ -> announced += text },
        ).also {
            it.map = map
            it.load(KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON), KnzJson.decodeFromString<List<Poi>>(POIS_JSON), Lang.En)
        }
    }

    private fun StationController.cafe() = state.value.pois.first { it.poiId == "poi-cafe" }
    private val StationController.preview get() = state.value.phase as? Phase.Preview
    private val StationController.navigating get() = state.value.phase as? Phase.Navigating

    // ── Live and demo positions ──────────────────────────────────────────

    @Test
    fun live_load_looks_at_the_first_exit_without_pinning_the_traveller() {
        val c = controller(live = true)
        assertEquals("poi-exit", c.state.value.homePoiId)
        assertEquals(0, session.count("position.pin"))
        assertNull(c.state.value.here)
        assertEquals("level-1f", map.last("map.set_floor")!!["level_id"]!!.jsonPrimitive.content)
        val fly = map.last("map.fly_to")!!
        assertEquals(0.0, fly["east"]!!.jsonPrimitive.double, 1e-9)
        assertEquals(0.0, fly["north"]!!.jsonPrimitive.double, 1e-9)
    }

    @Test
    fun demo_load_still_puts_the_demo_traveller_at_the_first_exit() {
        val c = controller(live = false)
        assertEquals("poi-exit", session.last("position.pin")!!["at"]!!.jsonObject["poi_id"]!!.jsonPrimitive.content)
        assertNotNull(c.state.value.here)
    }

    @Test
    fun live_trip_start_keeps_the_travellers_own_fix() {
        val c = controller(live = true)
        c.pinByHand(map)
        val fix = c.state.value.here!!
        c.directions(c.cafe())
        c.startNav()
        assertNotNull(c.navigating)
        assertEquals("a live trip never moves the traveller to the route start", 0, session.count("position.scrub"))
        assertEquals(fix, c.state.value.here)
        assertEquals(fix.xyz[0], session.last("route.plan")!!["from"]!!.jsonObject["x"]!!.jsonPrimitive.double, 1e-9)
    }

    @Test
    fun demo_trip_start_still_walks_from_the_route_start() {
        val c = controller(live = false)
        c.directions(c.cafe())
        c.startNav()
        assertEquals(1, session.count("position.scrub"))
        assertEquals(0.0, session.last("position.scrub")!!["progress_m"]!!.jsonPrimitive.double, 1e-9)
    }

    @Test
    fun turning_live_on_forgets_the_demo_start_point_but_keeps_a_fix_given_by_hand() {
        val demo = controller(live = false)
        assertNotNull(demo.state.value.here)
        demo.setLiveSensorsEnabled(true)
        assertNull(demo.state.value.here)
        assertEquals(1, session.count("position.reset"))

        session = FakeSession()
        map = FakeMap()
        val pinned = controller(live = false)
        pinned.pinByHand(map)
        val fix = pinned.state.value.here!!
        pinned.setLiveSensorsEnabled(true)
        assertEquals(fix, pinned.state.value.here)
        assertEquals(0, session.count("position.reset"))
    }

    @Test
    fun an_unknown_current_location_at_either_end_asks_for_a_fix() {
        val fresh = controller(live = true)
        fresh.directions(fresh.cafe())
        assertEquals(true, fresh.preview?.needsOrigin)
        assertEquals(0, session.count("route.plan"))

        session = FakeSession()
        map = FakeMap()
        val c = controller(live = true)
        c.pinByHand(map)
        c.directions(c.cafe())
        assertNotNull(c.preview?.selected)

        c.clearPosition()
        assertEquals(true, c.preview?.needsOrigin)
        c.swapEndpoints()
        val preview = c.preview!!
        assertEquals(RouteEndpoint.CurrentLocation, preview.destination)
        assertTrue("the destination is the current location, which is unknown", preview.needsOrigin)
        assertNull(preview.selected)
        val standIns = session.calls.filter { (method, body) ->
            method == "route.plan" && listOf("from", "to").any { body?.get(it)?.jsonObject?.get("poi_id")?.jsonPrimitive?.content == "poi-exit" }
        }
        assertTrue("no route is planned from or to the first exit in place of the traveller", standIns.isEmpty())
        c.startNav()
        assertNull(c.navigating)
    }

    // ── Route warnings ───────────────────────────────────────────────────

    @Test
    fun route_warnings_decode_and_default_to_none() {
        val plain = KnzJson.decodeFromString<RoutePlan>("""{"outcome":"route"}""")
        assertEquals(RouteWarnings(), plain.warnings)
        assertTrue(plain.warnings.isEmpty)
        val both = KnzJson.decodeFromString<RoutePlan>("""{"outcome":"route","stale_overlay_warning":true,"width_unverified":true}""")
        assertEquals(RouteWarnings(staleOverlay = true, widthUnverified = true), both.warnings)
        assertEquals(listOf(Str.routeStaleOverlay, Str.routeWidthUnverified), both.warnings.texts)
        val measured = KnzJson.decodeFromString<RouteWarnings>("""{"stale_overlay_warning":true,"width_unverified":false}""")
        assertEquals(listOf(Str.routeStaleOverlay), measured.texts)
        assertEquals(listOf(Str.routeWidthUnverified), both.warnings.addedSince(measured).texts)
    }

    @Test
    fun the_preview_and_the_trip_carry_the_routes_warnings() {
        session.staleOverlay = true
        session.widthUnverified = true
        val c = controller(live = false)
        c.directions(c.cafe())
        assertEquals(RouteWarnings(staleOverlay = true, widthUnverified = true), c.preview?.selected?.warnings)
        c.startNav()
        assertEquals(RouteWarnings(staleOverlay = true, widthUnverified = true), c.navigating?.warnings)
    }

    @Test
    fun an_open_trip_refreshes_its_warnings_and_announces_new_ones() {
        screenReader = true
        val c = controller(live = false)
        c.directions(c.cafe())
        c.startNav()
        c.setPlaying(false)
        assertEquals(RouteWarnings(), c.navigating?.warnings)

        // The outage data goes stale while the trip is open: the host's periodic refresh shows it.
        session.staleOverlay = true
        assertFalse(c.navigating!!.warnings.staleOverlay)
        c.refreshRouteWarnings()
        assertTrue(c.navigating!!.warnings.staleOverlay)
        assertEquals(listOf(Str.routeStaleOverlay.get(Lang.En)), announced)
        assertEquals(Str.routeStaleOverlay.get(Lang.En), c.state.value.screenReaderCue?.text)

        // A route update that cannot confirm widths says so at once.
        session.widthUnverified = true
        c.confirmFloor("level-1f")
        assertEquals(RouteWarnings(staleOverlay = true, widthUnverified = true), c.navigating?.warnings)
        assertEquals(listOf(Str.routeStaleOverlay.get(Lang.En), Str.routeWidthUnverified.get(Lang.En)), announced)

        // Fresh data clears the badge; nothing new is announced.
        session.staleOverlay = false
        c.refreshRouteWarnings()
        assertEquals(RouteWarnings(widthUnverified = true), c.navigating?.warnings)
        assertEquals(2, announced.size)
    }
}
