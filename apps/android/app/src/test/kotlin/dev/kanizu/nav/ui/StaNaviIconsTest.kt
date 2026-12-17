package dev.kanizu.nav.ui

import dev.kanizu.nav.R
import org.junit.Assert.assertEquals
import org.junit.Test

class StaNaviIconsTest {
    @Test
    fun resolvesFacilityMarkersAndCategoryFallbacks() {
        for ((stem, drawable) in mapOf(
            "bus" to R.drawable.ic_stanavi_bus,
            "information" to R.drawable.ic_stanavi_information,
            "locker" to R.drawable.ic_stanavi_locker,
            "midori_no_madoguchi" to R.drawable.ic_stanavi_midori_no_madoguchi,
            "multipurpose_toilet" to R.drawable.ic_stanavi_multipurpose_toilet,
            "smoking" to R.drawable.ic_stanavi_smoking,
            "ticket" to R.drawable.ic_stanavi_ticket,
            "toilet_man" to R.drawable.ic_stanavi_toilet_man,
            "toilet_woman" to R.drawable.ic_stanavi_toilet_woman,
        )) {
            assertEquals(drawable, stanaviIconRes(stem))
            assertEquals(drawable, stanaviIconRes("icon/map_elements/map/facility/map_facility_$stem.svg"))
            assertEquals(drawable, stanaviIconRes(null, stem))
        }
        assertEquals(R.drawable.ic_stanavi_toilet_man, stanaviIconRes("marker_toilet_man"))
        assertEquals(R.drawable.ic_stanavi_elevator_up, stanaviIconRes("map_floor_access_elevator_up"))
        assertEquals(R.drawable.ic_stanavi_atm, stanaviIconRes("poi_default_atm"))
        assertEquals(R.drawable.ic_stanavi_toilet, stanaviIconRes("unknown", "restroom"))
    }
}
