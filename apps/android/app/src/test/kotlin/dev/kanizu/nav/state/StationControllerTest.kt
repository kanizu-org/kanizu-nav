package dev.kanizu.nav.state

import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.double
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

    @Test
    fun loading_pins_the_traveller_at_an_exit_and_hides_hidden_pois() {
        val s = controller.state.value
        assertEquals("poi-exit", s.homePoiId)
        assertEquals(listOf("poi-cafe", "poi-exit"), s.pois.map { it.poiId })
        assertEquals("poi-exit", session.calls.single { it.first == "position.pin" }.second!!["at"]!!.let { KnzJson.encodeToString(kotlinx.serialization.json.JsonElement.serializer(), it) }.let { Regex("poi-exit").find(it)?.value })
        assertNotNull(s.here)
    }

    @Test
    fun directions_preview_both_profiles_then_draw_the_chosen_one() {
        controller.directions(cafe)
        val plans = session.calls.filter { it.first == "route.plan" }.map { it.second!! }
        // Two previews without guidance, then the chosen profile as the active route.
        assertEquals(listOf("false", "false", "true"), plans.map { it["guidance"]!!.jsonPrimitive.content })
        assertEquals("shortest", plans.last()["profile"]!!.jsonPrimitive.content)
        // From where the traveller stands, not from a POI.
        assertEquals("level-1f", plans.last()["from"]!!.let { (it as kotlinx.serialization.json.JsonObject)["level_id"]!!.jsonPrimitive.content })
        val phase = controller.state.value.phase as Phase.Preview
        assertTrue(phase.selected!!.isRoute)
        assertNotNull(phase.selected!!.guidance)
        assertEquals(setOf(RouteProfile.Shortest, RouteProfile.StepFree), phase.options.keys)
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
        assertEquals("map.frame_route", map.calls.last().first)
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
        assertEquals("plan_2d", map.last("map.set_mode")!!["mode"]!!.jsonPrimitive.content)
        // End drops the destination's selection and undoes heading-up even when the map was already in 2D: the
        // traveller's storey, north, flat, then re-frame.
        assertEquals(
            listOf("map.clear_selection", "map.set_floor", "map.set_mode", "map.fly_to", "map.frame_station"),
            map.calls.drop(beforeEnd).map { it.first }.filter { it.startsWith("map.") },
        )
        assertEquals(0.0, map.last("map.fly_to")!!["azimuth_rad"]!!.jsonPrimitive.double, 1e-9)
        assertEquals(0.0, map.last("map.fly_to")!!["tilt_rad"]!!.jsonPrimitive.double, 1e-9)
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
        controller.setQuery("caf")
        val query = session.calls.last { it.first == "search.query" }.second!!
        assertEquals("en", query["locale"]!!.jsonPrimitive.content)
        assertEquals(listOf("poi-cafe"), (controller.state.value.phase as Phase.Search).results.map { it.poiId })
        controller.setQuery("")
        assertNull(session.calls.drop(session.calls.indexOfLast { it.first == "search.query" } + 1).firstOrNull { it.first == "search.query" })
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
        // Ending it with the back gesture does the same.
        controller.selectPoi("poi-cafe")
        controller.directions(cafe)
        controller.startNav()
        val before = map.calls.size
        assertTrue(controller.back())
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
        // The map is framed on the storey the "you are here" pill names, before the framing reads it.
        val ending = map.calls.drop(beforeEnd)
        assertEquals(here.levelId, ending.last { it.first == "map.set_floor" }.second!!["level_id"]!!.jsonPrimitive.content)
        assertTrue(ending.indexOfFirst { it.first == "map.set_floor" } < ending.indexOfFirst { it.first == "map.frame_station" })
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
}
