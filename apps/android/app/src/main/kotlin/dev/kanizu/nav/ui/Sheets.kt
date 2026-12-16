package dev.kanizu.nav.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.minimumInteractiveComponentSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.positionInParent
import androidx.compose.ui.platform.testTag
import kotlin.math.roundToInt
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.kanizu.nav.BuildConfig
import dev.kanizu.nav.core.CategoryChip
import dev.kanizu.nav.core.L10n
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.NavArrival
import dev.kanizu.nav.core.NavLookahead
import dev.kanizu.nav.core.NavPrompt
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.core.RoutePlan
import dev.kanizu.nav.core.RouteWarnings
import dev.kanizu.nav.core.StripSegment
import dev.kanizu.nav.guidance.VoicePreference
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.i18n.categoryLabel
import dev.kanizu.nav.state.ConnectorViewsIndex
import dev.kanizu.nav.state.ContentRecord
import dev.kanizu.nav.state.DemoAvailability
import dev.kanizu.nav.state.Format
import dev.kanizu.nav.state.LockerBaysBlock
import dev.kanizu.nav.state.LockerBaysContent
import dev.kanizu.nav.state.MAX_SPOT_NAME_LEN
import dev.kanizu.nav.state.MySpot
import dev.kanizu.nav.state.MySpotStrings
import dev.kanizu.nav.state.PaidFilter
import dev.kanizu.nav.state.Phase
import dev.kanizu.nav.state.PlaceContent
import dev.kanizu.nav.state.PlaceContentStrings
import dev.kanizu.nav.state.PositionStatus
import dev.kanizu.nav.state.ResolvedMySpot
import dev.kanizu.nav.state.ResolvedTransitionMetadata
import dev.kanizu.nav.state.ResultFilter
import dev.kanizu.nav.state.RouteEndpoint
import dev.kanizu.nav.state.RouteEndpointSlot
import dev.kanizu.nav.state.RouteProfile
import dev.kanizu.nav.state.StoreSections
import dev.kanizu.nav.state.TransitionStopStrings
import dev.kanizu.nav.state.resolveTransitionMetadata
import dev.kanizu.nav.state.sanitizeSpotName
import dev.kanizu.nav.state.texts

/** What a phase puts in the station sheet: it scrolls when the sheet is shorter than it. */
@Composable
private fun SheetContent(spacing: Dp, topPadding: Dp = SnSpace.s4, content: @Composable ColumnScope.() -> Unit) {
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(top = topPadding, bottom = SnSpace.s4),
        verticalArrangement = Arrangement.spacedBy(spacing),
        content = content,
    )
}

/** Name in the reading language; under it English (for Japanese) or the Japanese sign (for every other language). */
@Composable
internal fun BilingualTitle(name: L10n, lang: Lang, closeLabel: String? = null, onClose: (() -> Unit)? = null) {
    Row(Modifier.padding(horizontal = SnSpace.s4), verticalAlignment = Alignment.Top) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(name.get(lang), style = SnText.title.inLang(lang), color = SnColor.ink, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.semantics { heading() })
            if (lang == Lang.Ja) {
                name.other(lang)?.let { Text(it, style = SnText.callout, color = SnColor.ink3, maxLines = 1, overflow = TextOverflow.Ellipsis) }
            } else {
                name.secondaryJa(lang)?.let { SignageJa(it, SnText.callout, SnColor.ink3) }
            }
        }
        if (onClose != null && closeLabel != null) {
            Spacer(Modifier.width(SnSpace.s2))
            CloseButton(closeLabel, onClose)
        }
    }
}

/**
 * Reserved empty banner slot at the top of the home browse sheet for future
 * station announcements (zero height, renders nothing yet so there is no visual clutter).
 */
@Composable
fun HomeBannerSlot(modifier: Modifier = Modifier) {
    // Intentionally empty until station announcements are enabled.
}

@Composable
fun BrowseContent(
    station: PackageInfo?,
    here: String?,
    categories: List<CategoryChip>,
    allCategories: List<CategoryChip>,
    lang: Lang,
    onCategory: (CategoryChip) -> Unit,
    positionStatus: PositionStatus = PositionStatus.Locked,
    zoneAmbiguous: Boolean = false,
    suggestedLevelId: String? = null,
    floorName: (String?) -> String = { "—" },
    onZonePrompt: () -> Unit = {},
    onConfirmArrivedFloor: (String) -> Unit = {},
    mySpots: List<ResolvedMySpot> = emptyList(),
    onOpenMySpots: () -> Unit = {},
    onOpenSavedSpot: (String) -> Unit = {},
) {
    SheetContent(SnSpace.s3, topPadding = 0.dp) {
        HomeBannerSlot(Modifier.fillMaxWidth().testTag("home.banner.slot"))
        Column(verticalArrangement = Arrangement.spacedBy(SnSpace.s1)) {
            Row(
                Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = SnSpace.s4),
                horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
            ) {
                Row(
                    Modifier
                        .clickable(role = Role.Button, onClick = onOpenMySpots)
                        .minimumInteractiveComponentSize()
                        .clip(CircleShape)
                        .background(if (mySpots.isNotEmpty()) SnColor.starSoft else SnColor.fill)
                        .defaultMinSize(minHeight = 38.dp)
                        .padding(horizontal = 12.dp, vertical = 8.dp)
                        .testTag("browse.chip.mySpots"),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    SnIcon(
                        if (mySpots.isNotEmpty()) SnIcons.starFilled else SnIcons.star,
                        if (mySpots.isNotEmpty()) SnColor.star else SnColor.ink,
                        size = 18.sp,
                    )
                    Text(MySpotStrings.mySpots.get(lang), style = SnText.callout, color = SnColor.ink, maxLines = 1)
                    if (mySpots.isNotEmpty()) {
                        Text("${mySpots.size}", style = SnText.sign, color = SnColor.warn, maxLines = 1)
                    }
                }
                for (chip in categories) {
                    Row(
                        Modifier
                            .clickable(role = Role.Button) { onCategory(chip) }
                            .minimumInteractiveComponentSize()
                            .clip(CircleShape)
                            .background(SnColor.fill)
                            .defaultMinSize(minHeight = 38.dp)
                            .padding(horizontal = 12.dp, vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        StaNaviIcon(iconId = chip.iconId, size = 22.dp)
                        Text(chip.label.get(lang), style = SnText.callout, color = SnColor.ink, maxLines = 1)
                    }
                }
            }
            Column(verticalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
                BilingualTitle(station?.name ?: Str.appName, lang)
                Row(Modifier.padding(horizontal = SnSpace.s4), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
                    station?.let { Tag("${it.floors.size} ${Str.floorCountUnit.get(lang)}") }
                    here?.let { Tag("${Str.youAreHere.get(lang)} · $it", bg = SnColor.routeSoft, fg = SnColor.route) }
                    if (positionStatus == PositionStatus.Ambiguous) {
                        Tag(
                            (if (zoneAmbiguous) Str.positionAmbiguous else Str.positionApproximate).get(lang),
                            bg = SnColor.warnSoft,
                            fg = SnColor.warn,
                            modifier = Modifier.testTag("browse.positionAmbiguous"),
                        )
                    }
                }
                if (zoneAmbiguous) {
                    SnButton(
                        Str.zoneAmbiguousPrompt.get(lang),
                        ButtonKind.Tinted,
                        Modifier.fillMaxWidth().padding(horizontal = SnSpace.s4).testTag("browse.zoneAmbiguous"),
                        small = true,
                        onClick = onZonePrompt,
                    )
                }
                suggestedLevelId?.takeIf { it.isNotBlank() }?.let { lvl ->
                    SnButton(
                        Str.arrivedOnFloor(floorName(lvl)).get(lang),
                        ButtonKind.Tinted,
                        Modifier.fillMaxWidth().padding(horizontal = SnSpace.s4).testTag("browse.arrivedFloor"),
                        small = true,
                        onClick = { onConfirmArrivedFloor(lvl) },
                    )
                }
            }
        }
        Text(Str.prototypeNote.get(lang), style = SnText.caption, color = SnColor.ink3, modifier = Modifier.padding(horizontal = SnSpace.s4))
        Column(verticalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
            Row(
                Modifier.fillMaxWidth().padding(horizontal = SnSpace.s4),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    MySpotStrings.mySpots.get(lang),
                    style = SnText.micro,
                    color = SnColor.ink3,
                    modifier = Modifier.weight(1f).semantics { heading() },
                )
                if (mySpots.isNotEmpty()) {
                    Text(
                        "${mySpots.size}",
                        style = SnText.caption.copy(fontWeight = FontWeight.SemiBold),
                        color = SnColor.brand,
                        modifier = Modifier
                            .clip(RoundedCornerShape(SnRadius.xs))
                            .clickable(role = Role.Button, onClick = onOpenMySpots)
                            .padding(horizontal = 6.dp, vertical = 2.dp),
                    )
                }
            }
            if (mySpots.isEmpty()) {
                Text(
                    MySpotStrings.mySpotsEmpty.get(lang),
                    style = SnText.caption,
                    color = SnColor.ink3,
                    modifier = Modifier.padding(horizontal = SnSpace.s4),
                )
            } else {
                Column(
                    Modifier
                        .padding(horizontal = SnSpace.s4)
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(SnRadius.md))
                        .background(SnColor.fill),
                ) {
                    val preview = mySpots.take(3)
                    preview.forEachIndexed { index, resolved ->
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .clickable(role = Role.Button) { onOpenSavedSpot(resolved.spot.id) }
                                .defaultMinSize(minHeight = SnSpace.hit)
                                .padding(horizontal = SnSpace.s3, vertical = SnSpace.s2),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(SnSpace.s3),
                        ) {
                            SnIcon(SnIcons.starFilled, SnColor.star, size = 20.sp)
                            Text(
                                resolved.spot.name,
                                style = SnText.body.copy(fontWeight = FontWeight.Medium),
                                color = SnColor.ink,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f),
                            )
                            resolved.floorShortName?.let { Tag(it, bg = SnColor.ink, fg = SnColor.onAccent) }
                            SnIcon(SnIcons.chevronRight, SnColor.ink4, size = 16.sp)
                        }
                        if (index + 1 < preview.size) {
                            HorizontalDivider(Modifier.padding(start = 20.dp + SnSpace.s3 * 2), thickness = 0.5.dp, color = SnColor.hairline)
                        }
                    }
                }
            }
        }
        if (allCategories.isNotEmpty()) {
            Column(verticalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
                Text(
                    Str.categoriesHeader.get(lang),
                    style = SnText.micro,
                    color = SnColor.ink3,
                    modifier = Modifier.padding(horizontal = SnSpace.s4).semantics { heading() },
                )
                Column(
                    Modifier
                        .padding(horizontal = SnSpace.s4)
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(SnRadius.md))
                        .background(SnColor.fill),
                ) {
                    allCategories.forEachIndexed { index, chip ->
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .clickable(role = Role.Button) { onCategory(chip) }
                                .defaultMinSize(minHeight = SnSpace.hit)
                                .padding(horizontal = SnSpace.s3, vertical = SnSpace.s2),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(SnSpace.s3),
                        ) {
                            StaNaviIcon(iconId = chip.iconId, size = 26.dp)
                            Text(
                                chip.label.get(lang),
                                style = SnText.body.copy(fontWeight = FontWeight.Medium),
                                color = SnColor.ink,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f),
                            )
                            Text("${chip.count}", style = SnText.caption, color = SnColor.ink3)
                            SnIcon(SnIcons.chevronRight, SnColor.ink4, size = 16.sp)
                        }
                        if (index + 1 < allCategories.size) {
                            HorizontalDivider(Modifier.padding(start = 26.dp + SnSpace.s3 * 2), thickness = 0.5.dp, color = SnColor.hairline)
                        }
                    }
                }
            }
        }
    }
}

