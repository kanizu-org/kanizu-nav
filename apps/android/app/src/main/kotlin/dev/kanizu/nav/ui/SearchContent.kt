package dev.kanizu.nav.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.material3.minimumInteractiveComponentSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.i18n.categoryLabel
import dev.kanizu.nav.state.MySpotStrings
import dev.kanizu.nav.state.Phase
import dev.kanizu.nav.state.ResolvedMySpot
import dev.kanizu.nav.state.RouteEndpointSlot
import dev.kanizu.nav.state.SearchPurpose

/** Search over the station's POIs (`search.query`, bilingual prefix and fuzzy match in the core), in the sheet at its large detent. */
@Composable
fun SearchContent(
    phase: Phase.Search,
    lang: Lang,
    floorName: (String?) -> String,
    canUseCurrentLocation: Boolean,
    hereFloor: String?,
    onQuery: (String) -> Unit,
    onSubmit: () -> Unit,
    onPick: (Poi) -> Unit,
    onCurrentLocation: () -> Unit,
    onPickOnMap: () -> Unit,
    onCancel: () -> Unit,
    mySpots: List<ResolvedMySpot> = emptyList(),
    onPickSavedSpot: (String) -> Unit = {},
) {
    val focus = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    val list = rememberLazyListState()
    val pickPurpose = phase.purpose as? SearchPurpose.PickEndpoint
    LaunchedEffect(Unit) { focus.requestFocus() }
    // Scrolling the results puts the keyboard away.
    LaunchedEffect(list) {
        snapshotFlow { list.isScrollInProgress }.collect { scrolling -> if (scrolling) keyboard?.hide() }
    }
    Column(Modifier.fillMaxSize().imePadding()) {
        if (pickPurpose != null) {
            val title = when (pickPurpose.slot) {
                RouteEndpointSlot.Origin -> Str.chooseStart
                RouteEndpointSlot.Destination -> Str.chooseDestination
            }.get(lang)
            Text(
                title,
                style = SnText.headline,
                color = SnColor.ink,
                modifier = Modifier.padding(start = SnSpace.s4, end = SnSpace.s4, top = SnSpace.s4).semantics { heading() },
            )
        }
        Row(Modifier.padding(SnSpace.s3), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
            Row(
                Modifier.weight(1f).defaultMinSize(minHeight = SnSpace.hit).clip(RoundedCornerShape(SnRadius.md)).background(SnColor.fill).padding(horizontal = SnSpace.s3),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
            ) {
                SnIcon(SnIcons.search, SnColor.ink3, size = 18.sp)
                Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                    val placeholder = Str.searchPlaceholder.get(lang)
                    if (phase.query.isEmpty()) Text(placeholder, style = SnText.body, color = SnColor.ink3, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    BasicTextField(
                        value = phase.query,
                        onValueChange = onQuery,
                        singleLine = true,
                        textStyle = SnText.body.copy(color = SnColor.ink),
                        cursorBrush = SolidColor(SnColor.brand),
                        keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.None, autoCorrectEnabled = false, imeAction = ImeAction.Search),
                        keyboardActions = KeyboardActions(
                            onSearch = {
                                if (pickPurpose == null && phase.query.isNotBlank()) {
                                    keyboard?.hide()
                                    onSubmit()
                                }
                            },
                        ),
                        modifier = Modifier.fillMaxWidth().focusRequester(focus).semantics { contentDescription = placeholder },
                    )
                }
            }
            SnButton(Str.cancel.get(lang), ButtonKind.Soft, small = true, onClick = onCancel)
        }
        val showShortcuts = pickPurpose != null && phase.query.isBlank()
        val showMySpots = phase.query.isBlank() && mySpots.isNotEmpty()
        if (phase.results.isEmpty() && !showShortcuts && !showMySpots) {
            Column(Modifier.fillMaxWidth().padding(SnSpace.s6).semantics(mergeDescendants = true) {}, verticalArrangement = Arrangement.spacedBy(SnSpace.s1)) {
                Text(Str.noResults.get(lang), style = SnText.headline, color = SnColor.ink)
                Text(Str.noResultsHint.get(lang), style = SnText.callout, color = SnColor.ink3)
            }
        }
        LazyColumn(Modifier.fillMaxSize(), state = list) {
            if (showShortcuts) {
                if (canUseCurrentLocation) {
                    item(key = "__shortcut_current_location") {
                        ShortcutRow(
                            icon = SnIcons.location,
                            iconBg = SnColor.routeSoft,
                            iconTint = SnColor.route,
                            title = Str.here.get(lang),
                            subtitle = hereFloor,
                            onClick = {
                                keyboard?.hide()
                                onCurrentLocation()
                            },
                        )
                        HorizontalDivider(Modifier.padding(start = SnSpace.s4 + SnSpace.s2), thickness = 0.5.dp, color = SnColor.hairline)
                    }
                }
                item(key = "__shortcut_pick_on_map") {
                    ShortcutRow(
                        icon = SnIcons.mapPin,
                        iconBg = SnColor.brandSoft,
                        iconTint = SnColor.brand,
                        title = Str.pickOnMap.get(lang),
                        subtitle = null,
                        onClick = {
                            keyboard?.hide()
                            onPickOnMap()
                        },
                    )
                    HorizontalDivider(thickness = 0.5.dp, color = SnColor.hairline)
                }
            }
            if (showMySpots) {
                item(key = "__header_my_spots") {
                    Text(
                        MySpotStrings.mySpots.get(lang),
                        style = SnText.micro,
                        color = SnColor.ink3,
                        modifier = Modifier.padding(start = SnSpace.s4, end = SnSpace.s4, top = SnSpace.s3, bottom = SnSpace.s1).semantics { heading() },
                    )
                }
                items(mySpots, key = { "__myspot_${it.spot.id}" }) { resolved ->
                    ShortcutRow(
                        icon = SnIcons.starFilled,
                        iconBg = SnColor.starSoft,
                        iconTint = SnColor.star,
                        title = resolved.spot.name,
                        subtitle = resolved.floorShortName ?: MySpotStrings.mapPoint.get(lang),
                        onClick = {
                            keyboard?.hide()
                            onPickSavedSpot(resolved.spot.id)
                        },
                    )
                    HorizontalDivider(Modifier.padding(start = SnSpace.s4 + SnSpace.s2), thickness = 0.5.dp, color = SnColor.hairline)
                }
            }
            items(phase.results, key = { it.poiId }) { poi ->
                Row(
                    Modifier
                        .fillMaxWidth()
                        .clickable(role = Role.Button) { onPick(poi) }
                        .minimumInteractiveComponentSize()
                        .padding(horizontal = SnSpace.s4, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(SnSpace.s3),
                ) {
                    StaNaviIcon(iconId = poi.stanaviIcon, category = poi.category, size = 28.dp)
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Text(poi.name.get(lang), style = SnText.body.copy(fontWeight = FontWeight.Medium).inLang(lang), color = SnColor.ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text(
                            listOfNotNull(categoryLabel(poi.category).get(lang), poi.name.other(lang)).joinToString(" · "),
                            style = if (lang == Lang.Ja) SnText.caption else SnText.caption.copy(localeList = JapaneseSignage),
                            color = SnColor.ink3,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    Tag(floorName(poi.levelId), bg = SnColor.ink, fg = SnColor.onAccent)
                }
                // As a plain system list rules its rows: from the row's first text to the trailing edge.
                HorizontalDivider(Modifier.padding(start = SnSpace.s4 + SnSpace.s2), thickness = 0.5.dp, color = SnColor.hairline)
            }
        }
    }
}

@Composable
private fun ShortcutRow(icon: ImageVector, iconBg: Color, iconTint: Color, title: String, subtitle: String?, onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .clickable(role = Role.Button, onClick = onClick)
            .minimumInteractiveComponentSize()
            .padding(horizontal = SnSpace.s4, vertical = SnSpace.s2),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(SnSpace.s3),
    ) {
        Box(Modifier.size(34.dp).clip(CircleShape).background(iconBg), contentAlignment = Alignment.Center) {
            SnIcon(icon, iconTint, size = 18.sp)
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(title, style = SnText.body.copy(fontWeight = FontWeight.Medium), color = SnColor.ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
            subtitle?.takeIf { it.isNotBlank() }?.let {
                Text(it, style = SnText.caption, color = SnColor.ink3, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
        SnIcon(SnIcons.chevronRight, SnColor.ink3, size = 16.sp)
    }
}
