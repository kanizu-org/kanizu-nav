package dev.kanizu.nav.state

import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.core.SearchRecovery
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.double
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.PI

class StationControllerTest {
    private val session = FakeSession()
    private val map = FakeMap()
    private var clock = 1_000L
    /** The map host: counts the frames the controller asks for. */
    private var renders = 0
    /** How many session and map calls had been made at each frame asked for. */
    private val renderedAt = mutableListOf<Pair<Int, Int>>()
    private val controller = StationController(session, requestRender = { renders++; renderedAt += session.calls.size to map.calls.size }) { clock }.also {
        it.map = map
        it.load(KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON), KnzJson.decodeFromString<List<Poi>>(POIS_JSON), Lang.Ja)
    }
    private val cafe get() = controller.state.value.pois.first { it.poiId == "poi-cafe" }
    private val exitPoi get() = controller.state.value.pois.first { it.poiId == "poi-exit" }

    @Test
    fun loading_pins_the_traveller_at_an_exit_and_hides_hidden_pois() {
        val s = controller.state.value
        assertEquals("poi-exit", s.homePoiId)
        assertEquals(listOf("poi-cafe", "poi-exit"), s.pois.map { it.poiId })
        assertEquals("poi-exit", session.calls.single { it.first == "position.pin" }.second!!["at"]!!.let { KnzJson.encodeToString(kotlinx.serialization.json.JsonElement.serializer(), it) }.let { Regex("poi-exit").find(it)?.value })
        assertNotNull(s.here)
    }

    @Test
    fun opening_a_demo_frames_its_blue_dot_once() {
        val here = requireNotNull(controller.state.value.here)
        val camera = requireNotNull(map.last("map.fly_to"))
        assertEquals(here.xyz[0].toDouble(), camera["east"]!!.jsonPrimitive.double, 1e-6)
        assertEquals(here.xyz[1].toDouble(), camera["north"]!!.jsonPrimitive.double, 1e-6)
        assertEquals(60.0, camera["span_m"]!!.jsonPrimitive.double, 1e-6)
        controller.onViewportChanged()
        assertEquals(1, map.count("map.fly_to"))
    }

    @Test
    fun directions_preview_all_profiles_then_draw_the_chosen_one() {
        controller.directions(cafe)
        val plans = session.calls.filter { it.first == "route.plan" }.map { it.second!! }
        // All profiles without guidance, then the chosen profile as the active route.
        assertEquals(listOf("false", "false", "false", "true"), plans.map { it["guidance"]!!.jsonPrimitive.content })
        assertEquals("fastest", plans.last()["profile"]!!.jsonPrimitive.content)
        assertEquals(false, plans.last()["prefer_indoor"]!!.jsonPrimitive.boolean)
        // From where the traveller stands, not from a POI.
        assertEquals("level-1f", plans.last()["from"]!!.let { (it as kotlinx.serialization.json.JsonObject)["level_id"]!!.jsonPrimitive.content })
        val phase = controller.state.value.phase as Phase.Preview
        assertTrue(phase.selected!!.isRoute)
        assertNotNull(phase.selected!!.guidance)
        assertEquals(setOf(RouteProfile.Fastest, RouteProfile.Shortest, RouteProfile.StepFree), phase.options.keys)
        assertEquals(1, map.count("map.frame_route"))
    }

    @Test
    fun a_refused_step_free_route_is_shown_as_refused_and_cannot_be_started() {
        session.stepFreeRefused = true
        controller.directions(cafe)
        val framedBefore = map.count("map.frame_route")
        controller.setProfile(RouteProfile.StepFree)
        val phase = controller.state.value.phase as Phase.Preview
        assertEquals("step_free_blocked_by_outage", phase.selected!!.outcome)
        assertEquals("no stepped route is framed in its place", framedBefore, map.count("map.frame_route"))
        controller.startNav()
        assertTrue(controller.state.value.phase is Phase.Preview)
    }

    @Test
    fun a_viewport_change_during_a_preview_frames_the_route_again() {
        // Outside a preview a new size leaves the view alone.
        val idle = map.calls.size
        controller.onViewportChanged()
        assertEquals(idle, map.calls.size)
        controller.directions(cafe)
        val before = map.calls.size
        controller.onViewportChanged()
        assertEquals(listOf("map.frame_route"), map.calls.drop(before).map { it.first })
        // A refused request has no route to frame.
        session.stepFreeRefused = true
        controller.setProfile(RouteProfile.StepFree)
        val refused = map.calls.size
        controller.onViewportChanged()
        assertEquals(refused, map.calls.size)
    }

    @Test
    fun a_preview_the_user_moved_is_not_framed_again_until_the_route_changes() {
        controller.directions(cafe)
        controller.onUserGesture()
        val moved = map.calls.size
        controller.onViewportChanged()
        assertEquals("the sheet settling leaves the user's view alone", moved, map.calls.size)
        // A new route is framed, and from then on follows the room again.
        controller.setProfile(RouteProfile.StepFree)
        // Framed, then asked for the new route's floors.
        assertEquals(listOf("map.frame_route", "map.route_floors"), map.calls.takeLast(2).map { it.first })
        val reframed = map.calls.size
        controller.onViewportChanged()
        assertEquals(listOf("map.frame_route"), map.calls.drop(reframed).map { it.first })
        // So does a new preview after leaving this one.
        controller.onUserGesture()
        controller.back()
        controller.directions(cafe)
        val again = map.calls.size
        controller.onViewportChanged()
        assertEquals(listOf("map.frame_route"), map.calls.drop(again).map { it.first })
    }

    @Test
    fun navigation_walks_follows_heading_up_and_ends_cleanly() {
        controller.directions(cafe)
        controller.startNav()
        val nav = controller.state.value.phase as Phase.Navigating
        assertTrue("auto-walk is on by default", nav.walk.playing)
        assertEquals(70.0, nav.walk.totalM, 1e-9)
        assertEquals("oblique_3d", map.last("map.set_mode")!!["mode"]!!.jsonPrimitive.content)
        // Heading north at the start: north is up.
        assertEquals(0.0, map.last("map.fly_to")!!["azimuth_rad"]!!.jsonPrimitive.double, 1e-9)
        assertTrue("following glides after each fix", map.last("map.fly_to")!!["follow"]!!.jsonPrimitive.boolean)

        repeat(200) { controller.tick(0.2) } // 40 s at 1.3 m/s: round the corner, heading east
        val walking = controller.state.value.phase as Phase.Navigating
        assertTrue(walking.walk.progressM > 30)
        assertEquals(-PI / 2, map.last("map.fly_to")!!["azimuth_rad"]!!.jsonPrimitive.double, 1e-6)
        assertEquals(walking.walk.progressM, walking.progress!!.progressM, 1e-9)

        controller.onUserGesture()
        assertFalse((controller.state.value.phase as Phase.Navigating).following)
        val flights = map.calls.count { it.first == "map.fly_to" }
        controller.tick(0.2)
        assertEquals("no camera moves while the user holds the map", flights, map.calls.count { it.first == "map.fly_to" })

        repeat(100) { controller.tick(0.25) }
        assertTrue((controller.state.value.phase as Phase.Navigating).arrived)

        val beforeEnd = map.calls.size
        controller.endNav()
        assertEquals(Phase.Browse, controller.state.value.phase)
        assertEquals(1, session.count("route.clear"))
        // Arrival exit preserves view mode and heading instead of forcing a 2D north-up whole-station snap:
        // clears selection, ensures destination storey, and smoothly eases over 800 ms to browse span.
        val endCalls = map.calls.drop(beforeEnd).filter { it.first.startsWith("map.") }
        assertEquals(
            listOf("map.clear_selection", "map.set_floor", "map.fly_to"),
            endCalls.map { it.first },
        )
        assertTrue("arrival exit must not force map.set_mode", endCalls.none { it.first == "map.set_mode" })
        assertTrue("arrival exit must not frame whole station", endCalls.none { it.first == "map.frame_station" })
        val exitFly = map.last("map.fly_to")!!
        assertEquals(StationController.ARRIVAL_EXIT_SPAN_M, exitFly["span_m"]!!.jsonPrimitive.double, 1e-9)
        assertEquals(StationController.ARRIVAL_EXIT_DURATION_MS, exitFly["duration_ms"]!!.jsonPrimitive.double, 1e-9)
        assertNull("arrival exit preserves azimuth", exitFly["azimuth_rad"])
        assertNull("arrival exit preserves tilt", exitFly["tilt_rad"])
        // The traveller stays where the walk ended.
        assertEquals(40.0, controller.state.value.here!!.xyz[0], 1e-9)
    }

    @Test
    fun overview_frames_the_route_and_heading_up_resumes_following() {
        controller.directions(cafe)
        controller.startNav()
        controller.setFollowing(false)
        assertEquals("once for the preview, once for the overview", 2, map.count("map.frame_route"))
        controller.setFollowing(true)
        assertTrue((controller.state.value.phase as Phase.Navigating).following)
        assertEquals("level-1f", map.last("map.set_floor")!!["level_id"]!!.jsonPrimitive.content)
    }

    @Test
    fun backing_out_of_a_preview_clears_the_route_and_returns_to_the_place() {
        controller.directions(cafe)
        assertTrue(controller.back())
        assertEquals(Phase.Detail(cafe), controller.state.value.phase)
        assertEquals(1, session.count("route.clear"))
        assertTrue(controller.back())
        assertEquals(Phase.Browse, controller.state.value.phase)
        assertFalse(controller.back())
    }

    @Test
    fun a_tap_selects_a_poi_or_moves_the_traveller_when_armed() {
        map.pickJson = """{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":"poi-cafe","enu":[40.0,30.0,0.0]}}"""
        controller.onMapTap(100f, 200f)
        assertEquals(Phase.Detail(cafe), controller.state.value.phase)
        assertEquals(true, map.last("map.pick")!!["select"]!!.jsonPrimitive.content.toBoolean())

        controller.back()
        map.pickJson = """{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":null,"enu":[12.0,5.0,0.0]}}"""
        controller.armTeleport()
        val pins = session.count("position.pin")
        controller.onMapTap(10f, 20f)
        assertEquals(false, map.last("map.pick")!!["select"]!!.jsonPrimitive.content.toBoolean())
        assertEquals(pins + 1, session.count("position.pin"))
        val at = session.calls.last { it.first == "position.pin" }.second!!["at"] as kotlinx.serialization.json.JsonObject
        assertEquals(12.0, at["x"]!!.jsonPrimitive.double, 1e-9)
        assertFalse(controller.state.value.teleportArmed)
        assertNotNull(controller.state.value.toast)
        assertEquals(Phase.Browse, controller.state.value.phase)
    }

    @Test
    fun positioning_timestamps_never_go_backwards() {
        clock = 500 // the wall clock stepped back
        controller.resetHome()
        controller.resetHome()
        val stamps = session.calls.filter { it.first == "position.pin" }.map { it.second!!["timestamp_ms"]!!.jsonPrimitive.content.toLong() }
        assertEquals(stamps.sorted().distinct(), stamps)
    }

    @Test
    fun search_queries_the_core_in_the_reading_language() {
        controller.setLang(Lang.En)
        controller.openSearch()
        controller.setQuery("caf")
        val query = session.calls.last { it.first == "search.query" }.second!!
        assertEquals("en", query["lang"]!!.jsonPrimitive.content)
        assertEquals(listOf("poi-cafe"), (controller.state.value.phase as Phase.Search).results.map { it.poiId })
        controller.setQuery("")
        assertNull(session.calls.drop(session.calls.indexOfLast { it.first == "search.query" } + 1).firstOrNull { it.first == "search.query" })
    }

    @Test
    fun every_language_reaches_the_core_as_its_bcp47_tag() {
        controller.openSearch()
        for ((lang, tag) in listOf(Lang.Ja to "ja", Lang.En to "en", Lang.ZhHant to "zh-Hant", Lang.ZhHans to "zh-Hans", Lang.Ko to "ko")) {
            controller.setLang(lang)
            controller.setQuery("caf$tag")
            assertEquals(tag, session.calls.last { it.first == "search.query" }.second!!["lang"]!!.jsonPrimitive.content)
        }
    }

    /** Asserts that [action] asked the host for at least one frame after its last map or mirrored session call. */
    private fun assertRedraws(what: String, action: () -> Unit) {
        renders = 0
        val callsBefore = map.calls.size + session.calls.size
        action()
        assertTrue("$what made calls", map.calls.size + session.calls.size > callsBefore)
        assertTrue("$what requests a frame", renders > 0)
    }

    @Test
    fun every_map_change_wakes_the_render_loop() {
        assertRedraws("a floor change") { controller.setFloor(0) }
        assertRedraws("2D/3D") { controller.setMapMode(true) }
        assertRedraws("selecting a place") { controller.selectPoi("poi-cafe") }
        assertRedraws("directions") { controller.directions(cafe) }
        assertRedraws("a profile switch") { controller.setProfile(RouteProfile.StepFree) }
        assertRedraws("starting navigation") { controller.startNav() }
        assertRedraws("a walk step") { controller.tick(0.2) }
        assertRedraws("the overview") { controller.setFollowing(false) }
        assertRedraws("ending navigation") { controller.endNav() }
        assertRedraws("moving the start point") { controller.resetHome() }
        // A search touches neither the route nor the map: nothing to redraw.
        renders = 0
        controller.openSearch()
        controller.setQuery("caf")
        assertEquals(0, renders)
    }

    @Test
    fun a_route_change_in_the_session_alone_still_redraws() {
        controller.directions(cafe)
        // route.clear goes to the session, which the map mirrors: a frame is asked for before any map call.
        val mapCalls = map.calls.size
        renderedAt.clear()
        controller.openSearch()
        val cleared = session.calls.indexOfLast { it.first == "route.clear" } + 1
        assertTrue(renderedAt.contains(cleared to mapCalls))
    }

    @Test
    fun opening_search_from_a_preview_puts_the_map_back_in_plan() {
        controller.directions(cafe)
        assertEquals("oblique_3d", map.last("map.set_mode")!!["mode"]!!.jsonPrimitive.content)
        val beforeSearch = map.calls.size
        controller.openSearch()
        // The same plain station view a trip ends on: nothing selected, the traveller's storey, flat, north up, framed whole.
        assertEquals(
            listOf("map.clear_selection", "map.set_floor", "map.set_mode", "map.fly_to", "map.frame_station"),
            map.calls.drop(beforeSearch).map { it.first },
        )
        assertEquals("plan_2d", map.last("map.set_mode")!!["mode"]!!.jsonPrimitive.content)
        assertEquals(0.0, map.last("map.fly_to")!!["tilt_rad"]!!.jsonPrimitive.double, 1e-9)
        assertEquals(0.0, map.last("map.fly_to")!!["azimuth_rad"]!!.jsonPrimitive.double, 1e-9)
        // Cancelling the search changes the view no further.
        val afterSearch = map.calls.size
        controller.back()
        assertEquals(Phase.Browse, controller.state.value.phase)
        assertEquals(afterSearch, map.calls.size)
    }

    @Test
    fun closing_a_place_clears_its_selection() {
        controller.selectPoi("poi-cafe")
        assertEquals(true, map.last("map.focus_poi")!!["select"]!!.jsonPrimitive.boolean)
        val before = map.calls.size
        controller.back()
        assertEquals(Phase.Browse, controller.state.value.phase)
        assertEquals(listOf("map.clear_selection"), map.calls.drop(before).map { it.first })
        // Leaving it for search clears it too; a search cancelled from the station view changes nothing.
        controller.selectPoi("poi-cafe")
        controller.openSearch()
        assertEquals("map.clear_selection", map.calls.last().first)
        val searching = map.calls.size
        controller.back()
        assertEquals(searching, map.calls.size)
    }

    @Test
    fun ending_a_trip_leaves_nothing_selected() {
        // The destination was picked out from its place sheet, through the preview and the trip.
        controller.selectPoi("poi-cafe")
        controller.directions(cafe)
        controller.startNav()
        val lastSelect = map.calls.indexOfLast { it.first == "map.focus_poi" }
        controller.endNav()
        val clearedAt = map.calls.indexOfLast { it.first == "map.clear_selection" }
        assertTrue("the destination stays highlighted", clearedAt > lastSelect)
        assertTrue(map.calls.drop(clearedAt + 1).none { it.first == "map.focus_poi" || it.first == "map.pick" })
        // System back in Navigating never ends the trip; only explicit End clears selection and exits.
        controller.selectPoi("poi-cafe")
        controller.directions(cafe)
        controller.startNav()
        assertFalse(controller.back())
        assertTrue(controller.state.value.phase is Phase.Navigating)
        val before = map.calls.size
        controller.endNav()
        assertEquals(Phase.Browse, controller.state.value.phase)
        assertEquals("map.clear_selection", map.calls.drop(before).first().first)
    }

    @Test
    fun opening_search_outside_a_preview_leaves_the_map_alone() {
        // A 3D view the user chose in the station view survives a search.
        val before = map.calls.size
        controller.openSearch()
        assertEquals(before, map.calls.size)
    }

    @Test
    fun backing_out_of_a_preview_puts_the_map_back_in_plan_before_focusing_the_destination() {
        controller.directions(cafe)
        val before = map.calls.size
        controller.back()
        assertTrue(controller.state.value.phase is Phase.Detail)
        assertEquals(
            listOf("map.clear_selection", "map.set_floor", "map.set_mode", "map.fly_to", "map.frame_station", "map.focus_poi"),
            map.calls.drop(before).map { it.first },
        )
        assertEquals("the place is picked out again", true, map.last("map.focus_poi")!!["select"]!!.jsonPrimitive.boolean)
        assertEquals("plan_2d", map.last("map.set_mode")!!["mode"]!!.jsonPrimitive.content)
    }

    @Test
    fun replaying_after_arrival_follows_the_traveller_again_even_if_the_map_was_left_on_another_storey() {
        controller.directions(cafe)
        controller.startNav()
        controller.setPlaying(true)
        repeat(10_000) { if (!(controller.state.value.phase as Phase.Navigating).arrived) controller.tick(1.0) }
        assertTrue((controller.state.value.phase as Phase.Navigating).arrived)
        val before = map.calls.size
        controller.setPlaying(true)
        assertTrue(map.calls.drop(before).any { it.first == "map.set_floor" })
    }

    @Test
    fun a_trip_that_changes_storey_ends_on_the_travellers_storey_even_when_the_map_stopped_following() {
        session.turnToB1f = true
        controller.directions(cafe)
        controller.startNav()
        // The whole route for the rest of the trip: nothing follows the traveller down to B1F.
        controller.setFollowing(false)
        repeat(400) { controller.tick(0.25) }
        assertTrue((controller.state.value.phase as Phase.Navigating).arrived)
        assertEquals("level-1f", map.last("map.set_floor")!!["level_id"]!!.jsonPrimitive.content)

        val beforeEnd = map.calls.size
        controller.endNav()
        val here = controller.state.value.here!!
        assertEquals("B1F", here.floorShortName)
        // The map lands on the destination storey before easing out to browse, without forcing whole-station overview.
        val ending = map.calls.drop(beforeEnd)
        assertEquals(here.levelId, ending.last { it.first == "map.set_floor" }.second!!["level_id"]!!.jsonPrimitive.content)
        assertTrue(ending.indexOfFirst { it.first == "map.set_floor" } < ending.indexOfFirst { it.first == "map.fly_to" })
        assertTrue(ending.none { it.first == "map.frame_station" })
        assertTrue(ending.none { it.first == "map.set_mode" })
    }

    @Test
    fun opening_search_from_a_preview_drops_the_previewed_route() {
        controller.directions(cafe)
        controller.openSearch()
        assertEquals(1, session.count("route.clear"))
        assertTrue(controller.state.value.phase is Phase.Search)
        controller.back()
        assertEquals(Phase.Browse, controller.state.value.phase)
        // Search from anywhere else has no route to drop.
        controller.openSearch()
        assertEquals(1, session.count("route.clear"))
    }

    @Test
    fun a_zero_length_route_arrives_at_once() {
        val exit = controller.state.value.pois.first { it.poiId == "poi-exit" }
        controller.directions(exit)
        controller.startNav()
        val nav = controller.state.value.phase as Phase.Navigating
        assertEquals(0.0, nav.walk.totalM, 0.0)
        assertTrue(nav.arrived)
        // The walk clock stops instead of ticking forever on a trip that never moves.
        controller.tick(0.2)
        assertFalse((controller.state.value.phase as Phase.Navigating).walk.playing)
        controller.endNav()
        assertEquals(Phase.Browse, controller.state.value.phase)
    }

    @Test
    fun swap_endpoints_reverses_current_location_and_poi_as_well_as_poi_to_poi() {
        controller.directions(cafe)
        controller.swapEndpoints()
        val swapped = controller.state.value.phase as Phase.Preview
        assertEquals(RouteEndpoint.Place(cafe), swapped.origin)
        assertEquals(RouteEndpoint.CurrentLocation, swapped.destination)
        val lastPlan = session.calls.last { it.first == "route.plan" }.second!!
        assertEquals("poi-cafe", (lastPlan["from"] as kotlinx.serialization.json.JsonObject)["poi_id"]!!.jsonPrimitive.content)
        assertEquals("level-1f", (lastPlan["to"] as kotlinx.serialization.json.JsonObject)["level_id"]!!.jsonPrimitive.content)

        // Backing out when destination is CurrentLocation returns cleanly to Browse.
        assertTrue(controller.back())
        assertEquals(Phase.Browse, controller.state.value.phase)

        // POI ↔ POI swap.
        controller.directions(cafe)
        controller.editEndpoint(RouteEndpointSlot.Origin)
        controller.selectPoi("poi-exit")
        val poiToPoi = controller.state.value.phase as Phase.Preview
        assertEquals(RouteEndpoint.Place(exitPoi), poiToPoi.origin)
        assertEquals(RouteEndpoint.Place(cafe), poiToPoi.destination)

        controller.swapEndpoints()
        val reversed = controller.state.value.phase as Phase.Preview
        assertEquals(RouteEndpoint.Place(cafe), reversed.origin)
        assertEquals(RouteEndpoint.Place(exitPoi), reversed.destination)
        val reversedPlan = session.calls.last { it.first == "route.plan" }.second!!
        assertEquals("poi-cafe", (reversedPlan["from"] as kotlinx.serialization.json.JsonObject)["poi_id"]!!.jsonPrimitive.content)
        assertEquals("poi-exit", (reversedPlan["to"] as kotlinx.serialization.json.JsonObject)["poi_id"]!!.jsonPrimitive.content)
    }

    @Test
    fun editing_from_and_to_via_search_and_cancelling_preserves_preview() {
        controller.directions(cafe)
        val initial = controller.state.value.phase as Phase.Preview

        // Cancel endpoint search returns to the intact preview without dropping the route.
        val clearsBefore = session.count("route.clear")
        controller.editEndpoint(RouteEndpointSlot.Origin)
        val searching = controller.state.value.phase as Phase.Search
        assertTrue(searching.purpose is SearchPurpose.PickEndpoint)
        assertEquals(RouteEndpointSlot.Origin, (searching.purpose as SearchPurpose.PickEndpoint).slot)
        // Typing a query preserves the endpoint-picking purpose.
        controller.setQuery("caf")
        assertTrue((controller.state.value.phase as Phase.Search).purpose is SearchPurpose.PickEndpoint)
        // Stray map taps during endpoint search are ignored and do not drop out of endpoint picking.
        val picksBeforeTap = map.count("map.pick")
        map.pickJson = """{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":"poi-cafe","enu":[40.0,30.0,0.0]}}"""
        controller.onMapTap(100f, 200f)
        assertEquals(picksBeforeTap, map.count("map.pick"))
        assertTrue((controller.state.value.phase as Phase.Search).purpose is SearchPurpose.PickEndpoint)
        assertTrue(controller.back())
        assertEquals(initial, controller.state.value.phase)
        assertEquals(clearsBefore, session.count("route.clear"))

        // Pick From via search.
        controller.editEndpoint(RouteEndpointSlot.Origin)
        controller.selectPoi("poi-exit")
        val afterFrom = controller.state.value.phase as Phase.Preview
        assertEquals(RouteEndpoint.Place(exitPoi), afterFrom.origin)
        assertEquals(RouteEndpoint.Place(cafe), afterFrom.destination)

        // Pick To via search -> Current location shortcut (not on the other end).
        controller.editEndpoint(RouteEndpointSlot.Destination)
        controller.selectCurrentLocationForEndpoint()
        val afterToCurrent = controller.state.value.phase as Phase.Preview
        assertEquals(RouteEndpoint.Place(exitPoi), afterToCurrent.origin)
        assertEquals(RouteEndpoint.CurrentLocation, afterToCurrent.destination)

        // Selecting Current location when already on the other end swaps cleanly.
        controller.editEndpoint(RouteEndpointSlot.Origin)
        controller.selectCurrentLocationForEndpoint()
        val swappedCurrent = controller.state.value.phase as Phase.Preview
        assertEquals(RouteEndpoint.CurrentLocation, swappedCurrent.origin)
        assertEquals(RouteEndpoint.Place(exitPoi), swappedCurrent.destination)
    }

    @Test
    fun pick_on_map_sets_from_and_to_and_off_map_shows_toast_without_closing() {
        controller.directions(cafe)
        val beforePick = controller.state.value.phase as Phase.Preview

        // Enter map pick for From.
        controller.editEndpoint(RouteEndpointSlot.Origin)
        controller.beginMapPick()
        assertTrue(controller.state.value.phase is Phase.PickOnMap)

        // Random map taps are ignored while picking with centre pin.
        val picksBeforeTap = map.count("map.pick")
        controller.onMapTap(50f, 60f)
        assertEquals(picksBeforeTap, map.count("map.pick"))

        // Off-map confirm keeps PickOnMap open and shows a gentle toast.
        map.pickJson = """{"hit":null}"""
        controller.confirmMapPick(180f, 300f)
        assertTrue(controller.state.value.phase is Phase.PickOnMap)
        assertNotNull(controller.state.value.toast)

        // Cancelling returns to the preview intact.
        assertTrue(controller.back())
        assertEquals(beforePick, controller.state.value.phase)

        // Confirming an on-map coordinate sets From and replans.
        controller.editEndpoint(RouteEndpointSlot.Origin)
        controller.beginMapPick()
        map.pickJson = """{"hit":{"floor":0,"level_id":"level-b1f","unit_id":null,"poi_id":null,"enu":[14.5,8.25,-6.0]}}"""
        controller.confirmMapPick(180f, 300f)
        val afterFrom = controller.state.value.phase as Phase.Preview
        assertEquals(RouteEndpoint.Picked(PickedPoint(14.5, 8.25, "level-b1f", "B1F")), afterFrom.origin)
        val fromObj = session.calls.last { it.first == "route.plan" }.second!!["from"] as kotlinx.serialization.json.JsonObject
        assertEquals(14.5, fromObj["x"]!!.jsonPrimitive.double, 1e-9)
        assertEquals(8.25, fromObj["y"]!!.jsonPrimitive.double, 1e-9)
        assertEquals("level-b1f", fromObj["level_id"]!!.jsonPrimitive.content)

        // Confirming a map pick for To with a POI hit resolves to that POI.
        controller.editEndpoint(RouteEndpointSlot.Destination)
        controller.beginMapPick()
        map.pickJson = """{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":"poi-exit","enu":[0.0,0.0,0.0]}}"""
        controller.confirmMapPick(180f, 300f)
        val afterTo = controller.state.value.phase as Phase.Preview
        assertEquals(RouteEndpoint.Place(exitPoi), afterTo.destination)
    }

    @Test
    fun set_query_outside_search_does_not_clobber_pick_on_map() {
        controller.directions(cafe)
        val beforePick = controller.state.value.phase as Phase.Preview

        controller.editEndpoint(RouteEndpointSlot.Origin)
        controller.beginMapPick()
        val pickPhase = controller.state.value.phase
        assertEquals(Phase.PickOnMap(RouteEndpointSlot.Origin, beforePick), pickPhase)

        val queriesBefore = session.count("search.query")
        controller.setQuery("")
        assertEquals("late input flush must not overwrite PickOnMap", pickPhase, controller.state.value.phase)
        controller.setQuery("cafe")
        assertEquals("late search query must not overwrite PickOnMap", pickPhase, controller.state.value.phase)
        assertEquals("ignored setQuery must not query the core", queriesBefore, session.count("search.query"))
    }

    @Test
    fun same_origin_and_destination_shows_calm_empty_state_without_routing() {
        controller.directions(cafe)
        val plansBefore = session.count("route.plan")
        val clearsBefore = session.count("route.clear")

        // Set From to the same POI as To.
        controller.editEndpoint(RouteEndpointSlot.Origin)
        controller.selectPoi("poi-cafe")
        val samePoi = controller.state.value.phase as Phase.Preview
        assertTrue(samePoi.sameEndpoints)
        assertNull(samePoi.selected)
        assertEquals(plansBefore, session.count("route.plan"))
        assertEquals(clearsBefore + 1, session.count("route.clear"))
        controller.startNav()
        assertTrue("cannot start nav when origin equals destination", controller.state.value.phase is Phase.Preview)

        // Swapping identical endpoints does not crash or call route.plan.
        controller.swapEndpoints()
        assertEquals(plansBefore, session.count("route.plan"))
        assertTrue((controller.state.value.phase as Phase.Preview).sameEndpoints)

        // Identical picked points also trigger sameEndpoints.
        map.pickJson = """{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":null,"enu":[10.0,20.0,0.0]}}"""
        controller.editEndpoint(RouteEndpointSlot.Origin)
        controller.beginMapPick()
        controller.confirmMapPick(100f, 100f)
        val plansAfterOne = session.count("route.plan")
        assertFalse((controller.state.value.phase as Phase.Preview).sameEndpoints)

        controller.editEndpoint(RouteEndpointSlot.Destination)
        controller.beginMapPick()
        controller.confirmMapPick(100f, 100f)
        assertTrue((controller.state.value.phase as Phase.Preview).sameEndpoints)
        assertEquals(plansAfterOne, session.count("route.plan"))
    }

    @Test
    fun step_free_refusal_survives_swap_and_prefer_indoor_toggle() {
        session.stepFreeRefused = true
        controller.directions(cafe)
        controller.setProfile(RouteProfile.StepFree)
        val framedBefore = map.count("map.frame_route")
        assertEquals("step_free_blocked_by_outage", (controller.state.value.phase as Phase.Preview).selected!!.outcome)

        controller.swapEndpoints()
        val afterSwap = controller.state.value.phase as Phase.Preview
        assertEquals(RouteProfile.StepFree, afterSwap.profile)
        assertEquals("step_free_blocked_by_outage", afterSwap.selected!!.outcome)
        assertEquals("no stepped route framed after swap", framedBefore, map.count("map.frame_route"))
        controller.startNav()
        assertTrue(controller.state.value.phase is Phase.Preview)

        controller.setPreferIndoor(true)
        val afterIndoor = controller.state.value.phase as Phase.Preview
        assertEquals(RouteProfile.StepFree, afterIndoor.profile)
        assertTrue(afterIndoor.preferIndoor)
        assertEquals("step_free_blocked_by_outage", afterIndoor.selected!!.outcome)
        assertEquals("no stepped route framed after preferIndoor toggle", framedBefore, map.count("map.frame_route"))
    }

    @Test
    fun prefer_indoor_toggle_and_fastest_profile_are_passed_in_route_plan() {
        controller.directions(cafe, profile = RouteProfile.Shortest)
        assertEquals("shortest", session.calls.last { it.first == "route.plan" }.second!!["profile"]!!.jsonPrimitive.content)
        assertEquals(false, session.calls.last { it.first == "route.plan" }.second!!["prefer_indoor"]!!.jsonPrimitive.boolean)

        controller.setProfile(RouteProfile.Fastest)
        assertEquals("fastest", session.calls.last { it.first == "route.plan" }.second!!["profile"]!!.jsonPrimitive.content)

        controller.setPreferIndoor(true)
        val preview = controller.state.value.phase as Phase.Preview
        assertTrue(preview.preferIndoor)
        val latestPlans = session.calls.filter { it.first == "route.plan" }.takeLast(4).map { it.second!! }
        assertTrue(latestPlans.all { it["prefer_indoor"]!!.jsonPrimitive.boolean })
        assertEquals("fastest", latestPlans.last()["profile"]!!.jsonPrimitive.content)
    }

    @Test
    fun failed_route_plan_clears_stale_map_route_and_exposes_no_route_state() {
        controller.directions(cafe)
        assertNotNull((controller.state.value.phase as Phase.Preview).selected?.guidance)
        val clearsBefore = session.count("route.clear")
        val framesBefore = map.count("map.frame_route")

        // Editing origin to a picked point where route.plan throws no_node_nearby clears the previous route ribbon.
        session.routePlanErrorCode = "no_node_nearby"
        controller.editEndpoint(RouteEndpointSlot.Origin)
        controller.beginMapPick()
        map.pickJson = """{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":null,"enu":[99.0,99.0,0.0]}}"""
        controller.confirmMapPick(180f, 300f)

        val failed = controller.state.value.phase as Phase.Preview
        assertEquals(RouteEndpoint.Picked(PickedPoint(99.0, 99.0, "level-1f", "1F")), failed.origin)
        assertEquals(RouteEndpoint.Place(cafe), failed.destination)
        assertFalse(failed.sameEndpoints)
        assertNull(failed.selected)
        assertTrue(failed.options.isEmpty())
        assertEquals("stale route ribbon is cleared on failure", clearsBefore + 1, session.count("route.clear"))
        assertEquals("no route is framed on failure", framesBefore, map.count("map.frame_route"))
        controller.startNav()
        assertTrue("cannot start nav when no route was found", controller.state.value.phase is Phase.Preview)

        // Switching to a profile whose guided route.plan fails also clears stale cached option and map route.
        session.routePlanErrorCode = null
        controller.directions(cafe)
        val clearsAfterValid = session.count("route.clear")
        session.routePlanErrorCode = "no_node_nearby"
        controller.setProfile(RouteProfile.Shortest)
        val switchedFailed = controller.state.value.phase as Phase.Preview
        assertNull(switchedFailed.selected)
        assertEquals(clearsAfterValid + 1, session.count("route.clear"))
    }

    @Test
    fun starting_navigation_from_non_current_poi_origin_works_cleanly() {
        controller.directions(cafe)
        controller.editEndpoint(RouteEndpointSlot.Origin)
        controller.selectPoi("poi-exit")

        val preview = controller.state.value.phase as Phase.Preview
        assertEquals(RouteEndpoint.Place(exitPoi), preview.origin)
        assertEquals(RouteEndpoint.Place(cafe), preview.destination)
        val planCall = session.calls.last { it.first == "route.plan" }.second!!
        assertEquals("poi-exit", (planCall["from"] as kotlinx.serialization.json.JsonObject)["poi_id"]!!.jsonPrimitive.content)
        assertEquals("poi-cafe", (planCall["to"] as kotlinx.serialization.json.JsonObject)["poi_id"]!!.jsonPrimitive.content)
        val labels = planCall["labels"] as kotlinx.serialization.json.JsonObject
        assertEquals("South Exit", (labels["origin"] as kotlinx.serialization.json.JsonObject)["en"]!!.jsonPrimitive.content)
        assertEquals("Cafe", (labels["destination"] as kotlinx.serialization.json.JsonObject)["en"]!!.jsonPrimitive.content)

        controller.startNav()
        val nav = controller.state.value.phase as Phase.Navigating
        assertEquals(RouteEndpoint.Place(cafe), nav.destination)
        assertTrue(nav.plan.isRoute)
        assertEquals(70.0, nav.walk.totalM, 1e-9)
        assertEquals(0.0, session.calls.last { it.first == "position.scrub" }.second!!["progress_m"]!!.jsonPrimitive.double, 1e-9)

        controller.tick(1.0)
        assertTrue((controller.state.value.phase as Phase.Navigating).walk.progressM > 0.0)
        controller.endNav()
        assertEquals(Phase.Browse, controller.state.value.phase)
    }

    // ── Markers: the selected point and floor-by-floor route paging ─────────

    private val spotJson = """{"hit":{"floor":1,"level_id":"level-1f","unit_id":"unit-concourse","poi_id":null,"enu":[12.5,8.0,0.0]}}"""

    private fun sentMarkers(): List<kotlinx.serialization.json.JsonObject> =
        (map.last("map.set_markers")!!["markers"] as kotlinx.serialization.json.JsonArray).map { it as kotlinx.serialization.json.JsonObject }

    @Test
    fun a_tap_on_an_empty_stretch_of_floor_drops_a_pin_and_opens_the_selected_point() {
        map.pickJson = spotJson
        controller.onMapTap(120f, 300f)
        val phase = controller.state.value.phase as Phase.Designated
        assertEquals(PickedPoint(12.5, 8.0, "level-1f", "1F"), phase.point)
        // The unit under the spot is not what was chosen.
        assertEquals("map.clear_selection", map.calls.last { it.first != "map.set_markers" && it.first != "map.fly_to" }.first)
        // The camera glides the pin clear of the taller sheet the selected point opens.
        val flown = map.last("map.fly_to")!!
        assertEquals(12.5, flown["east"]!!.jsonPrimitive.double, 1e-9)
        assertEquals(8.0, flown["north"]!!.jsonPrimitive.double, 1e-9)
        assertEquals(setOf("east", "north"), flown.keys)
        val marker = sentMarkers().single()
        assertEquals("designated_point", marker["class"]!!.jsonPrimitive.content)
        assertEquals(StationController.MARKER_DESIGNATED, marker["id"]!!.jsonPrimitive.content.toInt())
        assertEquals("level-1f", marker["level_id"]!!.jsonPrimitive.content)
        assertEquals(12.5, marker["east_m"]!!.jsonPrimitive.double, 1e-9)
        assertEquals(8.0, marker["north_m"]!!.jsonPrimitive.double, 1e-9)
        assertEquals(listOf(MarkerKind.DesignatedPoint), controller.state.value.markers.map { it.kind })

        // Another spot moves the pin; a place opens the place and the pin goes.
        map.pickJson = """{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":null,"enu":[3.0,4.0,0.0]}}"""
        controller.onMapTap(10f, 10f)
        assertEquals(3.0, sentMarkers().single()["east_m"]!!.jsonPrimitive.double, 1e-9)
        assertEquals(4.0, map.last("map.fly_to")!!["north"]!!.jsonPrimitive.double, 1e-9)
        val flights = map.count("map.fly_to")
        map.pickJson = """{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":"poi-cafe","enu":[40.0,30.0,0.0]}}"""
        controller.onMapTap(100f, 200f)
        assertEquals(Phase.Detail(cafe), controller.state.value.phase)
        assertTrue(sentMarkers().isEmpty())
        assertEquals("only a bare spot moves the camera", flights, map.count("map.fly_to"))
    }

    @Test
    fun closing_the_selected_point_clears_its_pin_and_a_miss_sets_nothing() {
        // Off the station: nothing to pin, and no marker call for an empty set the map already has.
        controller.onMapTap(1f, 1f)
        assertEquals(Phase.Browse, controller.state.value.phase)
        assertEquals(0, map.count("map.set_markers"))

        map.pickJson = spotJson
        controller.onMapTap(120f, 300f)
        assertEquals(1, sentMarkers().size)
        assertTrue(controller.back())
        assertEquals(Phase.Browse, controller.state.value.phase)
        assertTrue(sentMarkers().isEmpty())
        assertTrue(controller.state.value.markers.isEmpty())
        assertEquals(2, map.count("map.set_markers"))
    }

    @Test
    fun start_here_on_a_place_makes_it_the_route_origin_without_moving_the_traveller() {
        val pins = session.count("position.pin")
        val here = controller.state.value.here
        controller.selectPoi(cafe.poiId)
        assertEquals(Phase.Detail(cafe), controller.state.value.phase)
        controller.startFromHere(cafe)
        val search = controller.state.value.phase as Phase.Search
        val purpose = search.purpose as SearchPurpose.PickEndpoint
        assertEquals(RouteEndpointSlot.Destination, purpose.slot)
        assertEquals(RouteEndpoint.Place(cafe), purpose.returnTo.origin)
        assertEquals(RouteEndpoint.CurrentLocation, purpose.returnTo.destination)
        assertEquals("no teleport", pins, session.count("position.pin"))
        assertEquals(here, controller.state.value.here)
        assertNull(controller.state.value.toast)
    }

    @Test
    fun the_selected_point_feeds_a_route_either_way() {
        map.pickJson = spotJson
        controller.onMapTap(120f, 300f)
        controller.directionsToPoint()
        val preview = controller.state.value.phase as Phase.Preview
        assertEquals(RouteEndpoint.Picked(PickedPoint(12.5, 8.0, "level-1f", "1F")), preview.destination)
        assertEquals(RouteEndpoint.CurrentLocation, preview.origin)
        val to = session.calls.last { it.first == "route.plan" }.second!!["to"] as kotlinx.serialization.json.JsonObject
        assertEquals(12.5, to["x"]!!.jsonPrimitive.double, 1e-9)
        assertEquals("level-1f", to["level_id"]!!.jsonPrimitive.content)
        assertTrue("the pin gives way to the route", sentMarkers().isEmpty())

        controller.back()
        controller.onMapTap(120f, 300f)
        controller.startFromPoint()
        val search = controller.state.value.phase as Phase.Search
        val purpose = search.purpose as SearchPurpose.PickEndpoint
        assertEquals(RouteEndpointSlot.Destination, purpose.slot)
        assertEquals(RouteEndpoint.Picked(PickedPoint(12.5, 8.0, "level-1f", "1F")), purpose.returnTo.origin)
        val from = session.calls.last { it.first == "route.plan" }.second!!["from"] as kotlinx.serialization.json.JsonObject
        assertEquals(8.0, from["y"]!!.jsonPrimitive.double, 1e-9)
    }

    @Test
    fun a_route_preview_pages_its_plan_floor_by_floor() {
        map.responses["map.route_floors"] = ROUTE_FLOORS_JSON
        controller.directions(cafe)
        var preview = controller.state.value.phase as Phase.Preview
        assertEquals(listOf("level-1f", "level-b1f"), preview.floors.map { it.levelId })
        assertNull("the 3D overview shows the whole trip", preview.leg)
        assertEquals(0, map.count("map.set_markers"))

        // To the plan: the first leg, with a bubble on to B1F at its landing.
        controller.setMapMode(threeD = false)
        assertEquals("plan_2d", map.last("map.set_mode")!!["mode"]!!.jsonPrimitive.content)
        assertEquals(0, map.last("map.show_route_floor")!!["leg_index"]!!.jsonPrimitive.content.toInt())
        var bubble = sentMarkers().single()
        assertEquals("transition_next", bubble["class"]!!.jsonPrimitive.content)
        assertEquals(40.0, bubble["east_m"]!!.jsonPrimitive.double, 1e-9)
        assertEquals("level-1f", bubble["level_id"]!!.jsonPrimitive.content)
        assertEquals("B1F", controller.state.value.markers.single().floorName)

        // Tapping it pages to B1F, where a bubble leads back up.
        controller.onMarkerTap(StationController.MARKER_NEXT)
        preview = controller.state.value.phase as Phase.Preview
        assertEquals(1, preview.leg)
        assertEquals(1, map.last("map.show_route_floor")!!["leg_index"]!!.jsonPrimitive.content.toInt())
        bubble = sentMarkers().single()
        assertEquals("transition_back", bubble["class"]!!.jsonPrimitive.content)
        assertEquals("level-b1f", bubble["level_id"]!!.jsonPrimitive.content)
        assertEquals("1F", controller.state.value.markers.single().floorName)
        // A new viewport frames the leg in view again, not the whole trip.
        val framed = map.count("map.frame_route")
        controller.onViewportChanged()
        assertEquals(framed, map.count("map.frame_route"))
        assertEquals(1, map.last("map.show_route_floor")!!["leg_index"]!!.jsonPrimitive.content.toInt())

        // The floor rail pages too: 1F is the first leg.
        val shown = map.count("map.show_route_floor")
        controller.setFloor(1)
        assertEquals(shown + 1, map.count("map.show_route_floor"))
        assertEquals(0, (controller.state.value.phase as Phase.Preview).leg)
        controller.onMarkerTap(StationController.MARKER_BACK) // no leg before the first: nothing
        assertEquals(0, (controller.state.value.phase as Phase.Preview).leg)

        // Back to 3D from the lower storey: the cut goes above the route's top storey (1F) before the
        // whole trip is framed, or the legs above B1F would be sliced off.
        controller.onMarkerTap(StationController.MARKER_NEXT)
        assertEquals(1, (controller.state.value.phase as Phase.Preview).leg)
        controller.setMapMode(threeD = true)
        assertEquals(1, map.last("map.set_floor")!!["floor"]!!.jsonPrimitive.content.toInt())
        assertEquals(
            listOf("map.set_floor", "map.frame_route"),
            map.calls.map { it.first }.filter { it == "map.set_floor" || it == "map.frame_route" || it == "map.show_route_floor" }.takeLast(2),
        )
        assertNull((controller.state.value.phase as Phase.Preview).leg)
        assertEquals(framed + 1, map.count("map.frame_route"))
        assertTrue(sentMarkers().isEmpty())

        // Leaving the preview leaves no bubble behind.
        controller.setMapMode(threeD = false)
        assertEquals(1, sentMarkers().size)
        controller.back()
        assertTrue(sentMarkers().isEmpty())
    }

    // ── Categories, result pins, and one-level back stack ─────────────────

    @Test
    fun result_sets_rank_by_walking_from_the_traveller_and_offer_recovery() {
        session.searchHitsJson = """{"hits":[{"poi_id":"poi-cafe","name":{"ja":"カフェ","en":"Cafe"},"category":"room","level_id":"level-1f","walk_s":95.0,"walk_m":118.0,"zone_relation":"same_zone"}]}"""
        controller.openCategory(controller.state.value.categories.first())
        val rank = session.calls.last { it.first == "search.query" }.second!!["rank_by_walking"]!!.jsonObject
        val from = rank["from"]!!.jsonObject
        assertTrue("walks start where the route preview starts", from.containsKey("level_id") || from.containsKey("poi_id"))
        assertEquals("fastest", rank["profile"]!!.jsonPrimitive.content)
        val hit = (controller.state.value.phase as Phase.Results).results.single()
        assertEquals(2, hit.walkMinutes)
        assertFalse(hit.isViaGate)

        session.searchHitsJson = """{"hits":[],"recovery":{"other_zone":{"paid":"free","count":4},"suggested_chips":[]}}"""
        controller.setResultFilter(ResultFilter(paid = PaidFilter.Paid))
        val recovery = (controller.state.value.phase as Phase.Results).recovery
        assertEquals(SearchRecovery.OtherZone("free", 4), recovery?.otherZone)
        session.searchHitsJson = null
    }

    @Test
    fun an_out_of_service_or_via_gate_first_hit_never_becomes_the_hero() {
        assertFalse(controller.state.value.hasZones)
        val lift = """{"poi_id":"poi-lift","name":{"ja":"エレベーター","en":"Elevator"},"category":"elevator","level_id":"level-1f","walk_s":10.0,"zone_relation":"same_zone","out_of_service":true}"""
        val cafe = """{"poi_id":"poi-cafe","name":{"ja":"カフェ","en":"Cafe"},"category":"room","level_id":"level-1f","walk_s":95.0,"zone_relation":"same_zone"}"""
        session.searchHitsJson = """{"hits":[$lift,$cafe]}"""
        controller.openCategory(controller.state.value.categories.first())
        val results = (controller.state.value.phase as Phase.Results).results
        assertEquals(listOf(true, false), results.map { it.outOfService })
        assertNull("an out-of-service lift is never the hero", Poi.heroOf(results))
        assertEquals("poi-cafe", Poi.heroOf(results.drop(1))?.poiId)

        // Not ranked by walking, or only through a gate: no hero either. Packages
        // without zones still get one; only the gate wording depends on zones.
        assertNull(Poi.heroOf(listOf(results[1].copy(walkS = null))))
        assertNull(Poi.heroOf(listOf(results[1].copy(zoneRelation = "via_gate"))))
        assertNull(Poi.heroOf(emptyList()))
        session.searchHitsJson = null
    }

    private fun sentResultSet(): List<String> =
        (map.last("map.set_result_set")!!["poi_ids"] as kotlinx.serialization.json.JsonArray).map { it.jsonPrimitive.content }

    @Test
    fun load_filters_zero_count_categories_and_reports_zones() {
        assertEquals(listOf("cafe"), controller.state.value.categories.map { it.id })
        assertEquals(listOf("cafe", "exit"), controller.state.value.allCategories.map { it.id })
        assertFalse(controller.state.value.hasZones)

        session.categoriesJson = """{"has_zones":true,"chips":[{"id":"restroom","label":{"ja":"トイレ","en":"Restrooms"},"icon_id":"poi_default_toilet","count":2,"is_quick":true}],"categories":[{"id":"restroom","label":{"ja":"トイレ","en":"Restrooms"},"icon_id":"poi_default_toilet","count":2,"is_quick":true}]}"""
        controller.load(
            KnzJson.decodeFromString(PACKAGE_INFO_JSON),
            KnzJson.decodeFromString(POIS_JSON),
            Lang.Ja,
        )
        assertTrue(controller.state.value.hasZones)
        assertEquals(listOf("restroom"), controller.state.value.categories.map { it.id })
    }

    @Test
    fun opening_category_pins_results_and_supports_one_level_back_stack() {
        val chip = controller.state.value.categories.first()
        controller.openCategory(chip)

        val res = controller.state.value.phase as Phase.Results
        assertEquals("cafe", res.categoryId)
        assertEquals(listOf("poi-cafe"), res.results.map { it.poiId })
        assertEquals("cafe", session.calls.last { it.first == "search.query" }.second!!["category"]!!.jsonPrimitive.content)
        assertEquals(listOf("poi-cafe"), sentResultSet())
        val resultSetCalls = map.count("map.set_result_set")

        // Tapping a result opens Place Detail while keeping result pins active.
        controller.selectPoi("poi-cafe")
        assertEquals(Phase.Detail(cafe), controller.state.value.phase)
        assertEquals("pins stay active while inspecting a result", resultSetCalls, map.count("map.set_result_set"))

        // Closing Detail returns to the result list, keeping result pins active.
        assertTrue(controller.back())
        val returned = controller.state.value.phase as Phase.Results
        assertEquals("cafe", returned.categoryId)
        assertEquals("map.clear_selection", map.calls.last().first)
        assertEquals("closing detail must not clear result pins", resultSetCalls, map.count("map.set_result_set"))

        // Closing the result list clears map.set_result_set and returns to browse.
        assertTrue(controller.back())
        assertEquals(Phase.Browse, controller.state.value.phase)
        assertEquals(resultSetCalls + 1, map.count("map.set_result_set"))
        assertTrue(sentResultSet().isEmpty())
    }

    @Test
    fun submitting_search_enters_result_set_and_paid_filter_honors_has_zones() {
        controller.openSearch()
        controller.setQuery("cafe")
        controller.submitSearch()
        val submitted = controller.state.value.phase as Phase.Results
        assertEquals("cafe", submitted.query)
        assertEquals(listOf("poi-cafe"), sentResultSet())

        // When hasZones is false, paid filter is coerced back to All and omitted from search.query.
        controller.setResultFilter(ResultFilter(thisFloor = true, paid = PaidFilter.Paid), activeLevelId = "level-1f")
        val filteredNoZones = controller.state.value.phase as Phase.Results
        assertEquals(PaidFilter.All, filteredNoZones.filter.paid)
        val lastQuery = session.calls.last { it.first == "search.query" }.second!!
        assertEquals("level-1f", lastQuery["level_id"]!!.jsonPrimitive.content)
        assertNull(lastQuery["paid"])

        // When hasZones is true, paid filter is forwarded to search.query.
        session.categoriesJson = """{"has_zones":true,"chips":[{"id":"cafe","label":{"ja":"カフェ","en":"Cafe"},"icon_id":"poi_default_shop","count":1,"is_quick":true}],"categories":[]}"""
        controller.load(
            KnzJson.decodeFromString(PACKAGE_INFO_JSON),
            KnzJson.decodeFromString(POIS_JSON),
            Lang.Ja,
        )
        controller.openCategory(controller.state.value.categories.first())
        controller.setResultFilter(ResultFilter(paid = PaidFilter.Free))
        val filteredWithZones = controller.state.value.phase as Phase.Results
        assertEquals(PaidFilter.Free, filteredWithZones.filter.paid)
        assertEquals("free", session.calls.last { it.first == "search.query" }.second!!["paid"]!!.jsonPrimitive.content)
    }

    @Test
    fun switching_floor_re_queries_results_when_this_floor_filter_is_active() {
        val chip = controller.state.value.categories.first()
        controller.openCategory(chip)

        // Without thisFloor active, switching floors does not re-query search.query.
        val queriesBefore = session.count("search.query")
        controller.setFloor(0)
        assertEquals(queriesBefore, session.count("search.query"))

        // Enable thisFloor on 1F (floor index 1 -> level-1f).
        controller.setResultFilter(ResultFilter(thisFloor = true), activeLevelId = "level-1f")
        assertEquals("level-1f", session.calls.last { it.first == "search.query" }.second!!["level_id"]!!.jsonPrimitive.content)
        assertEquals(listOf("poi-cafe"), sentResultSet())

        // Switching to B1F (floor index 0 -> level-b1f) re-queries Results for B1F and refreshes result pins.
        session.searchHitsJson = """{"hits":[]}"""
        controller.setFloor(0)
        val b1fQuery = session.calls.last { it.first == "search.query" }.second!!
        assertEquals("level-b1f", b1fQuery["level_id"]!!.jsonPrimitive.content)
        assertEquals("cafe", b1fQuery["category"]!!.jsonPrimitive.content)
        assertTrue((controller.state.value.phase as Phase.Results).results.isEmpty())
        assertTrue(sentResultSet().isEmpty())

        // Switching back to 1F restores the 1F results.
        session.searchHitsJson = null
        controller.setFloor(1)
        assertEquals("level-1f", session.calls.last { it.first == "search.query" }.second!!["level_id"]!!.jsonPrimitive.content)
        assertEquals(listOf("poi-cafe"), (controller.state.value.phase as Phase.Results).results.map { it.poiId })
        assertEquals(listOf("poi-cafe"), sentResultSet())
    }

    @Test
    fun arrival_exit_preserves_floor_mode_and_heading_while_mid_trip_cancel_resets_to_plan() {
        // 1. Mid-trip cancel (BEFORE arriving) still calls showStationPlan() (2D north-up overview).
        controller.directions(cafe)
        controller.startNav()
        controller.tick(0.2)
        assertFalse((controller.state.value.phase as Phase.Navigating).arrived)
        val beforeCancel = map.calls.size
        controller.endNav()
        val cancelCalls = map.calls.drop(beforeCancel).filter { it.first.startsWith("map.") }
        assertEquals(
            listOf("map.clear_selection", "map.set_floor", "map.set_mode", "map.fly_to", "map.frame_station"),
            cancelCalls.map { it.first },
        )
        assertEquals("plan_2d", map.last("map.set_mode")!!["mode"]!!.jsonPrimitive.content)

        // 2. Arrived exit preserves 3D mode, destination floor, and heading with 800 ms smooth ease.
        controller.directions(cafe)
        controller.startNav()
        controller.setMapMode(threeD = true)
        controller.confirmArrival()
        assertTrue((controller.state.value.phase as Phase.Navigating).arrived)
        val beforeDone = map.calls.size
        controller.endNav()
        assertEquals(Phase.Browse, controller.state.value.phase)
        val doneCalls = map.calls.drop(beforeDone).filter { it.first.startsWith("map.") }
        assertEquals(listOf("map.clear_selection", "map.set_floor", "map.fly_to"), doneCalls.map { it.first })
        assertTrue("arrival exit must not call map.set_mode", doneCalls.none { it.first == "map.set_mode" })
        assertTrue("arrival exit must not call map.frame_station", doneCalls.none { it.first == "map.frame_station" })
        val exitFly = doneCalls.last { it.first == "map.fly_to" }.second!!
        assertEquals(StationController.ARRIVAL_EXIT_SPAN_M, exitFly["span_m"]!!.jsonPrimitive.double, 1e-9)
        assertEquals(StationController.ARRIVAL_EXIT_DURATION_MS, exitFly["duration_ms"]!!.jsonPrimitive.double, 1e-9)
        assertNull(exitFly["azimuth_rad"])
        assertNull(exitFly["tilt_rad"])
        assertNull(exitFly["follow"])
    }

    @Test
    fun arrival_open_details_and_my_spot_quick_save_work_on_arrived_destination() {
        controller.directions(cafe)
        controller.startNav()
        controller.confirmArrival()
        assertTrue((controller.state.value.phase as Phase.Navigating).arrived)

        // Toggle save directly while on the arrival card.
        val savedRes = controller.toggleSavePoi(cafe)
        assertTrue(savedRes is SaveSpotResult.Saved)
        assertTrue(controller.state.value.mySpots.any { it.poi?.poiId == cafe.poiId })

        // Jump straight to Place Detail without resetting to 2D whole-station overview.
        val beforeDetails = map.calls.size
        controller.openArrivedDetails()
        assertEquals(Phase.Detail(cafe), controller.state.value.phase)
        val detailCalls = map.calls.drop(beforeDetails).filter { it.first == "map.frame_station" || it.first == "map.set_mode" || it.first == "map.focus_poi" }
        assertTrue(detailCalls.none { it.first == "map.frame_station" })
        assertTrue(detailCalls.none { it.first == "map.set_mode" })
        assertEquals(cafe.poiId, detailCalls.last { it.first == "map.focus_poi" }.second!!["poi_id"]!!.jsonPrimitive.content)
    }

    @Test
    fun scan_anchor_and_https_deep_link_update_position_and_route_to_destination() {
        session.scanAnchorJson = """
            {
              "estimate": {"seq": 9, "xyz": [20.0, 5.0, 0.0], "level_id": "level-1f", "floor_short_name": "1F", "tier": "anchor", "accuracy_m": 1.0, "floor_locked": true},
              "anchor": {"anchor_id": "A3", "matched": "sign_code", "node_id": 1, "level_id": "level-1f", "to": "${cafe.poiId}"},
              "to": "${cafe.poiId}"
            }
        """.trimIndent()
        val ok = controller.handleIncomingAnchorUrl("https://nav.example.invalid/anchor?code=A3&to=${cafe.poiId}")
        assertTrue(ok)
        assertEquals("level-1f", controller.state.value.here?.levelId)
        val preview = controller.state.value.phase as? Phase.Preview
        assertNotNull("https anchor URL with `to` should open route preview", preview)
        assertEquals(RouteEndpoint.Place(cafe), preview!!.destination)
    }

    @Test
    fun transition_bubbles_render_in_3d_when_inspecting_a_route_floor() {
        map.responses["map.route_floors"] = ROUTE_FLOORS_JSON
        controller.directions(cafe)
        controller.setMapMode(threeD = true)
        assertNull("3D overview starts on full trip", (controller.state.value.phase as Phase.Preview).leg)
        // Picking a route storey on the floor rail in 3D pages to that leg and surfaces TransitionNext!
        controller.setFloor(1)
        val preview = controller.state.value.phase as Phase.Preview
        assertEquals(0, preview.leg)
        val bubble = sentMarkers().single()
        assertEquals("transition_next", bubble["class"]!!.jsonPrimitive.content)
        assertEquals("B1F", controller.state.value.markers.single().floorName)
    }

    @Test
    fun manual_peek_locks_viewed_floor_during_active_nav_until_recenter() {
        controller.directions(cafe)
        controller.startNav()
        assertTrue((controller.state.value.phase as Phase.Navigating).following)
        assertFalse((controller.state.value.phase as Phase.Navigating).manualPeek)

        // Tapping another floor enters ManualPeek and locks floor against subsequent position updates.
        controller.setFloor(0)
        var nav = controller.state.value.phase as Phase.Navigating
        assertFalse(nav.following)
        assertTrue(nav.manualPeek)
        val setFloorsBeforeTick = map.count("map.set_floor")
        controller.tick(0.25)
        assertEquals("ManualPeek must prevent follow() from snapping floor back", setFloorsBeforeTick, map.count("map.set_floor"))

        // Recenter / Locate releases ManualPeek and snaps back to the live floor.
        controller.locate()
        nav = controller.state.value.phase as Phase.Navigating
        assertTrue(nav.following)
        assertFalse(nav.manualPeek)
    }
}