@Composable
fun ResultsContent(
    phase: Phase.Results,
    hasZones: Boolean,
    floorName: (String?) -> String,
    lang: Lang,
    onFilter: (ResultFilter) -> Unit,
    onPick: (Poi) -> Unit,
    onRoute: (Poi) -> Unit,
    onClose: () -> Unit,
    content: PlaceContent? = null,
    heroFor: @Composable (Poi) -> ImageBitmap? = { null },
    hasPosition: Boolean = true,
) {
    val filter = phase.filter
    val hero = if (hasPosition) Poi.heroOf(phase.results) else null
    SheetContent(SnSpace.s3) {
        Row(
            Modifier.padding(horizontal = SnSpace.s4),
            verticalAlignment = Alignment.Top,
            horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
        ) {
            phase.iconId?.let { iconId ->
                StaNaviIcon(iconId = iconId, size = 30.dp, modifier = Modifier.padding(top = 2.dp))
            }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    phase.title.get(lang),
                    style = SnText.title,
                    color = SnColor.ink,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.semantics { heading() },
                )
                Text(Str.resultCount(phase.results.size, lang), style = SnText.caption, color = SnColor.ink3)
            }
            CloseButton(Str.close.get(lang), onClose)
        }
        Row(
            Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = SnSpace.s4),
            horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
        ) {
            FilterChipPill(
                title = Str.filterThisFloor.get(lang),
                active = filter.thisFloor,
                onClick = { onFilter(filter.copy(thisFloor = !filter.thisFloor)) },
            )
            if (phase.categoryId == "restroom") {
                FilterChipPill(
                    title = Str.filterAccessible.get(lang),
                    active = filter.accessibleOnly,
                    onClick = { onFilter(filter.copy(accessibleOnly = !filter.accessibleOnly)) },
                )
            }
            if (hasZones) {
                FilterChipPill(
                    title = Str.filterFree.get(lang),
                    active = filter.paid == PaidFilter.Free,
                    onClick = { onFilter(filter.copy(paid = if (filter.paid == PaidFilter.Free) PaidFilter.All else PaidFilter.Free)) },
                )
                FilterChipPill(
                    title = Str.filterPaid.get(lang),
                    active = filter.paid == PaidFilter.Paid,
                    onClick = { onFilter(filter.copy(paid = if (filter.paid == PaidFilter.Paid) PaidFilter.All else PaidFilter.Paid)) },
                )
            }
            // Service chips light up only for badges the station's sidecar actually carries.
            for (badge in content?.badges.orEmpty()) {
                FilterChipPill(
                    title = badge.label.get(lang),
                    active = filter.badge == badge,
                    onClick = { onFilter(filter.copy(badge = if (filter.badge == badge) null else badge)) },
                )
            }
        }
        if (phase.results.isEmpty()) {
            Column(
                Modifier.fillMaxWidth().padding(horizontal = SnSpace.s4, vertical = SnSpace.s3),
                verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
            ) {
                Text(
                    (if (filter.isActive) Str.noMatchFilters else Str.noResults).get(lang),
                    style = SnText.headline,
                    color = SnColor.ink,
                )
                phase.recovery?.otherZone?.takeIf { it.count > 0 }?.let { other ->
                    val inside = other.paid == "paid"
                    SnButton(
                        (if (inside) Str.showInsideGates(other.count) else Str.showOutsideGates(other.count)).get(lang),
                        ButtonKind.Soft,
                        small = true,
                        onClick = { onFilter(filter.copy(paid = if (inside) PaidFilter.Paid else PaidFilter.Free)) },
                    )
                }
                phase.recovery?.otherFloors?.takeIf { it.count > 0 && filter.thisFloor }?.let { floors ->
                    SnButton(Str.showOtherFloors(floors.count).get(lang), ButtonKind.Soft, small = true, onClick = { onFilter(filter.copy(thisFloor = false)) })
                }
                if (filter.isActive) {
                    SnButton(Str.resetFilters.get(lang), ButtonKind.Soft, small = true, onClick = { onFilter(ResultFilter()) })
                } else {
                    Text(Str.noResultsHint.get(lang), style = SnText.callout, color = SnColor.ink3)
                }
            }
        } else {
            hero?.let { HeroCard(it, floorName(it.levelId), hasZones, lang, onPick = { onPick(it) }, onRoute = { onRoute(it) }, record = content?.get(it.poiId), photo = heroFor(it)) }
            // The hero is not listed again below its card.
            val rows = if (hero == null) phase.results else phase.results.drop(1)
            Column(Modifier.fillMaxWidth()) {
                rows.forEachIndexed { index, poi ->
                    // The row and its Go pill are sibling buttons, never one nested in the other.
                    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                        Row(
                            Modifier
                                .weight(1f)
                                .clickable(role = Role.Button) { onPick(poi) }
                                .minimumInteractiveComponentSize()
                                .padding(start = SnSpace.s4, top = 6.dp, bottom = 6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(SnSpace.s3),
                        ) {
                            val photo = heroFor(poi)
                            if (photo != null) {
                                Thumbnail(photo)
                            } else {
                                StaNaviIcon(iconId = poi.stanaviIcon, category = poi.category, size = 28.dp)
                            }
                            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                Text(
                                    poi.name.get(lang),
                                    style = SnText.body.copy(fontWeight = FontWeight.Medium).inLang(lang),
                                    color = SnColor.ink,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    listOfNotNull(categoryLabel(poi.category).get(lang), poi.name.other(lang)).joinToString(" · "),
                                    // Outside Japanese, the line ends with the Japanese sign: Japanese glyphs.
                                    style = if (lang == Lang.Ja) SnText.caption else SnText.caption.copy(localeList = JapaneseSignage),
                                    color = SnColor.ink3,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                ContentLine(content?.get(poi.poiId), lang)
                            }
                            if (hasPosition) {
                                poi.walkMinutes?.let { minutes ->
                                    Text(
                                        Str.walkMinutes(minutes).get(lang),
                                        style = SnText.caption.copy(fontWeight = FontWeight.SemiBold),
                                        color = if (poi.isViaGate) SnColor.ink3 else SnColor.ink,
                                    )
                                }
                            }
                            Tag(floorName(poi.levelId), bg = SnColor.ink, fg = SnColor.onAccent)
                        }
                        Box(Modifier.padding(horizontal = SnSpace.s3)) { GoPill(lang) { onRoute(poi) } }
                    }
                    if (index + 1 < rows.size) {
                        HorizontalDivider(Modifier.padding(start = 28.dp + SnSpace.s3 + SnSpace.s4), thickness = 0.5.dp, color = SnColor.hairline)
                    }
                }
            }
        }
    }
}

