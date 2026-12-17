package dev.kanizu.nav.ui

import androidx.annotation.DrawableRes
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.kanizu.nav.R

/** Resolves a canonical Sta.Navi icon ID (or POI category fallback) to its VectorDrawable resource. */
@DrawableRes
fun stanaviIconRes(iconId: String?, category: String? = null): Int {
    return iconId?.let(::iconDrawable) ?: category?.let(::iconDrawable) ?: when (category?.lowercase()) {
        "restroom" -> R.drawable.ic_stanavi_toilet
        "coinlocker" -> R.drawable.ic_stanavi_locker
        "ticket_office", "reserved_seat", "ticketing" -> R.drawable.ic_stanavi_ticket
        "souvenir_bento", "convenience", "cafe", "takeout", "retail", "food", "restaurant" -> R.drawable.ic_stanavi_shop
        "stairs" -> R.drawable.ic_stanavi_stair
        "faregate", "exit", "entrance", "platform" -> R.drawable.ic_stanavi_gate
        "info" -> R.drawable.ic_stanavi_information
        "firstaid", "first_aid" -> R.drawable.ic_stanavi_clinic
        else -> R.drawable.ic_stanavi_other
    }
}

@DrawableRes
private fun iconDrawable(raw: String): Int? {
    val stem = raw.trim().lowercase().substringAfterLast('/').removeSuffix(".svg")
        .removePrefix("marker_")
        .removePrefix("poi_default_")
        .removePrefix("map_facility_")
        .removePrefix("map_floor_access_")
        .removePrefix("ic_stanavi_")
    return when (stem) {
        "aed" -> R.drawable.ic_stanavi_aed
        "atm" -> R.drawable.ic_stanavi_atm
        "baby" -> R.drawable.ic_stanavi_baby
        "battery" -> R.drawable.ic_stanavi_battery
        "beacon" -> R.drawable.ic_stanavi_beacon
        "bus" -> R.drawable.ic_stanavi_bus
        "clinic" -> R.drawable.ic_stanavi_clinic
        "gate" -> R.drawable.ic_stanavi_gate
        "information" -> R.drawable.ic_stanavi_information
        "locker" -> R.drawable.ic_stanavi_locker
        "lost" -> R.drawable.ic_stanavi_lost
        "midori_no_madoguchi" -> R.drawable.ic_stanavi_midori_no_madoguchi
        "multipurpose_toilet" -> R.drawable.ic_stanavi_multipurpose_toilet
        "other" -> R.drawable.ic_stanavi_other
        "parking" -> R.drawable.ic_stanavi_parking
        "police" -> R.drawable.ic_stanavi_police
        "shop" -> R.drawable.ic_stanavi_shop
        "smoking" -> R.drawable.ic_stanavi_smoking
        "taxi" -> R.drawable.ic_stanavi_taxi
        "ticket" -> R.drawable.ic_stanavi_ticket
        "toilet" -> R.drawable.ic_stanavi_toilet
        "toilet_man" -> R.drawable.ic_stanavi_toilet_man
        "toilet_woman" -> R.drawable.ic_stanavi_toilet_woman
        "waiting_room" -> R.drawable.ic_stanavi_waiting_room
        "wifi" -> R.drawable.ic_stanavi_wifi
        "elevator" -> R.drawable.ic_stanavi_elevator
        "elevator_down" -> R.drawable.ic_stanavi_elevator_down
        "elevator_up" -> R.drawable.ic_stanavi_elevator_up
        "escalator" -> R.drawable.ic_stanavi_escalator
        "slope" -> R.drawable.ic_stanavi_slope
        "stair" -> R.drawable.ic_stanavi_stair
        else -> null
    }
}

/** Renders a canonical Sta.Navi pictogram from `res/drawable/ic_stanavi_*.xml`. */
@Composable
fun StaNaviIcon(
    iconId: String?,
    category: String? = null,
    size: Dp = 24.dp,
    modifier: Modifier = Modifier,
) {
    Image(
        painter = painterResource(stanaviIconRes(iconId, category)),
        contentDescription = null,
        modifier = modifier.size(size),
    )
}
