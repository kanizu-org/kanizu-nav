package dev.kanizu.nav.state

import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import kotlinx.serialization.json.float
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The same cases as `apps/web/scripts/check-routing.ts` check 11, so the shells agree. */
class FloorRailModelTest {
    // A 12-storey tower, top-down: 30F 29F 28F 7F 6F 5F 4F 3F 2F 1F B1 B2 (floor index = position from the bottom).
    private val ordinals = listOf(30, 29, 28, 7, 6, 5, 4, 3, 2, 1, -1, -2)
    private val tower = ordinals.mapIndexed { i, o -> RailFloor(index = ordinals.size - 1 - i, ordinal = o) }

    @Test
    fun seven_storeys_or_fewer_show_every_floor() {
        assertEquals(RailWindow(0, 7, compact = false), FloorRailModel.railWindow(7, 3))
        assertEquals(0..0, FloorRailModel.offsetRange(7, 3))
        assertTrue(FloorRailModel.railEntries(tower.take(7), FloorRailModel.railWindow(7, 0)).none { it is RailEntry.Gap })
    }

    @Test
    fun a_tall_station_shows_five_whole_pills_around_the_active_floor() {
        assertEquals(RailWindow(0, 5, compact = true), FloorRailModel.railWindow(12, 0))
        assertEquals(RailWindow(7, 12, compact = true), FloorRailModel.railWindow(12, 11))
        assertEquals(RailWindow(2, 7, compact = true), FloorRailModel.railWindow(12, 4))
        val range = FloorRailModel.offsetRange(12, 4)
        assertEquals(RailWindow(0, 5, compact = true), FloorRailModel.railWindow(12, 4, range.first))
        assertEquals(RailWindow(7, 12, compact = true), FloorRailModel.railWindow(12, 4, range.last))
    }

    @Test
    fun skipped_storeys_get_one_divider_and_the_steppers_carry_what_is_past_them() {
        val window = FloorRailModel.railWindow(12, 4)
        val entries = FloorRailModel.railEntries(tower, window)
        assertEquals(listOf(RailEntry.Gap(2, 3)), entries.filterIsInstance<RailEntry.Gap>())
        assertEquals(5, entries.count { it is RailEntry.Floor })
        // Route on 30F and B2; results on 29F (2), 1F (3), B1 (1).
        val byOrdinal = tower.associate { it.ordinal to it.index }
        val route = setOf(byOrdinal.getValue(30), byOrdinal.getValue(-2))
        val counts = mapOf(byOrdinal.getValue(29) to 2, byOrdinal.getValue(1) to 3, byOrdinal.getValue(-1) to 1)
        val (above, below) = FloorRailModel.offWindow(tower, window, route, counts)
        assertEquals(OffWindow(route = true, count = 2, floors = 2), above)
        assertEquals(OffWindow(route = true, count = 4, floors = 5), below)
    }

    @Test
    fun all_floors_stacks_at_most_five_storeys_and_tall_stacks_spread_less() {
        val idx = tower.associate { it.ordinal to it.index }
        assertEquals(setOf(5, 4, 3, 2, 1).map { idx.getValue(it) }.toSet(), FloorRailModel.stackedFloors(tower, idx.getValue(5)))
        assertEquals(5, FloorRailModel.stackStoreys(tower, idx.getValue(5)))
        assertEquals(1, FloorRailModel.stackStoreys(tower, idx.getValue(-2)))
        assertEquals(2.2f, FloorRailModel.explodeMax(1), 1e-6f)
        assertEquals(1.15f, FloorRailModel.explodeMax(5), 1e-6f)
        assertEquals(1.15f, FloorRailModel.explodeMax(9), 1e-6f)
        assertEquals(1f, FloorRailModel.effectiveExplode(2f, CutawayMode.SingleFloor, 2), 0f)
        assertEquals(1.15f, FloorRailModel.effectiveExplode(2f, CutawayMode.Stack, 5), 1e-6f)
        assertEquals(1.4f, FloorRailModel.effectiveExplode(1.4f, CutawayMode.Stack, 2), 1e-6f)
        assertEquals(listOf(FloorGroupKey.Above to 10, FloorGroupKey.Below to 2), FloorRailModel.floorGroups(tower).map { it.first to it.second.size })
    }