/** Full-width card for the nearest same-zone result: minutes, floor, and a Route button. */
@Composable
private fun HeroCard(
    poi: Poi,
    floor: String,
    hasZones: Boolean,
    lang: Lang,
    onPick: () -> Unit,
    onRoute: () -> Unit,
    record: ContentRecord? = null,
    photo: ImageBitmap? = null,
) {
    Row(
        Modifier
            .padding(horizontal = SnSpace.s4)
            .fillMaxWidth()
            .clip(RoundedCornerShape(SnRadius.md))
            .background(SnColor.routeSoft)
            .padding(SnSpace.s3),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(SnSpace.s3),
    ) {
        Row(
            Modifier.weight(1f).clickable(role = Role.Button, onClick = onPick),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(SnSpace.s3),
        ) {
            if (photo != null) {
                Thumbnail(photo, size = 48.dp)
            } else {
                StaNaviIcon(iconId = poi.stanaviIcon, category = poi.category, size = 34.dp)
            }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(poi.name.get(lang), style = SnText.headline.inLang(lang), color = SnColor.ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
                ContentLine(record, lang)
                Text(
                    listOfNotNull(poi.walkMinutes?.let { Str.walkMinutes(it).get(lang) }, floor, Str.sameSideOfGates.get(lang).takeIf { hasZones }).joinToString(" · "),
                    style = SnText.caption,
                    color = SnColor.ink3,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        SnButton(Str.route.get(lang), ButtonKind.Primary, small = true, onClick = onRoute)
    }
}

/** A sidecar hero photo as a result card's square thumbnail, in place of the category icon. */
@Composable
private fun Thumbnail(photo: ImageBitmap, size: Dp = 40.dp) {
    Image(
        bitmap = photo,
        contentDescription = null,
        contentScale = ContentScale.Crop,
        modifier = Modifier.size(size).clip(RoundedCornerShape(SnRadius.xs)).testTag("content.thumbnail"),
    )
}

/** Trailing pill on a result row: straight to the route preview, skipping the detail sheet. */
@Composable
private fun GoPill(lang: Lang, onClick: () -> Unit) {
    Box(
        Modifier
            .minimumInteractiveComponentSize()
            .clip(CircleShape)
            .background(SnColor.route)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 7.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(Str.go.get(lang), style = SnText.caption.copy(fontWeight = FontWeight.SemiBold), color = SnColor.onAccent, maxLines = 1)
    }
}

@Composable
private fun FilterChipPill(title: String, active: Boolean, onClick: () -> Unit) {
    Box(
        Modifier
            .clip(CircleShape)
            .background(if (active) SnColor.brand else SnColor.fill)
            .clickable(role = Role.Button, onClick = onClick)
            .semantics { selected = active }
            .padding(horizontal = 12.dp, vertical = 7.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(title, style = SnText.caption, color = if (active) SnColor.onAccent else SnColor.ink, maxLines = 1)
    }
}

@Composable
fun DetailContent(
    poi: Poi,
    floorName: String,
    lang: Lang,
    onClose: () -> Unit,
    onDirections: () -> Unit,
    onStartHere: () -> Unit,
    savedSpot: MySpot? = null,
    onToggleSave: () -> Unit = {},
    onRenameSpot: (String, String) -> Unit = { _, _ -> },
    content: ContentRecord? = null,
    hero: ImageBitmap? = null,
) {
    var renaming by remember(poi.poiId, savedSpot?.id) { mutableStateOf(false) }
    val isSaved = savedSpot != null
    val displayTitle = savedSpot?.name?.let { L10n(ja = it, en = it, zhHant = it, zhHans = it, ko = it) } ?: poi.name
    SheetContent(SnSpace.s3) {
        BilingualTitle(displayTitle, lang, Str.close.get(lang), onClose)
        if (savedSpot != null && savedSpot.name != poi.name.get(lang)) {
            Text(
                poi.name.get(lang),
                style = SnText.caption,
                color = SnColor.ink3,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.padding(horizontal = SnSpace.s4),
            )
        }
        Row(
            Modifier.padding(horizontal = SnSpace.s4),
            horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            StaNaviIcon(iconId = poi.stanaviIcon, category = poi.category, size = 22.dp)
            Tag(floorName, bg = SnColor.ink, fg = SnColor.onAccent)
            Tag(categoryLabel(poi.category).get(lang))
            if (poi.stepFreeReachable) Tag("♿ " + Str.stepFreeAccess.get(lang), bg = SnColor.stepfreeSoft, fg = SnColor.stepfreeInk, modifier = Modifier.weight(1f, fill = false))
        }
        Row(Modifier.padding(horizontal = SnSpace.s4).height(IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
            SnButton(Str.goHere.get(lang), ButtonKind.Primary, Modifier.weight(1f).fillMaxHeight(), onClick = onDirections)
            SnButton(Str.startHere.get(lang), ButtonKind.Soft, Modifier.weight(1f).fillMaxHeight(), onClick = onStartHere)
            SnIconButton(
                icon = if (isSaved) SnIcons.starFilled else SnIcons.star,
                label = (if (isSaved) MySpotStrings.saved else MySpotStrings.save).get(lang),
                tint = if (isSaved) SnColor.star else SnColor.ink2,
                modifier = Modifier
                    .clip(RoundedCornerShape(SnRadius.md))
                    .background(if (isSaved) SnColor.starSoft else SnColor.fill)
                    .testTag("detail.saveSpot"),
                onClick = onToggleSave,
            )
        }
        LockerBaysContent.block(poi)?.let { LockerBaysSection(it, lang) }
        if (savedSpot != null) {
            Row(Modifier.padding(horizontal = SnSpace.s4), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
                SnButton(
                    MySpotStrings.rename.get(lang),
                    ButtonKind.Soft,
                    small = true,
                    onClick = { renaming = true },
                )
            }
        }
        content?.let { PlaceContentSections(it, hero, displayTitle.get(lang), lang) }
    }
    if (renaming && savedSpot != null) {
        RenameSpotDialog(
            initialName = savedSpot.name,
            lang = lang,
            onDismiss = { renaming = false },
            onConfirm = { next ->
                onRenameSpot(savedSpot.id, next)
                renaming = false
            },
        )
    }
}

/** Bays by size from the package. In debug builds each row also carries simulated availability, badged as demo data. */
@Composable
private fun LockerBaysSection(block: LockerBaysBlock, lang: Lang) {
    Column(
        Modifier.padding(horizontal = SnSpace.s4).fillMaxWidth().testTag("detail.lockerBays"),
        verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(LockerBaysContent.title.get(lang), style = SnText.headline, color = SnColor.ink, modifier = Modifier.weight(1f).semantics { heading() })
            Text(LockerBaysContent.totalBays(block.total, lang), style = SnText.caption, color = SnColor.ink3, maxLines = 1)
        }
        Column(Modifier.clip(RoundedCornerShape(SnRadius.md)).background(SnColor.surfaceSunken)) {
            block.rows.forEachIndexed { i, row ->
                if (i > 0) HorizontalDivider(color = SnColor.hairline)
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = SnSpace.s3, vertical = SnSpace.s2).testTag("detail.lockerBays.${row.size.code}"),
                    horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Tag(row.size.code, bg = SnColor.ink, fg = SnColor.onAccent)
                    Text(row.size.label.get(lang), style = SnText.callout, color = SnColor.ink, modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    if (BuildConfig.DEBUG) {
                        row.demoAvailability?.let { DemoAvailabilityTag(it, lang) }
                    }
                    Text(LockerBaysContent.bays(row.bays, lang), style = SnText.sign, color = SnColor.ink)
                }
            }
        }
    }
}

/** Simulated availability: never without its "Demo data" badge. */
@Composable
private fun DemoAvailabilityTag(availability: DemoAvailability, lang: Lang) {
    val (bg, fg) = when (availability) {
        DemoAvailability.Available -> SnColor.stepfreeSoft to SnColor.stepfreeInk
        DemoAvailability.Few -> SnColor.warnSoft to SnColor.warn
        DemoAvailability.Full -> SnColor.dangerSoft to SnColor.dangerInk
    }
    Row(horizontalArrangement = Arrangement.spacedBy(SnSpace.s1), verticalAlignment = Alignment.CenterVertically) {
        Tag(LockerBaysContent.demoData.get(lang), bg = SnColor.warnSoft, fg = SnColor.warn, modifier = Modifier.testTag("detail.lockerBays.demoData"))
        Tag(availability.label.get(lang), bg = bg, fg = fg)
    }
}

/** 指定した場所: a spot tapped on the floor, with the two ways a route can use it and Save to My Spots. */
@Composable
fun DesignatedContent(
    floorName: String?,
    lang: Lang,
    onClose: () -> Unit,
    onDirections: () -> Unit,
    onStartHere: () -> Unit,
    savedSpot: MySpot? = null,
    onToggleSave: () -> Unit = {},
    onRenameSpot: (String, String) -> Unit = { _, _ -> },
) {
    var renaming by remember(savedSpot?.id) { mutableStateOf(false) }
    val isSaved = savedSpot != null
    val title = savedSpot?.name?.let { L10n(ja = it, en = it, zhHant = it, zhHans = it, ko = it) } ?: Str.selectedPoint
    SheetContent(SnSpace.s3) {
        BilingualTitle(title, lang, Str.close.get(lang), onClose)
        Row(Modifier.padding(horizontal = SnSpace.s4), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2), verticalAlignment = Alignment.CenterVertically) {
            floorName?.let { Tag(it, bg = SnColor.ink, fg = SnColor.onAccent) }
            Text(Str.selectedPointHint.get(lang), style = SnText.caption, color = SnColor.ink3, maxLines = 2, overflow = TextOverflow.Ellipsis)
        }
        Row(Modifier.padding(horizontal = SnSpace.s4).height(IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
            SnButton(Str.directionsHere.get(lang), ButtonKind.Primary, Modifier.weight(1f).fillMaxHeight(), onClick = onDirections)
            SnButton(Str.startHere.get(lang), ButtonKind.Soft, Modifier.weight(1f).fillMaxHeight(), onClick = onStartHere)
            SnIconButton(
                icon = if (isSaved) SnIcons.starFilled else SnIcons.star,
                label = (if (isSaved) MySpotStrings.saved else MySpotStrings.save).get(lang),
                tint = if (isSaved) SnColor.star else SnColor.ink2,
                modifier = Modifier
                    .clip(RoundedCornerShape(SnRadius.md))
                    .background(if (isSaved) SnColor.starSoft else SnColor.fill)
                    .testTag("designated.saveSpot"),
                onClick = onToggleSave,
            )
        }
        if (savedSpot != null) {
            Row(Modifier.padding(horizontal = SnSpace.s4), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
                SnButton(
                    MySpotStrings.rename.get(lang),
                    ButtonKind.Soft,
                    small = true,
                    onClick = { renaming = true },
                )
            }
        }
    }
    if (renaming && savedSpot != null) {
        RenameSpotDialog(
            initialName = savedSpot.name,
            lang = lang,
            onDismiss = { renaming = false },
            onConfirm = { next ->
                onRenameSpot(savedSpot.id, next)
                renaming = false
            },
        )
    }
}

/** Device-local My Spots list for the active station: open, route to/from, rename (<= 40 chars), or remove. */
@Composable
fun MySpotsContent(
    spots: List<ResolvedMySpot>,
    lang: Lang,
    onOpen: (String) -> Unit,
    onRouteTo: (String) -> Unit,
    onStartFrom: (String) -> Unit,
    onRename: (String, String) -> Unit,
    onRemove: (String) -> Unit,
    onClose: () -> Unit,
) {
    var editingSpot by remember { mutableStateOf<MySpot?>(null) }
    SheetContent(SnSpace.s3) {
        Row(
            Modifier.padding(horizontal = SnSpace.s4),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
        ) {
            SnIcon(SnIcons.starFilled, SnColor.star, size = 24.sp)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    MySpotStrings.mySpots.get(lang),
                    style = SnText.title,
                    color = SnColor.ink,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.semantics { heading() },
                )
                Text(Str.resultCount(spots.size, lang), style = SnText.caption, color = SnColor.ink3)
            }
            CloseButton(Str.close.get(lang), onClose)
        }

        if (spots.isEmpty()) {
            Column(
                Modifier.fillMaxWidth().padding(horizontal = SnSpace.s4, vertical = SnSpace.s4),
                verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
            ) {
                Text(MySpotStrings.mySpotsEmpty.get(lang), style = SnText.body, color = SnColor.ink3)
            }
        } else {
            Column(Modifier.fillMaxWidth()) {
                spots.forEachIndexed { index, resolved ->
                    val spot = resolved.spot
                    Column(
                        Modifier
                            .fillMaxWidth()
                            .padding(horizontal = SnSpace.s4, vertical = SnSpace.s2),
                        verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
                    ) {
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .clickable(role = Role.Button) { onOpen(spot.id) }
                                .minimumInteractiveComponentSize(),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(SnSpace.s3),
                        ) {
                            Box(
                                Modifier
                                    .size(34.dp)
                                    .clip(CircleShape)
                                    .background(SnColor.starSoft),
                                contentAlignment = Alignment.Center,
                            ) {
                                SnIcon(SnIcons.starFilled, SnColor.star, size = 18.sp)
                            }
                            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                Text(
                                    spot.name,
                                    style = SnText.body.copy(fontWeight = FontWeight.Medium),
                                    color = SnColor.ink,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                val subtitle = resolved.poi?.name?.get(lang)?.takeIf { it != spot.name }
                                    ?: if (resolved.poi == null) MySpotStrings.mapPoint.get(lang) else null
                                subtitle?.let {
                                    Text(it, style = SnText.caption, color = SnColor.ink3, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                }
                            }
                            resolved.floorShortName?.let { Tag(it, bg = SnColor.ink, fg = SnColor.onAccent) }
                        }
                        Row(
                            Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            SnButton(Str.route.get(lang), ButtonKind.Primary, small = true, onClick = { onRouteTo(spot.id) })
                            SnButton(Str.startHere.get(lang), ButtonKind.Soft, small = true, onClick = { onStartFrom(spot.id) })
                            Spacer(Modifier.weight(1f))
                            SnIconButton(
                                icon = SnIcons.pencil,
                                label = MySpotStrings.rename.get(lang),
                                tint = SnColor.ink2,
                                modifier = Modifier.clip(CircleShape).background(SnColor.fill),
                                onClick = { editingSpot = spot },
                            )
                            SnIconButton(
                                icon = SnIcons.trash,
                                label = MySpotStrings.remove.get(lang),
                                tint = SnColor.danger,
                                modifier = Modifier.clip(CircleShape).background(SnColor.dangerSoft),
                                onClick = { onRemove(spot.id) },
                            )
                        }
                    }
                    if (index + 1 < spots.size) {
                        HorizontalDivider(Modifier.padding(start = SnSpace.s4), thickness = 0.5.dp, color = SnColor.hairline)
                    }
                }
            }
        }
    }
    editingSpot?.let { target ->
        RenameSpotDialog(
            initialName = target.name,
            lang = lang,
            onDismiss = { editingSpot = null },
            onConfirm = { next ->
                onRename(target.id, next)
                editingSpot = null
            },
        )
    }
}

@Composable
private fun RenameSpotDialog(
    initialName: String,
    lang: Lang,
    onDismiss: () -> Unit,
    onConfirm: (String) -> Unit,
) {
    var draft by remember(initialName) { mutableStateOf(sanitizeSpotName(initialName)) }
    val cpCount = draft.codePointCount(0, draft.length)
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(MySpotStrings.rename.get(lang), style = SnText.headline, color = SnColor.ink) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(SnSpace.s1)) {
                OutlinedTextField(
                    value = draft,
                    onValueChange = { raw ->
                        var count = 0
                        var offset = 0
                        while (offset < raw.length && count < MAX_SPOT_NAME_LEN) {
                            val cp = raw.codePointAt(offset)
                            offset += Character.charCount(cp)
                            count++
                        }
                        draft = raw.substring(0, offset)
                    },
                    singleLine = true,
                    placeholder = { Text(MySpotStrings.renamePlaceholder.get(lang), style = SnText.body, color = SnColor.ink3) },
                    modifier = Modifier.fillMaxWidth(),
                )
                Text("$cpCount / $MAX_SPOT_NAME_LEN", style = SnText.caption, color = SnColor.ink3)
            }
        },
        confirmButton = {
            TextButton(
                enabled = draft.trim().isNotEmpty(),
                onClick = { onConfirm(draft) },
            ) {
                Text(Str.done.get(lang), color = SnColor.brand)
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(Str.cancel.get(lang), color = SnColor.ink2)
            }
        },
    )
}

private val profileSummaryAutoSize = TextAutoSize.StepBased(minFontSize = 10.sp, maxFontSize = SnText.sign.fontSize, stepSize = 0.5.sp)

