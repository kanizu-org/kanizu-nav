package dev.kanizu.nav.state

import dev.kanizu.nav.BuildConfig
import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.LockerBays
import dev.kanizu.nav.core.Poi
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test

class LockerBaysTest {
    private fun locker(bays: LockerBays?) = Poi(poiId = "poi-lockers", category = "locker", lockerBays = bays)

    @Test
    fun locker_bays_decode_from_the_core_poi_json() {
        val json = """[{"poi_id":"poi-lockers","category":"locker","locker_bays":{"small":3,"medium":0,"large":1}},{"poi_id":"poi-atm","category":"atm","locker_bays":null}]"""
        val pois = KnzJson.decodeFromString<List<Poi>>(json)
        assertEquals(LockerBays(small = 3, medium = 0, large = 1), pois[0].lockerBays)
        assertEquals(4, pois[0].lockerBays!!.total)
        assertNull(pois[1].lockerBays)
    }

    @Test
    fun release_build_shows_bay_counts_and_never_availability() {
        val block = LockerBaysContent.block(locker(LockerBays(small = 3, medium = 0, large = 1)), isDebugBuild = false)
        assertNotNull(block)
        assertEquals(listOf(LockerBaySize.Small to 3, LockerBaySize.Large to 1), block!!.rows.map { it.size to it.bays })
        assertEquals(4, block.total)
        assertTrue("release rows carry no availability", block.rows.all { it.demoAvailability == null })
    }

    @Test
    fun debug_build_simulates_availability_on_every_row_deterministically() {
        // The generator is also gated on `BuildConfig.DEBUG`, so this only holds for `testDebugUnitTest`.
        assumeTrue(BuildConfig.DEBUG)
        val poi = locker(LockerBays(small = 2, medium = 2, large = 2))
        val block = LockerBaysContent.block(poi, isDebugBuild = true)!!
        assertEquals(3, block.rows.size)
        assertTrue("every debug row carries demo availability", block.rows.all { it.demoAvailability != null })
        assertEquals(block, LockerBaysContent.block(poi, isDebugBuild = true))
        // The counts are the same facts either way.
        assertEquals(block.rows.map { it.bays }, LockerBaysContent.block(poi, isDebugBuild = false)!!.rows.map { it.bays })
    }

    @Test
    fun no_bays_no_block() {
        assertNull(LockerBaysContent.block(locker(null), isDebugBuild = true))
        assertNull(LockerBaysContent.block(locker(LockerBays()), isDebugBuild = false))
    }

    @Test
    fun every_label_ships_five_languages() {
        val labels = listOf(LockerBaysContent.title, LockerBaysContent.demoData) +
            LockerBaySize.entries.map { it.label } + DemoAvailability.entries.map { it.label }
        for (label in labels) {
            for (lang in Lang.entries) assertTrue("$label for $lang", label.get(lang).isNotBlank())
            assertTrue(listOf(label.zhHant, label.zhHans, label.ko).all { !it.isNullOrBlank() })
        }
        assertEquals("合計 4台", LockerBaysContent.totalBays(4, Lang.Ja))
        assertEquals("1 bay", LockerBaysContent.bays(1, Lang.En))
        assertEquals("총 4대", LockerBaysContent.totalBays(4, Lang.Ko))
    }
}