    @Test
    fun rail_floors_come_top_down_with_their_level_ordinals() {
        val info = KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON)
        assertEquals(listOf(RailFloor(1, 0), RailFloor(0, -1)), FloorRailModel.railFloors(info))
    }

    @Test
    fun the_controller_sends_cutaway_mode_and_keeps_the_requested_spread() {
        val map = FakeMap()
        val controller = StationController(FakeSession()).also {
            it.map = map
            it.load(KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON), KnzJson.decodeFromString<List<Poi>>(POIS_JSON), Lang.Ja)
        }
        assertEquals(CutawayMode.SingleFloor, controller.state.value.cutawayMode)
        assertEquals("a new map already opens on a single floor", 0, map.count("map.set_cutaway_mode"))
        controller.setCutawayMode(CutawayMode.Stack)
        assertEquals("stack", map.last("map.set_cutaway_mode")!!["mode"]!!.jsonPrimitive.content)
        controller.setCutawayMode(CutawayMode.Stack)
        assertEquals("the same mode twice is one call", 1, map.count("map.set_cutaway_mode"))
        controller.setExplode(3f)
        assertEquals(2.2f, map.last("map.set_explode")!!["factor"]!!.jsonPrimitive.float, 1e-6f)
        assertEquals(2.2f, controller.state.value.explode, 1e-6f)
        // A reload (a new map) carries the user's choice over.
        controller.load(KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON), KnzJson.decodeFromString<List<Poi>>(POIS_JSON), Lang.Ja)
        assertEquals(CutawayMode.Stack, controller.state.value.cutawayMode)
        assertEquals(2, map.count("map.set_cutaway_mode"))
        assertEquals(2, map.count("map.set_explode"))
    }

    @Test
    fun scrollable_rail_threshold_centring_and_edge_cues() {
        assertFalse(FloorRailModel.isScrollable(6))
        assertTrue(FloorRailModel.isScrollable(7))
        assertTrue(FloorRailModel.isScrollable(15))

        val rowHeight = 44f
        val viewportHeight = rowHeight * FloorRailModel.RAIL_VISIBLE_ROWS // 242f
        val maxScroll = 12 * rowHeight - viewportHeight // 286f

        // Top and bottom active floors clamp cleanly to 0 and maxScroll.
        assertEquals(0f, FloorRailModel.centeredScrollOffset(0, 12, rowHeight, viewportHeight), 1e-4f)
        assertEquals(maxScroll, FloorRailModel.centeredScrollOffset(11, 12, rowHeight, viewportHeight), 1e-4f)
        // Middle floor (index 5, centre at 242f) centres at 242 - 121 = 121f.
        assertEquals(121f, FloorRailModel.centeredScrollOffset(5, 12, rowHeight, viewportHeight), 1e-4f)

        val byOrdinal = tower.associate { it.ordinal to it.index }
        val route = setOf(byOrdinal.getValue(30), byOrdinal.getValue(-2))
        val counts = mapOf(byOrdinal.getValue(29) to 2, byOrdinal.getValue(-1) to 3)

        // At top: cannot scroll up, can scroll down, route & count below.
        val topCues = FloorRailModel.scrollCues(tower, 0f, viewportHeight, rowHeight, route, counts)
        assertEquals(RailScrollCues(false, true, false, true, 0, 3), topCues)

        // At centre (scroll = 121f): can scroll both ways, route and counts on both sides.
        val midCues = FloorRailModel.scrollCues(tower, 121f, viewportHeight, rowHeight, route, counts)
        assertEquals(RailScrollCues(true, true, true, true, 2, 3), midCues)

        // At bottom (scroll = maxScroll): can scroll up, cannot scroll down, route & count above.
        val botCues = FloorRailModel.scrollCues(tower, maxScroll, viewportHeight, rowHeight, route, counts)
        assertEquals(RailScrollCues(true, false, true, false, 2, 0), botCues)

        // Row tick detents advance once per row height.
        assertEquals(0, FloorRailModel.scrollRowTick(0f, rowHeight, 12))
        assertEquals(0, FloorRailModel.scrollRowTick(21f, rowHeight, 12))
        assertEquals(1, FloorRailModel.scrollRowTick(23f, rowHeight, 12))
        assertEquals(11, FloorRailModel.scrollRowTick(999f, rowHeight, 12))
    }
}