@Composable
fun PreviewContent(
    phase: Phase.Preview,
    floorNames: (String?) -> String,
    lang: Lang,
    onClose: () -> Unit,
    onEditEndpoint: (RouteEndpointSlot) -> Unit,
    onSwap: () -> Unit,
    onProfile: (RouteProfile) -> Unit,
    onPreferIndoor: (Boolean) -> Unit,
    onStart: () -> Unit,
    onPickWhereIAm: () -> Unit = {},
    heroForPoi: @Composable (String) -> ImageBitmap? = { null },
) {
    SheetContent(SnSpace.s3) {
        Row(
            Modifier.padding(horizontal = SnSpace.s4),
            verticalAlignment = Alignment.Top,
            horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
        ) {
            Column(Modifier.weight(1f).clip(RoundedCornerShape(SnRadius.md)).background(SnColor.fill)) {
                EndpointRow(
                    dotColor = SnColor.route,
                    prefix = Str.from.get(lang),
                    value = phase.origin.label(lang, floorNames),
                    primary = false,
                    onClick = { onEditEndpoint(RouteEndpointSlot.Origin) },
                )
                HorizontalDivider(Modifier.padding(start = SnSpace.s4 + SnSpace.s2), thickness = 0.5.dp, color = SnColor.hairline)
                EndpointRow(
                    dotColor = SnColor.brand,
                    prefix = Str.to.get(lang),
                    value = phase.destination.label(lang, floorNames),
                    primary = true,
                    onClick = { onEditEndpoint(RouteEndpointSlot.Destination) },
                )
            }
            Column(verticalArrangement = Arrangement.spacedBy(SnSpace.s2), horizontalAlignment = Alignment.CenterHorizontally) {
                CloseButton(Str.close.get(lang), onClose)
                SnIconButton(
                    SnIcons.swap,
                    Str.swapEndpoints.get(lang),
                    Modifier.clip(CircleShape).background(SnColor.fill),
                    onSwap,
                )
            }
        }
        Segmented(
            options = RouteProfile.entries,
            selected = phase.profile,
            onSelect = onProfile,
            modifier = Modifier.padding(horizontal = SnSpace.s4).fillMaxWidth().semantics { contentDescription = Str.profile.get(lang) },
        ) { profile, active ->
            val plan = if (phase.sameEndpoints) null else phase.options[profile]
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    profile.label.get(lang),
                    style = SnText.caption,
                    color = if (profile == RouteProfile.StepFree) SnColor.stepfreeInk else SnColor.ink2,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    if (plan?.isRoute == true) "${Format.minutes(plan.durationS, lang)} · ${Format.metres(plan.distanceM)}" else "—",
                    style = SnText.sign,
                    color = if (active) SnColor.ink else SnColor.ink2,
                    maxLines = 1,
                    autoSize = profileSummaryAutoSize,
                )
            }
        }
        Row(
            Modifier
                .padding(horizontal = SnSpace.s4)
                .fillMaxWidth()
                .clip(RoundedCornerShape(SnRadius.md))
                .background(SnColor.fill)
                .toggleable(phase.preferIndoor, role = Role.Switch, onValueChange = onPreferIndoor)
                .minimumInteractiveComponentSize()
                .padding(horizontal = SnSpace.s3, vertical = SnSpace.s2),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
        ) {
            Text(Str.preferIndoor.get(lang), style = SnText.callout, color = SnColor.ink, modifier = Modifier.weight(1f))
            SnSwitch(phase.preferIndoor)
        }
        val selected = phase.selected
        when {
            phase.needsOrigin -> {
                val slot = if (phase.origin is RouteEndpoint.CurrentLocation) RouteEndpointSlot.Origin else RouteEndpointSlot.Destination
                OriginNeededNotice(
                    slot = slot,
                    lang = lang,
                    onPickWhereIAm = onPickWhereIAm,
                    onChooseEndpoint = { onEditEndpoint(slot) },
                )
            }
            phase.sameEndpoints -> SameEndpointsNotice(lang)
            selected == null -> NoRouteFoundNotice(lang)
            !selected.isRoute -> RefusalNotice(selected, phase.profile, lang)
            else -> {
                Text(
                    Format.routeSummary(selected, floorNames, lang),
                    style = SnText.sign,
                    color = SnColor.ink,
                    modifier = Modifier.padding(horizontal = SnSpace.s4),
                )
                if (selected.stepFree) {
                    Tag("♿ " + Str.noStairs.get(lang), bg = SnColor.stepfreeSoft, fg = SnColor.stepfreeInk, modifier = Modifier.padding(horizontal = SnSpace.s4))
                }
                RouteWarningTags(selected.warnings, lang, Modifier.padding(horizontal = SnSpace.s4).testTag("preview.warnings"))
                SnButton(Str.start.get(lang), ButtonKind.Primary, Modifier.fillMaxWidth().padding(horizontal = SnSpace.s4), onClick = onStart)
                StepList(
                    plan = selected,
                    floorNames = floorNames,
                    lang = lang,
                    destinationPoiId = (phase.destination as? RouteEndpoint.Place)?.poi?.poiId,
                    heroForPoi = heroForPoi,
                )
            }
        }
    }
}

@Composable
private fun EndpointRow(dotColor: Color, prefix: String, value: String, primary: Boolean, onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .clickable(role = Role.Button, onClick = onClick)
            .defaultMinSize(minHeight = SnSpace.hit)
            .padding(horizontal = SnSpace.s3, vertical = SnSpace.s2)
            .semantics(mergeDescendants = true) { if (primary) heading() },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
    ) {
        Box(Modifier.size(8.dp).clip(CircleShape).background(dotColor))
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
            Text(prefix, style = SnText.micro, color = SnColor.ink3, maxLines = 1)
            Text(
                value,
                style = if (primary) SnText.headline else SnText.callout,
                color = SnColor.ink,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
        SnIcon(SnIcons.chevronRight, SnColor.ink3, size = 16.sp)
    }
}

/** No position fix for the end of the route that is "current location": pick where I am, or choose that end. */
@Composable
private fun OriginNeededNotice(slot: RouteEndpointSlot, lang: Lang, onPickWhereIAm: () -> Unit, onChooseEndpoint: () -> Unit) {
    val origin = slot == RouteEndpointSlot.Origin
    Column(
        Modifier
            .padding(horizontal = SnSpace.s4)
            .fillMaxWidth()
            .testTag("preview.originNeeded")
            .clip(RoundedCornerShape(SnRadius.md))
            .background(SnColor.warnSoft)
            .padding(SnSpace.s3),
        verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
    ) {
        Text(
            (if (origin) Str.originPrompt else Str.destinationPrompt).get(lang),
            style = SnText.callout.copy(fontWeight = FontWeight.SemiBold),
            color = SnColor.warn,
        )
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
            SnButton(Str.pickWhereIAm.get(lang), ButtonKind.Primary, Modifier.weight(1f), small = true, onClick = onPickWhereIAm)
            SnButton(
                (if (origin) Str.chooseStart else Str.chooseDestination).get(lang),
                ButtonKind.Soft,
                Modifier.weight(1f),
                small = true,
                onClick = onChooseEndpoint,
            )
        }
    }
}

/**
 * What a route cannot vouch for, as warning tags that wrap when they do not fit side by side.
 * TalkBack reads them as one element. Nothing when the route raises no warning.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun RouteWarningTags(warnings: RouteWarnings, lang: Lang, modifier: Modifier = Modifier) {
    val texts = warnings.texts.map { it.get(lang) }
    if (texts.isEmpty()) return
    FlowRow(
        modifier.clearAndSetSemantics { contentDescription = texts.joinToString(", ") },
        horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
        verticalArrangement = Arrangement.spacedBy(SnSpace.s1),
    ) {
        texts.forEach { Tag(it, bg = SnColor.warnSoft, fg = SnColor.warn) }
    }
}

@Composable
private fun SameEndpointsNotice(lang: Lang) {
    Column(
        Modifier
            .padding(horizontal = SnSpace.s4)
            .fillMaxWidth()
            .clip(RoundedCornerShape(SnRadius.md))
            .background(SnColor.fill)
            .padding(SnSpace.s3)
            .semantics(mergeDescendants = true) {},
        verticalArrangement = Arrangement.spacedBy(SnSpace.s1),
    ) {
        Text(Str.sameEndpointsTitle.get(lang), style = SnText.headline, color = SnColor.ink)
        Text(Str.sameEndpointsBody.get(lang), style = SnText.callout, color = SnColor.ink2)
    }
}

@Composable
private fun NoRouteFoundNotice(lang: Lang) {
    Column(
        Modifier
            .padding(horizontal = SnSpace.s4)
            .fillMaxWidth()
            .clip(RoundedCornerShape(SnRadius.md))
            .background(SnColor.fill)
            .padding(SnSpace.s3)
            .semantics(mergeDescendants = true) {},
        verticalArrangement = Arrangement.spacedBy(SnSpace.s1),
    ) {
        Text(Str.noRouteFoundTitle.get(lang), style = SnText.headline, color = SnColor.ink)
        Text(Str.noRouteFoundBody.get(lang), style = SnText.callout, color = SnColor.ink2)
    }
}

/** A refused request, said plainly — and never answered with a stepped route (ADR-05). */
@Composable
private fun RefusalNotice(plan: RoutePlan, profile: RouteProfile, lang: Lang) {
    Column(
        Modifier
            .padding(horizontal = SnSpace.s4)
            .fillMaxWidth()
            .clip(RoundedCornerShape(SnRadius.md))
            .background(SnColor.dangerSoft)
            .padding(SnSpace.s3)
            .semantics(mergeDescendants = true) {},
        verticalArrangement = Arrangement.spacedBy(SnSpace.s1),
    ) {
        if (plan.outcome == "step_free_blocked_by_outage" || profile == RouteProfile.StepFree) {
            Text(Str.noRouteTitle.get(lang), style = SnText.headline, color = SnColor.dangerInk)
            Text(Str.noRouteBody.get(lang), style = SnText.callout, color = SnColor.dangerInk)
            Text(Str.noRouteHelp.get(lang), style = SnText.caption, color = SnColor.dangerInk, modifier = Modifier.padding(top = SnSpace.s1))
        } else {
            Text(Str.noRouteGeneric.get(lang), style = SnText.callout, color = SnColor.dangerInk)
        }
    }
}

@Composable
private fun StepList(
    plan: RoutePlan,
    floorNames: (String?) -> String,
    lang: Lang,
    destinationPoiId: String? = null,
    heroForPoi: @Composable (String) -> ImageBitmap? = { null },
) {
    val steps = plan.guidance?.steps.orEmpty()
    Column(Modifier.fillMaxWidth()) {
        Text(
            Str.stepList.get(lang),
            style = SnText.micro,
            color = SnColor.ink3,
            modifier = Modifier.padding(horizontal = SnSpace.s4).padding(bottom = SnSpace.s1).semantics { heading() },
        )
        steps.forEachIndexed { i, step ->
            val thumbPoiId = step.landmarkPoiId ?: if (step.maneuver == "arrive") destinationPoiId else null
            val thumbHero = thumbPoiId?.let { heroForPoi(it) }
            Row(
                Modifier.padding(horizontal = SnSpace.s4, vertical = 6.dp).semantics(mergeDescendants = true) {},
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
            ) {
                Text(floorNames(step.levelId), style = SnText.micro, color = SnColor.ink2, modifier = Modifier.widthIn(min = 34.dp))
                Text(step.instruction.get(lang), style = SnText.callout, color = SnColor.ink, modifier = Modifier.weight(1f))
                if (thumbHero != null) {
                    Image(
                        bitmap = thumbHero,
                        contentDescription = null,
                        contentScale = ContentScale.Crop,
                        modifier = Modifier
                            .size(40.dp)
                            .clip(RoundedCornerShape(SnRadius.sm))
                            .testTag("step.sidecar.thumb.$i"),
                    )
                }
                if (i > 0 && step.distanceM >= 1) Text(Format.metres(step.distanceM), style = SnText.caption, color = SnColor.ink3)
            }
        }
    }
}

/**
 * Compact 132 dp collapsed active nav HUD driven by Rust `NavState.hud`:
 * Row 1: Remaining time + distance + arrival clock
 * Row 2: Floor-leg trip strip (`hud.strip` / `hud.stripAt`)
 * Row 3: 3 compact bottom controls (`Overview`, `Options`, `End`) so 360 dp phones never wrap.
 * Expanding the sheet or tapping Options reveals mid-trip preferences, reroute/step controls, and step list.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun NavHud(
    phase: Phase.Navigating,
    nowMs: Long,
    lang: Lang,
    onOverview: (Boolean) -> Unit,
    onEnd: () -> Unit,
    floorNames: (String?) -> String = { "—" },
    onToggleOptions: () -> Unit = {},
    onSelectProfile: (RouteProfile) -> Unit = {},
    onPreferIndoor: (Boolean) -> Unit = {},
    onTogglePlaying: () -> Unit = {},
    onStepPrev: () -> Unit = {},
    onStepNext: () -> Unit = {},
    onConfirmFloor: (String) -> Unit = {},
    onAcceptReroute: () -> Unit = {},
    onDismissReroute: () -> Unit = {},
    onConfirmArrival: () -> Unit = {},
    onFixPosition: () -> Unit = {},
    onBlockConnector: () -> Unit = {},
    onPeekFloor: (Int, String) -> Unit = { _, _ -> },
    voicePref: VoicePreference = VoicePreference.AUTO,
    hapticsEnabled: Boolean = true,
    prepareHaptics: Boolean = false,
    isHeadphones: Boolean = false,
    onVoicePref: (VoicePreference) -> Unit = {},
    onHapticsEnabled: (Boolean) -> Unit = {},
    onPrepareHaptics: (Boolean) -> Unit = {},
    suggestedLevelId: String? = null,
    onConfirmArrivedFloor: (String) -> Unit = {},
    positionStatus: PositionStatus = PositionStatus.Locked,
    zoneAmbiguous: Boolean = false,
    onZonePrompt: () -> Unit = {},
    savedSpot: MySpot? = null,
    destinationContent: ContentRecord? = null,
    destinationHero: ImageBitmap? = null,
    heroForPoi: @Composable (String) -> ImageBitmap? = { null },
    onToggleSaveDestination: (() -> Unit)? = null,
    onViewDetails: (() -> Unit)? = null,
    showDemoControls: Boolean = false,
    liveSensorsEnabled: Boolean = false,
    onScrub: (Double) -> Unit = {},
    onCompactHeightPx: (Float) -> Unit = {},
    layout: NavLayout = NavLayout.Stacked,
    pipSuppressed: Boolean = false,
    sheetExpanded: Boolean = true,
    resolvedTransition: ResolvedTransitionMetadata? = null,
) {
    val navState = phase.nav
    val hud = navState?.hud
    val banner = navState?.banner
    val transition = navState?.transition
    val effectiveTransition = resolvedTransition ?: transition?.let {
        resolveTransitionMetadata(it, station = null, connectorViews = ConnectorViewsIndex.EMPTY)
    }
    val total = phase.walk.totalM.coerceAtLeast(0.1)
    val progressM = navState?.progressM ?: phase.walk.progressM
    val remainingM = hud?.remainingM ?: phase.progress?.remainingM ?: (total - progressM)
    val remainingS = hud?.remainingS ?: phase.progress?.remainingS ?: (remainingM / 1.3)
    val arrived = phase.arrived
    val fraction = when {
        arrived -> 1f
        hud != null -> hud.stripAt.coerceIn(0f, 1f)
        else -> (progressM / total).toFloat().coerceIn(0f, 1f)
    }
    val strip = hud?.strip.orEmpty()
    val hasConnectorAhead = transition?.assetId != null ||
        phase.plan.guidance?.steps?.drop(navState?.stepIndex ?: 0)?.any { !it.assetId.isNullOrBlank() } == true
    val arrivedFloorTarget: Pair<String, String>? = if (arrived) {
        null
    } else if (!suggestedLevelId.isNullOrBlank()) {
        suggestedLevelId to floorNames(suggestedLevelId)
    } else {
        transition?.to?.takeIf { it.levelId.isNotBlank() }?.let { to ->
            to.levelId to to.shortName.ifBlank { floorNames(to.levelId) }
        }
    }
    val showProgressBar = liveSensorsEnabled || showDemoControls
    val hasStrip = showProgressBar || strip.isNotEmpty()
    val compactStripInHeader = when (layout) {
        NavLayout.Stacked -> hasStrip
        NavLayout.Flat -> hasStrip && !zoneAmbiguous
        NavLayout.Tight -> false
    }
    val anchorJa = banner?.anchorJa?.takeIf { lang != Lang.Ja && it.isNotBlank() && it != banner.primary.text }
    val showExpandedDetails = !arrived && (
        (layout == NavLayout.Tight && (anchorJa != null || banner?.lookahead != null || effectiveTransition != null)) ||
            (layout == NavLayout.Flat && effectiveTransition != null && (pipSuppressed || effectiveTransition.stops.isNotEmpty() || effectiveTransition.exitDoorSide != null)) ||
            (layout == NavLayout.Stacked && effectiveTransition != null && pipSuppressed)
        )

    val scrollState = rememberScrollState()
    var optionsTopPx by remember { mutableIntStateOf(-1) }
    var scrolledForOptions by remember { mutableStateOf(false) }
    LaunchedEffect(sheetExpanded) {
        if (!sheetExpanded && scrollState.value > 0) {
            scrollState.animateScrollTo(0)
        }
    }
    LaunchedEffect(phase.optionsOpen, optionsTopPx, arrived) {
        if (!phase.optionsOpen || arrived) {
            scrolledForOptions = false
        } else if (optionsTopPx >= 0 && !scrolledForOptions) {
            scrollState.animateScrollTo(optionsTopPx)
            scrolledForOptions = true
        }
    }

    Column(
        Modifier
            .fillMaxSize()
            .windowInsetsPadding(WindowInsets.displayCutout.only(WindowInsetsSides.Horizontal))
            .verticalScroll(scrollState)
            .padding(bottom = SnSpace.s4)
            .testTag("nav.hud"),
        verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
    ) {
        if (arrived) {
            ArrivalCard(
                destination = phase.destination,
                arrival = navState?.arrival,
                floorNames = floorNames,
                lang = lang,
                savedSpot = savedSpot,
                content = destinationContent,
                hero = destinationHero,
                onToggleSave = onToggleSaveDestination,
                onViewDetails = onViewDetails,
                onDone = onEnd,
                modifier = Modifier.padding(top = SnSpace.s3, start = SnSpace.s4, end = SnSpace.s4),
            )
        } else {
            Column(
                Modifier
                    .fillMaxWidth()
                    .onSizeChanged { onCompactHeightPx(it.height.toFloat()) }
                    .padding(top = SnSpace.s3, bottom = SnSpace.s2),
                verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
            ) {
                if (layout == NavLayout.Stacked) {
                    Row(
                        Modifier.padding(horizontal = SnSpace.s4),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Text(
                            Format.remaining(remainingS, lang),
                            style = SnText.display,
                            color = SnColor.ink,
                            maxLines = 1,
                            modifier = Modifier.alignByBaseline().testTag("nav.hud.remaining"),
                        )
                        Text(
                            "${Format.metres(remainingM)} · ${Format.arrival(nowMs, remainingS, lang)}",
                            style = SnText.sign.copy(fontWeight = FontWeight.Medium),
                            color = SnColor.ink2,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.alignByBaseline(),
                        )
                        if (positionStatus == PositionStatus.Ambiguous) {
                            Tag(
                                (if (zoneAmbiguous) Str.positionAmbiguous else Str.positionApproximate).get(lang),
                                bg = SnColor.warnSoft,
                                fg = SnColor.warn,
                                modifier = Modifier.testTag("nav.hud.positionAmbiguous"),
                            )
                        }
                    }
                    if (zoneAmbiguous) {
                        SnButton(
                            Str.zoneAmbiguousPrompt.get(lang),
                            ButtonKind.Tinted,
                            Modifier.fillMaxWidth().padding(horizontal = SnSpace.s4).testTag("nav.hud.zoneAmbiguous"),
                            small = true,
                            onClick = onZonePrompt,
                        )
                    }
                    RouteWarningTags(phase.warnings, lang, Modifier.padding(horizontal = SnSpace.s4).testTag("nav.hud.warnings"))
                } else {
                    val warningTexts = phase.warnings.texts.map { it.get(lang) }
                    FlowRow(
                        Modifier.fillMaxWidth().padding(horizontal = SnSpace.s4),
                        horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
                        verticalArrangement = Arrangement.spacedBy(SnSpace.s1),
                    ) {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                            modifier = Modifier.align(Alignment.CenterVertically),
                        ) {
                            Text(
                                Format.remaining(remainingS, lang),
                                style = SnText.display,
                                color = SnColor.ink,
                                maxLines = 1,
                                modifier = Modifier.alignByBaseline().testTag("nav.hud.remaining"),
                            )
                            Text(
                                "${Format.metres(remainingM)} · ${Format.arrival(nowMs, remainingS, lang)}",
                                style = SnText.sign.copy(fontWeight = FontWeight.Medium),
                                color = SnColor.ink2,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.alignByBaseline(),
                            )
                        }
                        if (positionStatus == PositionStatus.Ambiguous) {
                            Tag(
                                (if (zoneAmbiguous) Str.positionAmbiguous else Str.positionApproximate).get(lang),
                                bg = SnColor.warnSoft,
                                fg = SnColor.warn,
                                modifier = Modifier.align(Alignment.CenterVertically).testTag("nav.hud.positionAmbiguous"),
                            )
                        }
                        warningTexts.forEachIndexed { idx, text ->
                            Tag(
                                text,
                                bg = SnColor.warnSoft,
                                fg = SnColor.warn,
                                modifier = Modifier
                                    .align(Alignment.CenterVertically)
                                    .then(if (idx == 0) Modifier.testTag("nav.hud.warnings") else Modifier.testTag("nav.hud.warnings.$idx")),
                            )
                        }
                    }
                    if (layout == NavLayout.Flat && zoneAmbiguous) {
                        SnButton(
                            Str.zoneAmbiguousPrompt.get(lang),
                            ButtonKind.Tinted,
                            Modifier.fillMaxWidth().padding(horizontal = SnSpace.s4).testTag("nav.hud.zoneAmbiguous"),
                            small = true,
                            onClick = onZonePrompt,
                        )
                    }
                }

                if (compactStripInHeader) {
                    NavTripStrip(
                        segments = strip,
                        fraction = fraction,
                        arrived = false,
                        lang = lang,
                        onPeekFloor = onPeekFloor,
                        showProgressBar = showProgressBar,
                        modifier = Modifier.padding(horizontal = SnSpace.s4),
                    )
                }

                if (showDemoControls && layout == NavLayout.Stacked) {
                    NavDemoControlsCard(
                        progressM = progressM,
                        total = total,
                        playing = phase.walk.playing,
                        lang = lang,
                        onScrub = onScrub,
                        onStepPrev = onStepPrev,
                        onTogglePlaying = onTogglePlaying,
                        onStepNext = onStepNext,
                        modifier = Modifier.padding(horizontal = SnSpace.s4),
                    )
                }

                Row(
                    Modifier
                        .padding(horizontal = SnSpace.s4)
                        .fillMaxWidth()
                        .height(IntrinsicSize.Min),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    val following = phase.following
                    Row(
                        Modifier.weight(1f).fillMaxHeight(),
                        horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
                    ) {
                        SnButton(
                            (if (following) Str.overview else Str.headingUp).get(lang),
                            if (following) ButtonKind.Soft else ButtonKind.Tinted,
                            Modifier.weight(1.25f).fillMaxHeight().testTag("nav.hud.overview"),
                            small = true,
                            icon = if (following) SnIcons.map else SnIcons.headingUp,
                            maxLines = 1,
                        ) { onOverview(!following) }
                        SnButton(
                            Str.options.get(lang),
                            if (phase.optionsOpen) ButtonKind.Tinted else ButtonKind.Soft,
                            Modifier.weight(1f).fillMaxHeight().testTag("nav.hud.options"),
                            small = true,
                            icon = SnIcons.sliders,
                            maxLines = 1,
                            onClick = onToggleOptions,
                        )
                    }
                    // 16 dp visual isolation + hairline divider so walking thumb taps never accidentally hit End.
                    Spacer(Modifier.width(8.dp))
                    Box(
                        Modifier
                            .width(1.dp)
                            .fillMaxHeight()
                            .padding(vertical = 4.dp)
                            .background(SnColor.hairline),
                    )
                    Spacer(Modifier.width(7.dp))
                    SnButton(
                        Str.end.get(lang),
                        ButtonKind.Danger,
                        Modifier.widthIn(min = 68.dp).fillMaxHeight().testTag("nav.hud.end"),
                        small = true,
                        maxLines = 1,
                        onClick = onEnd,
                    )
                }
            }

            if (layout == NavLayout.Tight && zoneAmbiguous) {
                SnButton(
                    Str.zoneAmbiguousPrompt.get(lang),
                    ButtonKind.Tinted,
                    Modifier.fillMaxWidth().padding(horizontal = SnSpace.s4).testTag("nav.hud.zoneAmbiguous"),
                    small = true,
                    onClick = onZonePrompt,
                )
            }

            if (hasStrip && !compactStripInHeader) {
                NavTripStrip(
                    segments = strip,
                    fraction = fraction,
                    arrived = false,
                    lang = lang,
                    onPeekFloor = onPeekFloor,
                    showProgressBar = showProgressBar,
                    modifier = Modifier.padding(horizontal = SnSpace.s4),
                )
            }

            if (showExpandedDetails) {
                NavExpandedDetailsCard(
                    anchorJa = if (layout == NavLayout.Tight) anchorJa else null,
                    lookahead = if (layout == NavLayout.Tight) banner?.lookahead else null,
                    resolvedTransition = effectiveTransition,
                    lang = lang,
                    modifier = Modifier.padding(horizontal = SnSpace.s4),
                )
            }

            if (showDemoControls && layout != NavLayout.Stacked) {
                NavDemoControlsCard(
                    progressM = progressM,
                    total = total,
                    playing = phase.walk.playing,
                    lang = lang,
                    onScrub = onScrub,
                    onStepPrev = onStepPrev,
                    onTogglePlaying = onTogglePlaying,
                    onStepNext = onStepNext,
                    modifier = Modifier.padding(horizontal = SnSpace.s4),
                )
            }
        }

        if (arrivedFloorTarget != null) {
            val (targetLevelId, targetShortName) = arrivedFloorTarget
            SnButton(
                Str.arrivedOnFloor(targetShortName).get(lang),
                ButtonKind.Tinted,
                Modifier.fillMaxWidth().padding(horizontal = SnSpace.s4).testTag("nav.hud.arrivedOnFloor"),
                small = true,
            ) { onConfirmArrivedFloor(targetLevelId) }
        }

        navState?.prompt?.let { prompt ->
            NavPromptCard(
                prompt = prompt,
                lang = lang,
                blocked = navState.phase.isBlocked,
                onEnd = onEnd,
                onAcceptReroute = onAcceptReroute,
                onDismissReroute = onDismissReroute,
                onConfirmFloor = onConfirmFloor,
                onTakeStairsAlt = { onSelectProfile(RouteProfile.Fastest) },
                onFixPosition = onFixPosition,
                onConfirmArrival = onConfirmArrival,
                modifier = Modifier.padding(horizontal = SnSpace.s4),
            )
        }

        if (phase.optionsOpen && !arrived) {
            NavOptionsPanel(
                profile = phase.profile,
                preferIndoor = phase.preferIndoor,
                playing = phase.walk.playing,
                hasConnectorAhead = hasConnectorAhead,
                voicePref = voicePref,
                hapticsEnabled = hapticsEnabled,
                prepareHaptics = prepareHaptics,
                isHeadphones = isHeadphones,
                lang = lang,
                onSelectProfile = onSelectProfile,
                onPreferIndoor = onPreferIndoor,
                onTogglePlaying = onTogglePlaying,
                onStepPrev = onStepPrev,
                onStepNext = onStepNext,
                onBlockConnector = onBlockConnector,
                onFixPosition = onFixPosition,
                onVoicePref = onVoicePref,
                onHapticsEnabled = onHapticsEnabled,
                onPrepareHaptics = onPrepareHaptics,
                showDemoControls = showDemoControls,
                modifier = Modifier
                    .padding(horizontal = SnSpace.s4)
                    .onGloballyPositioned { coords -> optionsTopPx = coords.positionInParent().y.roundToInt() },
            )
        }

        if (phase.plan.guidance != null) {
            HorizontalDivider(Modifier.padding(top = SnSpace.s1), thickness = 0.5.dp, color = SnColor.hairline)
            StepList(
                plan = phase.plan,
                floorNames = floorNames,
                lang = lang,
                destinationPoiId = (phase.destination as? RouteEndpoint.Place)?.poi?.poiId,
                heroForPoi = heroForPoi,
            )
        }
    }
}

@Composable
private fun NavDemoControlsCard(
    progressM: Double,
    total: Double,
    playing: Boolean,
    lang: Lang,
    onScrub: (Double) -> Unit,
    onStepPrev: () -> Unit,
    onTogglePlaying: () -> Unit,
    onStepNext: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier
            .fillMaxWidth()
            .testTag("nav.demo.controls")
            .clip(RoundedCornerShape(SnRadius.md))
            .background(SnColor.surfaceSunken)
            .padding(horizontal = SnSpace.s2, vertical = SnSpace.s1),
        verticalArrangement = Arrangement.spacedBy(SnSpace.s1),
    ) {
        Slider(
            value = progressM.toFloat().coerceIn(0f, total.toFloat()),
            onValueChange = { onScrub(it.toDouble()) },
            valueRange = 0f..total.toFloat(),
            colors = SliderDefaults.colors(
                thumbColor = SnColor.surface,
                activeTrackColor = SnColor.route,
                inactiveTrackColor = SnColor.fillPress,
            ),
            modifier = Modifier
                .fillMaxWidth()
                .testTag("nav.demo.scrubber")
                .semantics { contentDescription = Str.routeProgress.get(lang) },
        )
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(SnSpace.s1)) {
            SnButton(Str.prevStep.get(lang), ButtonKind.Soft, Modifier.weight(1f), small = true, icon = SnIcons.chevronLeft, onClick = onStepPrev)
            SnButton(
                (if (playing) Str.pause else Str.resume).get(lang),
                if (playing) ButtonKind.Tinted else ButtonKind.Soft,
                Modifier.weight(1f),
                small = true,
                icon = if (playing) SnIcons.pause else SnIcons.play,
                onClick = onTogglePlaying,
            )
            SnButton(Str.nextStep.get(lang), ButtonKind.Soft, Modifier.weight(1f), small = true, icon = SnIcons.chevronRight, onClick = onStepNext)
        }
    }
}

/**
 * Preserves secondary banner and suppressed PiP transition details (anchorJa, lookahead, floor pair
 * / wrong-stop badge, door-side hint, and stop sequence) in the expanded scrollable sheet when
 * compact layouts omit them from the collapsed header/banner.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun NavExpandedDetailsCard(
    anchorJa: String?,
    lookahead: NavLookahead?,
    resolvedTransition: ResolvedTransitionMetadata?,
    lang: Lang,
    modifier: Modifier = Modifier,
) {
    val transition = resolvedTransition?.transition
    val floorBadge = transition?.let { transitionFloorBadgeText(it, lang) }
    val doorHint = resolvedTransition?.let { transitionDoorHintText(it, lang) }
    val stops = resolvedTransition?.stops.orEmpty()
    val passThroughStops = resolvedTransition?.passThroughStops.orEmpty()
    val directionArrow = transition?.let { if (it.direction == "down") "↓" else "↑" }
    Column(
        modifier
            .fillMaxWidth()
            .testTag("nav.hud.details")
            .clip(RoundedCornerShape(SnRadius.md))
            .background(SnColor.surfaceSunken)
            .padding(horizontal = SnSpace.s3, vertical = SnSpace.s2)
            .semantics(mergeDescendants = true) {},
        verticalArrangement = Arrangement.spacedBy(SnSpace.s1),
    ) {
        if (!anchorJa.isNullOrBlank()) {
            Text(
                anchorJa,
                style = SnText.caption,
                color = SnColor.ink2,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.testTag("nav.hud.details.anchorJa"),
            )
        }
        if (lookahead != null) {
            Row(
                modifier = Modifier.testTag("nav.hud.details.lookahead"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(SnSpace.s1),
            ) {
                SnIcon(SnIcons.navGlyph(lookahead.glyph), SnColor.ink2, size = 14.sp)
                Text(
                    lookahead.text.text,
                    style = SnText.caption,
                    color = SnColor.ink,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        if (transition != null) {
            FlowRow(
                modifier = Modifier.fillMaxWidth().testTag("nav.hud.details.transition"),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(SnSpace.s1),
            ) {
                if (floorBadge != null) {
                    val label = if (transition.stage == "wrong_stop") floorBadge else "$floorBadge ${directionArrow.orEmpty()}".trim()
                    Tag(
                        label,
                        bg = if (transition.stage == "wrong_stop") SnColor.warnSoft else SnColor.routeSoft,
                        fg = if (transition.stage == "wrong_stop") SnColor.warn else SnColor.route,
                    )
                }
                if (doorHint != null) {
                    Tag(
                        doorHint,
                        bg = SnColor.fill,
                        fg = SnColor.ink,
                        modifier = Modifier.testTag("nav.hud.details.door"),
                    )
                }
            }
            if (stops.isNotEmpty()) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth().testTag("nav.hud.details.stops"),
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    for (stop in stops) {
                        val isTarget = stop.levelId == transition.to.levelId || stop.shortName == transition.to.shortName
                        val isObserved = transition.observedStop?.let { stop.levelId == it.levelId || stop.shortName == it.shortName } == true
                        val shape = RoundedCornerShape(SnRadius.xs)
                        val bg = when {
                            isTarget -> SnColor.route
                            isObserved -> SnColor.danger
                            stop.isStop -> SnColor.fill
                            else -> Color.Transparent
                        }
                        val fg = when {
                            isTarget || isObserved -> SnColor.onAccent
                            stop.isStop -> SnColor.ink2
                            else -> SnColor.ink3
                        }
                        val tag = if (stop.isStop) "nav.hud.details.stop.${stop.shortName}" else "nav.hud.details.passThrough.${stop.shortName}"
                        Text(
                            stop.shortName,
                            style = SnText.micro,
                            color = fg,
                            maxLines = 1,
                            modifier = Modifier
                                .testTag(tag)
                                .clip(shape)
                                .background(bg)
                                .then(
                                    if (!stop.isStop && !isTarget && !isObserved) {
                                        Modifier
                                            .border(1.dp, SnColor.hairline, shape)
                                            .semantics {
                                                contentDescription = TransitionStopStrings.passThroughChip(stop.shortName).get(lang)
                                            }
                                    } else {
                                        Modifier
                                    },
                                )
                                .padding(horizontal = 6.dp, vertical = 2.dp),
                        )
                    }
                }
            }
            if (passThroughStops.isNotEmpty()) {
                Text(
                    TransitionStopStrings.passesSummary(passThroughStops.joinToString(" ") { it.shortName }).get(lang),
                    style = SnText.micro,
                    color = SnColor.ink3,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.testTag("nav.hud.details.passThroughSummary"),
                )
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun ArrivalCard(
    destination: RouteEndpoint,
    arrival: NavArrival?,
    floorNames: (String?) -> String,
    lang: Lang,
    savedSpot: MySpot? = null,
    content: ContentRecord? = null,
    hero: ImageBitmap? = null,
    onToggleSave: (() -> Unit)? = null,
    onViewDetails: (() -> Unit)? = null,
    onDone: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val poi = (destination as? RouteEndpoint.Place)?.poi
    val title = savedSpot?.name ?: destination.label(lang, floorNames)
    val secondaryJa = poi?.name?.secondaryJa(lang)?.takeIf { it != title }
    val floorTag = arrival?.level?.shortName?.takeIf { it.isNotBlank() }
        ?: when (destination) {
            is RouteEndpoint.Place -> floorNames(destination.poi.levelId).takeIf { it.isNotBlank() && it != "—" }
            is RouteEndpoint.Picked -> destination.point.floorShortName?.takeIf { it.isNotBlank() }
                ?: floorNames(destination.point.levelId).takeIf { it.isNotBlank() && it != "—" }
            RouteEndpoint.CurrentLocation -> null
        }
    val sections = StoreSections.of(content)
    val showSidecar = content != null && (
        (sections.hours && !content.hours.isNullOrBlank()) ||
            sections.badges
        )
    val isSaved = savedSpot != null

    Column(
        modifier
            .fillMaxWidth()
            .testTag("nav.arrival.card"),
        verticalArrangement = Arrangement.spacedBy(SnSpace.s3),
    ) {
        // Arrival badge + floor tag
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
        ) {
            Row(
                Modifier
                    .clip(CircleShape)
                    .background(SnColor.ok.copy(alpha = 0.12f))
                    .padding(horizontal = 10.dp, vertical = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(5.dp),
            ) {
                SnIcon(SnIcons.check, SnColor.ok, size = 15.sp)
                Text(
                    Str.arrived.get(lang),
                    style = SnText.callout.copy(fontWeight = FontWeight.Bold),
                    color = SnColor.ok,
                    maxLines = 1,
                    modifier = Modifier.testTag("nav.hud.remaining"),
                )
            }
            floorTag?.let { Tag(it, bg = SnColor.ink, fg = SnColor.onAccent, modifier = Modifier.testTag("nav.arrival.floor")) }
        }

        // Destination title (+ Japanese signage second line when non-Japanese) + optional sidecar thumbnail
        Row(
            Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(SnSpace.s3),
        ) {
            if (sections.hero && hero != null) {
                Image(
                    bitmap = hero,
                    contentDescription = title,
                    contentScale = ContentScale.Crop,
                    modifier = Modifier
                        .size(56.dp)
                        .clip(RoundedCornerShape(SnRadius.sm))
                        .testTag("nav.arrival.hero"),
                )
            }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    title,
                    style = SnText.title,
                    color = SnColor.ink,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.testTag("nav.arrival.title"),
                )
                secondaryJa?.let { ja ->
                    Text(
                        ja,
                        style = SnText.caption,
                        color = SnColor.ink2,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.testTag("nav.arrival.secondaryJa"),
                    )
                }
            }
            if (onToggleSave != null) {
                Row(
                    Modifier
                        .clip(CircleShape)
                        .background(if (isSaved) SnColor.starSoft else SnColor.fill)
                        .clickable(role = Role.Button, onClick = onToggleSave)
                        .defaultMinSize(minHeight = 36.dp)
                        .padding(horizontal = 12.dp, vertical = 6.dp)
                        .testTag("nav.arrival.save"),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(5.dp),
                ) {
                    SnIcon(
                        if (isSaved) SnIcons.starFilled else SnIcons.star,
                        if (isSaved) SnColor.star else SnColor.ink2,
                        size = 16.sp,
                    )
                    Text(
                        (if (isSaved) MySpotStrings.saved else MySpotStrings.save).get(lang),
                        style = SnText.footnote.copy(fontWeight = FontWeight.SemiBold),
                        color = if (isSaved) SnColor.warn else SnColor.ink,
                        maxLines = 1,
                    )
                }
            }
        }

        // Conditional sidecar metadata (hours + top service badges; zero empty placeholders without sidecar)
        if (showSidecar) {
            Column(
                Modifier
                    .fillMaxWidth()
                    .testTag("nav.arrival.sidecar"),
                verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
            ) {
                if (sections.hours && !content.hours.isNullOrBlank()) {
                    Row(Modifier.testTag("nav.arrival.hours"), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
                        Text(
                            PlaceContentStrings.hours.get(lang),
                            style = SnText.footnote.copy(fontWeight = FontWeight.SemiBold),
                            color = SnColor.ink2,
                        )
                        Text(content.hours, style = SnText.footnote, color = SnColor.ink2, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
                if (sections.badges) {
                    FlowRow(
                        Modifier.testTag("nav.arrival.badges"),
                        horizontalArrangement = Arrangement.spacedBy(SnSpace.s1),
                        verticalArrangement = Arrangement.spacedBy(SnSpace.s1),
                    ) {
                        for (badge in content.contentBadges.take(3)) {
                            Tag(badge.label.get(lang), bg = SnColor.brandSoft, fg = SnColor.brandInk)
                        }
                    }
                }
            }
        }

        // Primary Done button + optional View details for POIs
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
        ) {
            if (poi != null && onViewDetails != null) {
                SnButton(
                    Str.viewDetails.get(lang),
                    ButtonKind.Soft,
                    Modifier.weight(1f).testTag("nav.arrival.details"),
                    small = true,
                    onClick = onViewDetails,
                )
            }
            SnButton(
                Str.done.get(lang),
                ButtonKind.Primary,
                Modifier.weight(1f).testTag("nav.hud.done"),
                small = true,
                onClick = onDone,
            )
        }
    }
}

@Composable
private fun NavTripStrip(
    segments: List<StripSegment>,
    fraction: Float,
    arrived: Boolean,
    lang: Lang,
    onPeekFloor: (Int, String) -> Unit,
    showProgressBar: Boolean = true,
    modifier: Modifier = Modifier,
) {
    val barColor = if (arrived) SnColor.ok else SnColor.route
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        if (showProgressBar) {
            Box(
                Modifier
                    .fillMaxWidth()
                    .height(SnSpace.s1)
                    .clip(CircleShape)
                    .background(SnColor.fill)
                    .testTag("nav.hud.progress")
                    .semantics {
                        contentDescription = Str.routeProgress.get(lang)
                        progressBarRangeInfo = ProgressBarRangeInfo(fraction, 0f..1f)
                    },
            ) {
                Box(Modifier.fillMaxWidth(fraction).fillMaxHeight().clip(CircleShape).background(barColor))
            }
        }
        if (segments.isNotEmpty()) {
            Row(
                Modifier.fillMaxWidth().testTag("nav.hud.strip"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                segments.forEachIndexed { idx, seg ->
                    Row(
                        Modifier.weight(seg.share.coerceAtLeast(0.15f)),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Text(
                            seg.shortName,
                            style = SnText.micro,
                            color = SnColor.ink2,
                            maxLines = 1,
                            modifier = Modifier
                                .clip(CircleShape)
                                .background(SnColor.fill)
                                .clickable(role = Role.Button) { onPeekFloor(idx, seg.levelId) }
                                .padding(horizontal = 7.dp, vertical = 2.dp),
                        )
                        if (idx + 1 < segments.size) {
                            Spacer(Modifier.weight(1f))
                            Text(
                                when (seg.connector) {
                                    "elevator" -> "⇅"
                                    "escalator" -> "↗"
                                    "stairs" -> "▤"
                                    "ramp" -> "⟋"
                                    "moving_walkway" -> "→"
                                    else -> "·"
                                },
                                style = SnText.micro,
                                color = SnColor.ink3,
                            )
                        }
                    }
                }
                SnIcon(SnIcons.arrive, SnColor.ink3, size = 13.sp)
            }
        }
    }
}

@Composable
private fun NavPromptCard(
    prompt: NavPrompt,
    lang: Lang,
    blocked: Boolean,
    onEnd: () -> Unit,
    onAcceptReroute: () -> Unit,
    onDismissReroute: () -> Unit,
    onConfirmFloor: (String) -> Unit,
    onTakeStairsAlt: () -> Unit,
    onFixPosition: () -> Unit,
    onConfirmArrival: () -> Unit,
    modifier: Modifier = Modifier,
) {
    when (prompt.kind) {
        "reroute_offer" -> {
            val mins = (kotlin.math.abs(prompt.deltaS) / 60.0).let { kotlin.math.round(it).toInt().coerceAtLeast(1) }
            val sign = if (prompt.deltaS >= 0) "+" else "-"
            Column(
                modifier
                    .fillMaxWidth()
                    .testTag("nav.prompt.reroute")
                    .clip(RoundedCornerShape(SnRadius.md))
                    .background(SnColor.warnSoft)
                    .padding(SnSpace.s3),
                verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
                ) {
                    Text(
                        Str.rerouteOfferDelta(sign, mins).get(lang),
                        style = SnText.callout.copy(fontWeight = FontWeight.Bold),
                        color = SnColor.warn,
                        modifier = Modifier.weight(1f),
                    )
                    if (prompt.fareGateChange) {
                        Tag(Str.fareGateChange.get(lang), bg = SnColor.warn.copy(alpha = 0.14f), fg = SnColor.warn)
                    }
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
                    SnButton(Str.acceptReroute.get(lang), ButtonKind.Primary, Modifier.weight(1f).testTag("nav.prompt.accept"), small = true, onClick = onAcceptReroute)
                    SnButton(Str.keepRoute.get(lang), ButtonKind.Soft, Modifier.weight(1f).testTag("nav.prompt.keep"), small = true, onClick = onDismissReroute)
                }
            }
        }
        "wrong_floor" -> {
            val obs = prompt.observed
            val exp = prompt.expected
            if (obs != null && exp != null) {
                Column(
                    modifier
                        .fillMaxWidth()
                        .testTag("nav.prompt.wrongFloor")
                        .clip(RoundedCornerShape(SnRadius.md))
                        .background(SnColor.warnSoft)
                        .padding(SnSpace.s3),
                    verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
                ) {
                    Text(
                        Str.wrongFloorHeadline(obs.shortName, exp.shortName).get(lang),
                        style = SnText.callout.copy(fontWeight = FontWeight.Bold),
                        color = SnColor.warn,
                    )
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
                        val switchLabel = Str.switchToFloorLabel(exp.shortName).get(lang)
                        val rerouteLabel = Str.rerouteFromFloorLabel(obs.shortName).get(lang)
                        SnButton(switchLabel, ButtonKind.Primary, Modifier.weight(1f), small = true) { onConfirmFloor(exp.levelId) }
                        SnButton(rerouteLabel, ButtonKind.Soft, Modifier.weight(1f), small = true) { onConfirmFloor(obs.levelId) }
                    }
                }
            }
        }
        "elevator_wait_alternative" -> {
            Column(
                modifier
                    .fillMaxWidth()
                    .testTag("nav.prompt.elevatorWait")
                    .clip(RoundedCornerShape(SnRadius.md))
                    .background(SnColor.routeSoft)
                    .padding(SnSpace.s3),
                verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
            ) {
                Text(
                    Str.elevatorWaitPrompt(prompt.waitedS).get(lang),
                    style = SnText.callout.copy(fontWeight = FontWeight.Bold),
                    color = SnColor.route,
                )
                SnButton(Str.takeStairsAlt.get(lang), ButtonKind.Tinted, Modifier.fillMaxWidth(), small = true, onClick = onTakeStairsAlt)
            }
        }
        "step_free_blocked", "no_route" -> {
            Column(
                modifier
                    .fillMaxWidth()
                    .testTag("nav.prompt.stepFreeBlocked")
                    .clip(RoundedCornerShape(SnRadius.md))
                    .background(SnColor.dangerSoft)
                    .padding(SnSpace.s3),
                verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
            ) {
                if (!blocked) {
                    // A profile switch was refused: the route in force still stands.
                    Text(Str.stepFreeBlockedNav.get(lang), style = SnText.callout, color = SnColor.dangerInk)
                } else {
                    // The core withdrew the route (ADR-05): never steps; staff help, another try, or End.
                    if (prompt.kind == "step_free_blocked") {
                        Text(Str.noRouteTitle.get(lang), style = SnText.callout.copy(fontWeight = FontWeight.Bold), color = SnColor.dangerInk)
                        Text(Str.noRouteBody.get(lang), style = SnText.caption, color = SnColor.dangerInk)
                    } else {
                        Text(Str.noRouteTripTitle.get(lang), style = SnText.callout.copy(fontWeight = FontWeight.Bold), color = SnColor.dangerInk)
                    }
                    Text(Str.noRouteHelp.get(lang), style = SnText.caption, color = SnColor.dangerInk)
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
                        SnButton(Str.tryRouteAgain.get(lang), ButtonKind.Primary, Modifier.weight(1f).testTag("nav.prompt.retry"), small = true, onClick = onAcceptReroute)
                        SnButton(Str.end.get(lang), ButtonKind.Soft, Modifier.weight(1f).testTag("nav.prompt.blockedEnd"), small = true, onClick = onEnd)
                    }
                }
            }
        }
        "fix_position" -> {
            SnButton(Str.fixPosition.get(lang), ButtonKind.Tinted, modifier.fillMaxWidth().testTag("nav.prompt.fixPosition"), small = true, onClick = onFixPosition)
        }
        "confirm_arrival" -> {
            SnButton(Str.confirmArrival.get(lang), ButtonKind.Primary, modifier.fillMaxWidth().testTag("nav.prompt.confirmArrival"), small = true, onClick = onConfirmArrival)
        }
    }
}

@Composable
private fun NavOptionsPanel(
    profile: RouteProfile,
    preferIndoor: Boolean,
    playing: Boolean,
    hasConnectorAhead: Boolean,
    voicePref: VoicePreference,
    hapticsEnabled: Boolean,
    prepareHaptics: Boolean,
    isHeadphones: Boolean,
    lang: Lang,
    onSelectProfile: (RouteProfile) -> Unit,
    onPreferIndoor: (Boolean) -> Unit,
    onTogglePlaying: () -> Unit,
    onStepPrev: () -> Unit,
    onStepNext: () -> Unit,
    onBlockConnector: () -> Unit,
    onFixPosition: () -> Unit,
    onVoicePref: (VoicePreference) -> Unit,
    onHapticsEnabled: (Boolean) -> Unit,
    onPrepareHaptics: (Boolean) -> Unit,
    showDemoControls: Boolean = false,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier
            .fillMaxWidth()
            .testTag("nav.options.panel")
            .clip(RoundedCornerShape(SnRadius.md))
            .background(SnColor.surfaceSunken)
            .padding(SnSpace.s2),
        verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
    ) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(SnSpace.s1)) {
            for (p in RouteProfile.entries) {
                SnButton(
                    p.label.get(lang),
                    if (p == profile) ButtonKind.Primary else ButtonKind.Soft,
                    Modifier.weight(1f),
                    small = true,
                ) { onSelectProfile(p) }
            }
        }
        Row(
            Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(SnRadius.sm))
                .background(SnColor.fill)
                .toggleable(preferIndoor, role = Role.Switch, onValueChange = onPreferIndoor)
                .minimumInteractiveComponentSize()
                .padding(horizontal = SnSpace.s3, vertical = SnSpace.s1),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
        ) {
            Text(Str.preferIndoor.get(lang), style = SnText.callout, color = SnColor.ink, modifier = Modifier.weight(1f))
            SnSwitch(preferIndoor)
        }
        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(Str.voiceGuidance.get(lang), style = SnText.caption, color = SnColor.ink2)
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(SnSpace.s1)) {
                val options = listOf(
                    VoicePreference.AUTO to Str.voiceAuto,
                    VoicePreference.OFF to Str.voiceOff,
                    VoicePreference.ALERTS to Str.voiceAlerts,
                    VoicePreference.FULL to Str.voiceFull,
                )
                for ((pref, label) in options) {
                    SnButton(
                        label.get(lang),
                        if (pref == voicePref) ButtonKind.Primary else ButtonKind.Soft,
                        Modifier.weight(1f).testTag("nav.voice.${pref.name.lowercase()}"),
                        small = true,
                    ) { onVoicePref(pref) }
                }
            }
            if (voicePref == VoicePreference.AUTO) {
                Text(
                    (if (isHeadphones) Str.headphonesAlerts else Str.speakerMuted).get(lang),
                    style = SnText.micro,
                    color = SnColor.ink3,
                    modifier = Modifier.testTag("nav.voice.status"),
                )
            }
        }
        Row(
            Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(SnRadius.sm))
                .background(SnColor.fill)
                .toggleable(hapticsEnabled, role = Role.Switch, onValueChange = onHapticsEnabled)
                .minimumInteractiveComponentSize()
                .padding(horizontal = SnSpace.s3, vertical = SnSpace.s1)
                .testTag("nav.haptics"),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
        ) {
            Text(Str.haptics.get(lang), style = SnText.callout, color = SnColor.ink, modifier = Modifier.weight(1f))
            SnSwitch(hapticsEnabled)
        }
        if (hapticsEnabled) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(SnRadius.sm))
                    .background(SnColor.fill)
                    .toggleable(prepareHaptics, role = Role.Switch, onValueChange = onPrepareHaptics)
                    .minimumInteractiveComponentSize()
                    .padding(horizontal = SnSpace.s3, vertical = SnSpace.s1)
                    .testTag("nav.prepareHaptics"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
            ) {
                Text(Str.prepareHaptics.get(lang), style = SnText.callout, color = SnColor.ink, modifier = Modifier.weight(1f))
                SnSwitch(prepareHaptics)
            }
        }
        if (showDemoControls) {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(SnSpace.s1)) {
                SnButton(Str.prevStep.get(lang), ButtonKind.Soft, Modifier.weight(1f), small = true, icon = SnIcons.chevronLeft, onClick = onStepPrev)
                SnButton(
                    (if (playing) Str.pause else Str.resume).get(lang),
                    if (playing) ButtonKind.Tinted else ButtonKind.Soft,
                    Modifier.weight(1f),
                    small = true,
                    icon = if (playing) SnIcons.pause else SnIcons.play,
                    onClick = onTogglePlaying,
                )
                SnButton(Str.nextStep.get(lang), ButtonKind.Soft, Modifier.weight(1f), small = true, icon = SnIcons.chevronRight, onClick = onStepNext)
            }
        }
        SnButton(Str.fixMyLocation.get(lang), ButtonKind.Soft, Modifier.fillMaxWidth().testTag("nav.options.fixLocation"), small = true, onClick = onFixPosition)
        if (hasConnectorAhead) {
            SnButton(Str.blockCurrentConnector.get(lang), ButtonKind.Soft, Modifier.fillMaxWidth(), small = true, onClick = onBlockConnector)
        }
    }
}

/**
 * Tier 0 Fix Sheet: effort-ordered quick picks (`position.quick_picks`), fare-zone confirmation
 * (`position.confirm_zone`), and fallback map-tap teleport (`position.pin`).
 */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
fun FixLocationSheet(
    quickPicks: List<dev.kanizu.nav.core.QuickPick>,
    hasZones: Boolean,
    zoneAmbiguous: Boolean,
    floorNames: (String?) -> String,
    lang: Lang,
    onPick: (dev.kanizu.nav.core.QuickPick) -> Unit,
    onConfirmZone: (Boolean) -> Unit,
    onTapOnMap: () -> Unit,
    onClose: () -> Unit,
    onScanAnchor: (String) -> Boolean = { false },
    /** Offered only while there is a fix to clear; opens a confirmation first. */
    onClearPosition: (() -> Unit)? = null,
) {
    val sheetState = androidx.compose.material3.rememberModalBottomSheetState()
    var signCode by remember { mutableStateOf("") }
    var signCodeError by remember { mutableStateOf(false) }
    androidx.compose.material3.ModalBottomSheet(
        onDismissRequest = onClose,
        sheetState = sheetState,
        shape = RoundedCornerShape(topStart = SnRadius.sheet, topEnd = SnRadius.sheet),
        containerColor = SnColor.paper,
        contentColor = SnColor.ink,
        tonalElevation = 0.dp,
        scrimColor = SnColor.dim,
        dragHandle = { GrabberBar(Modifier.padding(top = SnSheet.grabberTop, bottom = SnSheet.grabberTop)) },
    ) {
        Column(
            Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = SnSpace.s4)
                .padding(bottom = SnSpace.s6),
            verticalArrangement = Arrangement.spacedBy(SnSpace.s3),
        ) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Text(
                    Str.fixSheetTitle.get(lang),
                    style = SnText.headline,
                    color = SnColor.ink,
                    modifier = Modifier.weight(1f).semantics { heading() },
                )
                Text(
                    Str.close.get(lang),
                    style = SnText.headline,
                    color = SnColor.brand,
                    modifier = Modifier
                        .clip(RoundedCornerShape(SnRadius.sm))
                        .clickable(role = Role.Button, onClick = onClose)
                        .minimumInteractiveComponentSize()
                        .padding(horizontal = SnSpace.s2, vertical = 8.dp),
                )
            }
            Text(Str.fixSheetHint.get(lang), style = SnText.callout, color = SnColor.ink2)

            Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(SnSpace.s1)) {
                Text(Str.signCodeLabel.get(lang), style = SnText.caption, color = SnColor.ink2)
                Row(
                    Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
                ) {
                    OutlinedTextField(
                        value = signCode,
                        onValueChange = {
                            signCode = it
                            if (signCodeError) signCodeError = false
                        },
                        placeholder = { Text(Str.signCodePlaceholder.get(lang), style = SnText.callout, color = SnColor.ink3) },
                        singleLine = true,
                        isError = signCodeError,
                        modifier = Modifier.weight(1f).testTag("fix.signCode.input"),
                    )
                    SnButton(
                        Str.signCodeSubmit.get(lang),
                        ButtonKind.Primary,
                        Modifier.testTag("fix.signCode.submit"),
                        small = true,
                        enabled = signCode.trim().isNotEmpty(),
                    ) {
                        val ok = onScanAnchor(signCode.trim())
                        if (ok) {
                            signCode = ""
                            signCodeError = false
                        } else {
                            signCodeError = true
                        }
                    }
                }
                if (signCodeError) {
                    Text(
                        Str.signCodeNotFound.get(lang),
                        style = SnText.caption,
                        color = SnColor.dangerInk,
                        modifier = Modifier.testTag("fix.signCode.error"),
                    )
                }
            }

            if (hasZones || zoneAmbiguous) {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
                    SnButton(
                        Str.paidZone.get(lang),
                        if (zoneAmbiguous) ButtonKind.Primary else ButtonKind.Soft,
                        Modifier.weight(1f).testTag("fix.zone.paid"),
                        small = true,
                    ) { onConfirmZone(true) }
                    SnButton(
                        Str.freeZone.get(lang),
                        if (zoneAmbiguous) ButtonKind.Tinted else ButtonKind.Soft,
                        Modifier.weight(1f).testTag("fix.zone.free"),
                        small = true,
                    ) { onConfirmZone(false) }
                }
            }

            if (quickPicks.isNotEmpty()) {
                Column(
                    Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(SnRadius.md))
                        .background(SnColor.surface),
                ) {
                    quickPicks.forEachIndexed { idx, pick ->
                        if (idx > 0) {
                            HorizontalDivider(Modifier.padding(start = SnSpace.s4), thickness = 0.5.dp, color = SnColor.hairline)
                        }
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .clickable(role = Role.Button) { onPick(pick) }
                                .defaultMinSize(minHeight = SnSpace.hit)
                                .padding(horizontal = SnSpace.s3, vertical = SnSpace.s2)
                                .testTag("fix.pick.${pick.id}"),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(SnSpace.s3),
                        ) {
                            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                Text(
                                    pick.label(lang),
                                    style = SnText.row,
                                    color = SnColor.ink,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    dev.kanizu.nav.i18n.categoryLabel(pick.kind).get(lang),
                                    style = SnText.caption,
                                    color = SnColor.ink3,
                                    maxLines = 1,
                                )
                            }
                            Tag(floorNames(pick.levelId), bg = SnColor.ink, fg = SnColor.onAccent)
                        }
                    }
                }
            }

            SnButton(
                Str.pickOnMap.get(lang),
                ButtonKind.Tinted,
                Modifier.fillMaxWidth().testTag("fix.tapOnMap"),
                onClick = onTapOnMap,
            )

            if (onClearPosition != null) {
                SnButton(
                    Str.clearPosition.get(lang),
                    ButtonKind.Soft,
                    Modifier.fillMaxWidth().testTag("fix.clearPosition"),
                    onClick = onClearPosition,
                )
            }
        }
    }
}
