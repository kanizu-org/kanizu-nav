package dev.kanizu.nav.ui

import android.os.SystemClock
import android.provider.Settings
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.minimumInteractiveComponentSize
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.SubcomposeLayout
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.kanizu.nav.core.FloorGroup
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.TransitionState
import dev.kanizu.nav.guidance.AnnouncePriority
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.sensors.FieldTraceRecorder
import dev.kanizu.nav.state.ConnectorViewsIndex
import dev.kanizu.nav.state.CutawayMode
import dev.kanizu.nav.state.FloorGroupKey
import dev.kanizu.nav.state.FloorRailModel
import dev.kanizu.nav.state.Format
import dev.kanizu.nav.state.Phase
import dev.kanizu.nav.state.RailFloor
import dev.kanizu.nav.state.ResolvedTransitionMetadata
import dev.kanizu.nav.state.RouteEndpoint
import dev.kanizu.nav.state.RouteEndpointSlot
import dev.kanizu.nav.state.ScreenReaderCue
import dev.kanizu.nav.state.StationController
import dev.kanizu.nav.state.Toast
import dev.kanizu.nav.state.ToastAction
import dev.kanizu.nav.state.TransitionStopStrings
import dev.kanizu.nav.state.UiState
import dev.kanizu.nav.state.resolveTransitionMetadata
import dev.kanizu.nav.state.resolvedStopsSummaryText
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlin.math.roundToInt

/** The top of the screen: menu and search field, or menu and the step under way while navigating. */
@Composable
fun TopChrome(
    state: UiState,
    onMenu: () -> Unit,
    onSearch: () -> Unit,
    modifier: Modifier = Modifier,
    heroForPoi: @Composable (String) -> ImageBitmap? = { null },
    layout: NavLayout = NavLayout.Stacked,
    resolvedTransition: ResolvedTransitionMetadata? = null,
) {
    val lang = state.lang
    Row(modifier, verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
        // The menu stays beside the banner while navigating: the demo walk's pause and resume live in it.
        SnIconButton(SnIcons.menu, Str.menu.get(lang), Modifier.material(CircleShape), onMenu)
        val nav = state.phase as? Phase.Navigating
        if (nav != null) {
            NavBanner(
                nav = nav,
                lang = lang,
                modifier = Modifier.weight(1f),
                heroForPoi = heroForPoi,
                layout = layout,
                resolvedTransition = resolvedTransition,
            )
        } else {
            SearchField(state.station?.name?.get(lang).orEmpty(), lang, onSearch, Modifier.weight(1f))
        }
    }
}

/** The search field over the map; it opens search in the sheet. */
@Composable
private fun SearchField(stationName: String, lang: Lang, onClick: () -> Unit, modifier: Modifier = Modifier) {
    Column(
        modifier
            .material(RoundedCornerShape(SnRadius.lg))
            .clickable(role = Role.Button, onClick = onClick)
            .defaultMinSize(minHeight = SnSpace.hit + SnSpace.s3)
            .padding(horizontal = SnSpace.s4, vertical = 6.dp),
        verticalArrangement = Arrangement.Center,
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
            SnIcon(SnIcons.search, SnColor.ink2, size = 18.sp)
            Text(Str.searchPlaceholder.get(lang), style = SnText.body, color = SnColor.ink2, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        if (stationName.isNotEmpty()) {
            Text(stationName, style = SnText.caption, color = SnColor.ink3, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

/**
 * Landmark-first active navigation banner driven by Rust `NavState.banner`:
 * glyph (+ optional chained turn glyph), crisp numeric countdown, landmark primary line,
 * Japanese physical-signage second line (`anchor_ja`) under non-Japanese locales,
 * lookahead cue, and transition stage / stop strip / door hint.
 */
@Composable
fun NavBanner(
    nav: Phase.Navigating,
    lang: Lang,
    modifier: Modifier = Modifier,
    heroForPoi: @Composable (String) -> ImageBitmap? = { null },
    layout: NavLayout = NavLayout.Stacked,
    resolvedTransition: ResolvedTransitionMetadata? = null,
) {
    val state = nav.nav
    val banner = state?.banner
    val transition = state?.transition
    val effectiveTransition = resolvedTransition ?: transition?.let {
        resolveTransitionMetadata(it, station = null, connectorViews = ConnectorViewsIndex.EMPTY)
    }
    val steps = nav.plan.guidance?.steps.orEmpty()
    val currentStep = state?.stepIndex?.let { steps.getOrNull(it) }
    val destPoiId = (nav.destination as? RouteEndpoint.Place)?.poi?.poiId
    val bannerThumbPoiId = if (layout == NavLayout.Stacked) {
        banner?.anchors?.firstOrNull { !it.isNullOrBlank() }
            ?: currentStep?.landmarkPoiId
            ?: if (nav.arrived || currentStep?.maneuver == "arrive") destPoiId else null
    } else {
        null
    }
    val bannerThumbHero = bannerThumbPoiId?.let { heroForPoi(it) }
    val bgColor = when {
        banner != null -> when (banner.tone) {
            "attention" -> SnColor.warn
            "success" -> SnColor.ok
            else -> SnColor.route
        }
        nav.arrived -> SnColor.ok
        else -> SnColor.route
    }
    val shape = RoundedCornerShape(SnRadius.lg)
    val verticalPad = if (layout == NavLayout.Stacked) SnSpace.s3 else SnSpace.s2
    val anchorJa = banner?.anchorJa?.takeIf { lang != Lang.Ja && it.isNotBlank() && it != banner.primary.text }
    val tightOmittedSummary = if (layout == NavLayout.Tight && banner != null) {
        compactBannerOmittedSummary(anchorJa, banner.lookahead, effectiveTransition, lang)
    } else {
        null
    }
    Row(
        modifier
            .testTag("nav.banner")
            .then(if (layout == NavLayout.Tight) Modifier.defaultMinSize(minHeight = 48.dp) else Modifier)
            .softShadow(shape, SnShadow.banner)
            .clip(shape)
            .background(bgColor)
            .padding(horizontal = SnSpace.s3, vertical = verticalPad)
            .semantics(mergeDescendants = true) {
                if (tightOmittedSummary != null) stateDescription = tightOmittedSummary
            },
        horizontalArrangement = Arrangement.spacedBy(SnSpace.s3),
        verticalAlignment = if (layout == NavLayout.Tight) Alignment.CenterVertically else Alignment.Top,
    ) {
        if (banner != null) {
            val countdownText = banner.countdownM?.let { meters ->
                when {
                    meters == 0 -> Str.navNow.get(lang)
                    banner.approximate -> "~${Format.metres(meters.toDouble())}"
                    else -> Format.metres(meters.toDouble())
                }
            }
            if (layout == NavLayout.Stacked) {
                Column(
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    SnIcon(SnIcons.navGlyph(banner.glyph), SnColor.onAccent, size = 34.sp)
                    banner.chained?.let { chained ->
                        SnIcon(SnIcons.navGlyph(chained), SnColor.onAccent.copy(alpha = 0.85f), size = 18.sp)
                    }
                }
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    countdownText?.let { text ->
                        Text(
                            text,
                            style = SnText.display.copy(fontFeatureSettings = "tnum"),
                            color = SnColor.onAccent,
                            maxLines = 1,
                            modifier = Modifier.testTag("nav.banner.countdown"),
                        )
                    }
                    Text(
                        banner.primary.text,
                        style = SnText.headline,
                        color = SnColor.onAccent,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.testTag("nav.banner.primary"),
                    )
                    if (anchorJa != null) {
                        Text(
                            anchorJa,
                            style = SnText.caption,
                            color = SnColor.onAccent.copy(alpha = 0.88f),
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.testTag("nav.banner.anchorJa"),
                        )
                    }
                    banner.lookahead?.let { look ->
                        Row(
                            modifier = Modifier.padding(top = 2.dp).testTag("nav.banner.lookahead"),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            SnIcon(SnIcons.navGlyph(look.glyph), SnColor.onAccent.copy(alpha = 0.9f), size = 14.sp)
                            Text(
                                look.text.text,
                                style = SnText.caption,
                                color = SnColor.onAccent.copy(alpha = 0.92f),
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                    if (effectiveTransition != null) {
                        TransitionCueRow(effectiveTransition, lang)
                    }
                }
                if (bannerThumbHero != null) {
                    Image(
                        bitmap = bannerThumbHero,
                        contentDescription = null,
                        contentScale = ContentScale.Crop,
                        modifier = Modifier
                            .size(40.dp)
                            .clip(RoundedCornerShape(SnRadius.sm))
                            .testTag("nav.banner.sidecarThumb"),
                    )
                }
            } else {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    SnIcon(SnIcons.navGlyph(banner.glyph), SnColor.onAccent, size = 28.sp)
                    banner.chained?.let { chained ->
                        SnIcon(SnIcons.navGlyph(chained), SnColor.onAccent.copy(alpha = 0.85f), size = 16.sp)
                    }
                }
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Row(Modifier.fillMaxWidth()) {
                        countdownText?.let { text ->
                            Text(
                                text,
                                style = SnText.display.copy(fontFeatureSettings = "tnum"),
                                color = SnColor.onAccent,
                                maxLines = 1,
                                modifier = Modifier.alignByBaseline().testTag("nav.banner.countdown"),
                            )
                            Spacer(Modifier.width(SnSpace.s3))
                        }
                        Text(
                            banner.primary.text,
                            style = SnText.headline,
                            color = SnColor.onAccent,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f).alignByBaseline().testTag("nav.banner.primary"),
                        )
                    }
                    if (layout == NavLayout.Flat) {
                        FlatBannerLine2(
                            anchorJa = anchorJa,
                            lookahead = banner.lookahead,
                            resolvedTransition = effectiveTransition,
                            lang = lang,
                        )
                    }
                }
            }
        } else {
            // Brief fallback when a fake session doesn't emit NavState.
            val idx = nav.progress?.stepIndex?.coerceIn(0, (steps.size - 1).coerceAtLeast(0)) ?: 0
            val step = steps.getOrNull(idx)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                if (nav.arrived) {
                    Text(Str.arrived.get(lang), style = SnText.title, color = SnColor.onAccent)
                    Text(nav.destination.label(lang), style = SnText.callout, color = SnColor.onAccent.copy(alpha = 0.9f))
                } else if (layout == NavLayout.Stacked) {
                    Text(
                        Format.metres(nav.progress?.remainingM ?: (nav.walk.totalM - nav.walk.progressM)),
                        style = SnText.display.copy(fontFeatureSettings = "tnum"),
                        color = SnColor.onAccent,
                    )
                    Text(
                        step?.instruction?.get(lang).orEmpty(),
                        style = SnText.headline,
                        color = SnColor.onAccent,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                } else {
                    Row(Modifier.fillMaxWidth()) {
                        Text(
                            Format.metres(nav.progress?.remainingM ?: (nav.walk.totalM - nav.walk.progressM)),
                            style = SnText.display.copy(fontFeatureSettings = "tnum"),
                            color = SnColor.onAccent,
                            maxLines = 1,
                            modifier = Modifier.alignByBaseline(),
                        )
                        Spacer(Modifier.width(SnSpace.s3))
                        Text(
                            step?.instruction?.get(lang).orEmpty(),
                            style = SnText.headline,
                            color = SnColor.onAccent,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f).alignByBaseline(),
                        )
                    }
                    if (layout == NavLayout.Flat) {
                        val density = LocalDensity.current
                        val reservedHeight = with(density) { SnText.caption.lineHeight.toDp() + 4.dp }
                        Spacer(Modifier.height(reservedHeight))
                    }
                }
            }
        }
    }
}

internal fun transitionFloorBadgeText(transition: TransitionState, lang: Lang): String =
    if (transition.stage == "wrong_stop" && transition.observedStop != null) {
        Str.wrongStopBadge(transition.observedStop.shortName, transition.to.shortName).get(lang)
    } else {
        "${transition.from.shortName} → ${transition.to.shortName}"
    }

internal fun transitionDoorHintText(exitDoorSide: String?, lang: Lang): String? =
    when (exitDoorSide) {
        "rear" -> Str.doorRear.get(lang)
        "front" -> Str.doorFront.get(lang)
        "left" -> Str.doorLeft.get(lang)
        "right" -> Str.doorRight.get(lang)
        else -> null
    }

internal fun transitionDoorHintText(resolved: ResolvedTransitionMetadata, lang: Lang): String? =
    transitionDoorHintText(resolved.exitDoorSide, lang)

internal fun transitionDoorHintText(transition: TransitionState, lang: Lang): String? =
    transitionDoorHintText(transition.door?.exit, lang)

internal fun compactBannerOmittedSummary(
    anchorJa: String?,
    lookahead: dev.kanizu.nav.core.NavLookahead?,
    resolvedTransition: ResolvedTransitionMetadata?,
    lang: Lang,
): String? {
    val parts = buildList {
        if (!anchorJa.isNullOrBlank()) add(anchorJa)
        lookahead?.text?.text?.takeIf { it.isNotBlank() }?.let(::add)
        if (resolvedTransition != null) {
            add(transitionFloorBadgeText(resolvedTransition.transition, lang))
            transitionDoorHintText(resolvedTransition, lang)?.let(::add)
            resolvedStopsSummaryText(resolvedTransition.stops, lang)?.let(::add)
        }
    }
    return parts.takeIf { it.isNotEmpty() }?.joinToString(", ")
}

internal fun compactBannerOmittedSummary(
    anchorJa: String?,
    lookahead: dev.kanizu.nav.core.NavLookahead?,
    transition: TransitionState?,
    lang: Lang,
): String? = compactBannerOmittedSummary(
    anchorJa = anchorJa,
    lookahead = lookahead,
    resolvedTransition = transition?.let { resolveTransitionMetadata(it, station = null, connectorViews = ConnectorViewsIndex.EMPTY) },
    lang = lang,
)

@Composable
private fun FlatBannerLine2(
    anchorJa: String?,
    lookahead: dev.kanizu.nav.core.NavLookahead?,
    resolvedTransition: ResolvedTransitionMetadata?,
    lang: Lang,
) {
    val density = LocalDensity.current
    val minHeightPx = with(density) { (SnText.caption.lineHeight.toPx() + 4.dp.toPx()).roundToInt() }
    val gapPx = with(density) { 6.dp.roundToPx() }
    val minLookaheadPx = with(density) { 56.dp.roundToPx() }
    val floorBadge = resolvedTransition?.let { transitionFloorBadgeText(it.transition, lang) }
    val doorHint = resolvedTransition?.let { transitionDoorHintText(it, lang) }
    val stops = resolvedTransition?.stops.orEmpty()
    val stopsSummary = resolvedStopsSummaryText(stops, lang)

    @Composable
    fun StopsGroup(resolved: ResolvedTransitionMetadata) {
        val tr = resolved.transition
        Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            for (stop in resolved.stops) {
                val isTarget = stop.levelId == tr.to.levelId || stop.shortName == tr.to.shortName
                val isObserved = tr.observedStop?.let { stop.levelId == it.levelId || stop.shortName == it.shortName } == true
                val shape = RoundedCornerShape(SnRadius.xs)
                val bg = when {
                    isTarget -> SnColor.onAccent
                    isObserved -> SnColor.danger
                    stop.isStop -> SnColor.onAccent.copy(alpha = 0.16f)
                    else -> Color.Transparent
                }
                val fg = when {
                    isTarget -> SnColor.ink
                    isObserved -> SnColor.onAccent
                    stop.isStop -> SnColor.onAccent
                    else -> SnColor.onAccent.copy(alpha = 0.58f)
                }
                Text(
                    stop.shortName,
                    style = SnText.micro,
                    color = fg,
                    maxLines = 1,
                    modifier = Modifier
                        .clip(shape)
                        .background(bg)
                        .then(
                            if (!stop.isStop && !isTarget && !isObserved) {
                                Modifier
                                    .border(1.dp, SnColor.onAccent.copy(alpha = 0.35f), shape)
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

    @Composable
    fun FloorPill(text: String) {
        Text(
            text,
            style = SnText.caption,
            color = SnColor.onAccent,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier
                .testTag("nav.banner.transition")
                .clip(CircleShape)
                .background(SnColor.onAccent.copy(alpha = 0.2f))
                .padding(horizontal = 8.dp, vertical = 2.dp),
        )
    }

    SubcomposeLayout(Modifier.fillMaxWidth()) { constraints ->
        val maxW = constraints.maxWidth
        val unbounded = Constraints(minWidth = 0, maxWidth = maxW, minHeight = 0, maxHeight = Constraints.Infinity)

        val anchorW = if (anchorJa != null) {
            subcompose("m_anchor") {
                Text(anchorJa, style = SnText.caption, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }.firstOrNull()?.measure(unbounded)?.width ?: 0
        } else {
            0
        }
        val floorW = if (floorBadge != null) {
            subcompose("m_floor") { FloorPill(floorBadge) }.firstOrNull()?.measure(unbounded)?.width ?: 0
        } else {
            0
        }
        val doorW = if (doorHint != null) {
            subcompose("m_door") {
                Text(doorHint, style = SnText.caption, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }.firstOrNull()?.measure(unbounded)?.width ?: 0
        } else {
            0
        }
        val stopsW = if (resolvedTransition != null && stops.isNotEmpty()) {
            subcompose("m_stops") { StopsGroup(resolvedTransition) }.firstOrNull()?.measure(unbounded)?.width ?: 0
        } else {
            0
        }

        val fixedWidths = listOf(anchorW, floorW, doorW).filter { it > 0 }
        val fixedCount = fixedWidths.size + (if (lookahead != null) 1 else 0)
        val neededWithStops = fixedWidths.sum() +
            (if (lookahead != null) minLookaheadPx else 0) +
            stopsW +
            gapPx * (fixedCount + (if (stopsW > 0) 0 else -1)).coerceAtLeast(0)
        val stopsToShow = if (stops.isNotEmpty() && neededWithStops <= maxW) resolvedTransition else null

        val contentPlaceables = subcompose("visible") {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = with(density) { minHeightPx.toDp() })
                    .then(
                        if (stopsToShow == null && stopsSummary != null) {
                            Modifier.semantics { stateDescription = stopsSummary }
                        } else {
                            Modifier
                        },
                    ),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                if (anchorJa != null) {
                    Text(
                        anchorJa,
                        style = SnText.caption,
                        color = SnColor.onAccent.copy(alpha = 0.88f),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.testTag("nav.banner.anchorJa"),
                    )
                }
                if (lookahead != null) {
                    Row(
                        modifier = Modifier.weight(1f, fill = false).testTag("nav.banner.lookahead"),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        SnIcon(SnIcons.navGlyph(lookahead.glyph), SnColor.onAccent.copy(alpha = 0.9f), size = 14.sp)
                        Text(
                            lookahead.text.text,
                            style = SnText.caption,
                            color = SnColor.onAccent.copy(alpha = 0.92f),
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                if (floorBadge != null) {
                    FloorPill(floorBadge)
                }
                if (doorHint != null) {
                    Text(
                        doorHint,
                        style = SnText.caption,
                        color = SnColor.onAccent.copy(alpha = 0.92f),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                if (stopsToShow != null) {
                    StopsGroup(stopsToShow)
                }
            }
        }.map { it.measure(Constraints(minWidth = maxW, maxWidth = maxW, minHeight = minHeightPx, maxHeight = Constraints.Infinity)) }

        val h = maxOf(minHeightPx, contentPlaceables.maxOfOrNull { it.height } ?: 0)
        layout(maxW, h) {
            for (p in contentPlaceables) {
                p.placeRelative(0, (h - p.height) / 2)
            }
        }
    }
}

@Composable
private fun TransitionCueRow(resolved: ResolvedTransitionMetadata, lang: Lang) {
    val transition = resolved.transition
    val wrongStopText = transitionFloorBadgeText(transition, lang)
    val doorHint = transitionDoorHintText(resolved, lang)
    Column(
        Modifier.padding(top = 4.dp).testTag("nav.banner.transition"),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(
                wrongStopText,
                style = SnText.caption,
                color = SnColor.onAccent,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier
                    .clip(CircleShape)
                    .background(SnColor.onAccent.copy(alpha = 0.2f))
                    .padding(horizontal = 8.dp, vertical = 2.dp),
            )
            if (doorHint != null) {
                Text(
                    doorHint,
                    style = SnText.caption,
                    color = SnColor.onAccent.copy(alpha = 0.92f),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        if (resolved.stops.isNotEmpty()) {
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                for (stop in resolved.stops) {
                    val isTarget = stop.levelId == transition.to.levelId || stop.shortName == transition.to.shortName
                    val isObserved = transition.observedStop?.let { stop.levelId == it.levelId || stop.shortName == it.shortName } == true
                    val shape = RoundedCornerShape(SnRadius.xs)
                    val bg = when {
                        isTarget -> SnColor.onAccent
                        isObserved -> SnColor.danger
                        stop.isStop -> SnColor.onAccent.copy(alpha = 0.16f)
                        else -> Color.Transparent
                    }
                    val fg = when {
                        isTarget -> SnColor.ink
                        isObserved -> SnColor.onAccent
                        stop.isStop -> SnColor.onAccent
                        else -> SnColor.onAccent.copy(alpha = 0.58f)
                    }
                    Text(
                        stop.shortName,
                        style = SnText.micro,
                        color = fg,
                        modifier = Modifier
                            .clip(shape)
                            .background(bg)
                            .then(
                                if (!stop.isStop && !isTarget && !isObserved) {
                                    Modifier
                                        .border(1.dp, SnColor.onAccent.copy(alpha = 0.35f), shape)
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
    }
}

/** Floor rail, 2D/3D, Single floor / All floors, and re-centre, floating at the trailing edge. */
@Composable
fun MapControls(
    floors: List<FloorGroup>,
    /** Every storey top-down with its ordinal ([FloorRailModel.railFloors]); derived from [floors] by default. */
    rail: List<RailFloor> = floors.indices.sortedByDescending { floors[it].zM }.mapIndexed { pos, i -> RailFloor(i, floors.size - 1 - pos) },
    activeFloor: Int,
    routeFloors: Set<Int>,
    /** Only these storeys on the rail (a route paged floor by floor), or null for every storey. */
    railFloors: Set<Int>?,
    is3D: Boolean,
    showRecenter: Boolean,
    lang: Lang,
    onFloor: (Int) -> Unit,
    onMode: () -> Unit,
    onRecenter: () -> Unit,
    /** Each control's bounds in the window as it moves, `[left, top, right, bottom]` in pixels, by name, and null once it is gone. */
    onObstacle: (String, FloatArray?) -> Unit,
    modifier: Modifier = Modifier,
    /** Search results per floor index, badged on the rail and its steppers. */
    counts: Map<Int, Int> = emptyMap(),
    cutawayMode: CutawayMode = CutawayMode.SingleFloor,
    explode: Float = FloorRailModel.DEFAULT_EXPLODE,
    onCutawayMode: (CutawayMode) -> Unit = {},
    onExplode: (Float) -> Unit = {},
    /** Actively navigating: the rail collapses to a single current-floor chip until tapped. */
    navigating: Boolean = false,
    /** Floor index where the user is currently located, or null when no position exists. */
    hereFloor: Int? = null,
    /** Camera azimuth in radians; drives Compass button visibility (> 0.05 rad) and needle rotation. */
    cameraAzimuthRad: Double = 0.0,
    /** Locate button action (flies to user position or opens No-position dialog). */
    onLocate: () -> Unit = {},
    /** Compass button action (`map.reset_north`). */
    onResetNorth: () -> Unit = {},
    /** Unobscured vertical room above the live sheet edge and system insets; unspecified keeps the full vertical stack. */
    maxHeight: Dp = Dp.Unspecified,
    /** Narrow constrained navigation window: keep only the compact floor chip and Locate/Recenter (112 dp wide). */
    primaryControlsOnly: Boolean = false,
) {
    BoxWithConstraints(modifier) {
        val density = LocalDensity.current
        val boundedHeightDp = if (maxHeight != Dp.Unspecified) maxHeight.value else null
        val boundedWidthDp = if (constraints.hasBoundedWidth) this.maxWidth.value else null
        val shown = if (railFloors == null) rail else rail.filter { it.index in railFloors }
        val stacked = if (is3D && cutawayMode == CutawayMode.Stack) FloorRailModel.stackedFloors(rail, activeFloor) else emptySet()
        val showCompass = !primaryControlsOnly && StationController.isCompassVisible(cameraAzimuthRad, is3D)
        val showMode = !primaryControlsOnly
        val showLayers = !primaryControlsOnly && is3D
        val plan = planMapControls(
            availableHeightDp = boundedHeightDp,
            availableWidthDp = boundedWidthDp,
            floorCount = shown.size,
            showCompass = showCompass,
            showLayers = showLayers,
            fontScale = density.fontScale,
        )
        val spacingPx = with(density) { SnSpace.s2.roundToPx() }
        val maxHeightPx = boundedHeightDp?.let { with(density) { it.dp.roundToPx() } } ?: Int.MAX_VALUE
        val control = RoundedCornerShape(SnRadius.md)

        Layout(
            content = {
                if (showCompass) {
                    Box(
                        Modifier
                            .testTag("map.compass")
                            .obstacle("compass", onObstacle)
                            .size(SnSpace.hit + SnSpace.s1)
                            .material(control)
                            .clickable(role = Role.Button, onClick = onResetNorth)
                            .semantics { contentDescription = Str.northUp.get(lang) },
                        contentAlignment = Alignment.Center,
                    ) {
                        SnIcon(
                            SnIcons.compassNeedle,
                            SnColor.dest,
                            modifier = Modifier.graphicsLayer { rotationZ = Math.toDegrees(cameraAzimuthRad).toFloat() },
                            size = 20.sp,
                        )
                    }
                }
                if (shown.isNotEmpty()) {
                    FloorRail(
                        floors = floors,
                        rail = shown,
                        activeFloor = activeFloor,
                        routeFloors = routeFloors,
                        counts = counts,
                        stacked = stacked,
                        lang = lang,
                        onFloor = onFloor,
                        modifier = Modifier.obstacle("rail", onObstacle),
                        navigating = navigating,
                        hereFloor = hereFloor,
                        compact = plan.compactFloorRail,
                    )
                }
                if (showMode) {
                    val modeLabel = (if (is3D) Str.view2d else Str.view3d).get(lang)
                    Box(
                        Modifier
                            .obstacle("mode", onObstacle)
                            .size(SnSpace.hit + SnSpace.s1)
                            .material(control)
                            .clickable(role = Role.Button, onClick = onMode)
                            .semantics { contentDescription = modeLabel }
                            .padding(horizontal = SnSpace.s1),
                        contentAlignment = Alignment.Center,
                    ) {
                        // The button keeps its size at a large font scale; the label shrinks to fit it.
                        Text(if (is3D) "2D" else "3D", style = SnText.sign, color = SnColor.ink, maxLines = 1, autoSize = signAutoSize)
                    }
                }
                if (showLayers) {
                    LayersControl(
                        rail = rail,
                        activeFloor = activeFloor,
                        mode = cutawayMode,
                        explode = explode,
                        lang = lang,
                        onMode = onCutawayMode,
                        onExplode = onExplode,
                        modifier = Modifier.obstacle("layers", onObstacle),
                        compact = plan.compactLayersButton,
                        maxPopupWidthDp = boundedWidthDp,
                    )
                }
                if (showRecenter) {
                    SnIconButton(SnIcons.headingUp, Str.recenter.get(lang), Modifier.testTag("map.recenter").obstacle("recenter", onObstacle).material(control), onRecenter)
                } else {
                    SnIconButton(
                        SnIcons.location,
                        Str.locate.get(lang),
                        Modifier.testTag("map.locate").obstacle("locate", onObstacle).material(control),
                        onLocate,
                        tint = if (hereFloor != null) SnColor.route else SnColor.ink2,
                    )
                }
            },
        ) { measurables, layoutConstraints ->
            val childConstraints = Constraints(
                minWidth = 0,
                maxWidth = layoutConstraints.maxWidth,
                minHeight = 0,
                maxHeight = Constraints.Infinity,
            )
            val placeables = measurables.map { it.measure(childConstraints) }
            val sizes = placeables.map { IntSize(it.width, it.height) }
            val placement = placeMapControls(sizes, maxHeightPx = maxHeightPx, spacingPx = spacingPx)
            val width = placement.width.coerceIn(layoutConstraints.minWidth, layoutConstraints.maxWidth)
            val height = placement.height.coerceIn(layoutConstraints.minHeight, layoutConstraints.maxHeight)
            val xShift = width - placement.width
            layout(width, height) {
                placeables.forEachIndexed { index, placeable ->
                    val pos = placement.positions[index]
                    placeable.placeRelative(pos.x + xShift, pos.y)
                }
            }
        }
    }
}

/**
 * Single floor / All floors with a collapsible popover. The resting control is a compact pill;
 * tapping it opens a popup with a segmented mode switch and (when stacking) a spread slider.
 * The popup auto-dismisses on floor change, Back press, or outside tap.
 */
@Composable
private fun LayersControl(
    rail: List<RailFloor>,
    activeFloor: Int,
    mode: CutawayMode,
    explode: Float,
    lang: Lang,
    onMode: (CutawayMode) -> Unit,
    onExplode: (Float) -> Unit,
    modifier: Modifier = Modifier,
    compact: Boolean = false,
    maxPopupWidthDp: Float? = null,
) {
    val stack = mode == CutawayMode.Stack
    val storeys = FloorRailModel.stackStoreys(rail, activeFloor)
    val limit = FloorRailModel.explodeMax(storeys)
    val drawn = FloorRailModel.effectiveExplode(explode, mode, storeys)
    var open by remember { mutableStateOf(false) }

    LaunchedEffect(activeFloor) { open = false }

    Column(modifier, horizontalAlignment = Alignment.End, verticalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
        Box {
            Row(
                Modifier
                    .testTag("layers-toggle")
                    .defaultMinSize(minWidth = SnSpace.hit + SnSpace.s1, minHeight = SnSpace.hit + SnSpace.s1)
                    .material(RoundedCornerShape(SnRadius.md))
                    .clickable(role = Role.Button) { open = !open }
                    .semantics {
                        contentDescription = "${Str.floorLayers.get(lang)}: ${(if (stack) Str.allFloors else Str.singleFloor).get(lang)}"
                        stateDescription = if (stack) "${"%.1f".format(java.util.Locale.US, drawn)}×" else Str.singleFloor.get(lang)
                    }
                    .padding(horizontal = if (compact) SnSpace.s1 else SnSpace.s2),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(SnSpace.s1, Alignment.CenterHorizontally),
            ) {
                SnIcon(SnIcons.layers, SnColor.ink, size = 18.sp)
                if (!compact) {
                    Text(
                        if (stack) "${"%.1f".format(java.util.Locale.US, drawn)}×" else Str.singleFloor.get(lang),
                        style = SnText.micro, color = SnColor.ink, maxLines = 1,
                    )
                }
            }
            if (open) {
                val popupDensity = LocalDensity.current
                val popupOffsetY = with(popupDensity) {
                    (SnSpace.hit + SnSpace.s1 + SnSpace.s2).roundToPx()
                }
                val popupWidth = layersPopupWidthDp(popupDensity.fontScale, maxPopupWidthDp).dp
                androidx.compose.ui.window.Popup(
                    alignment = Alignment.TopEnd,
                    offset = androidx.compose.ui.unit.IntOffset(0, popupOffsetY),
                    onDismissRequest = { open = false },
                    properties = androidx.compose.ui.window.PopupProperties(focusable = true),
                ) {
                    Column(
                        Modifier
                            .testTag("layers-popup")
                            .width(popupWidth)
                            .material(RoundedCornerShape(SnRadius.md))
                            .padding(horizontal = SnSpace.s3, vertical = SnSpace.s2),
                        verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
                    ) {
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(SnRadius.sm))
                                .background(SnColor.fillPress)
                                .selectableGroup(),
                            horizontalArrangement = Arrangement.SpaceEvenly,
                        ) {
                            val opts = listOf(CutawayMode.SingleFloor to Str.singleFloor, CutawayMode.Stack to Str.allFloors)
                            for ((m, str) in opts) {
                                val selected = mode == m
                                Box(
                                    modifier = Modifier
                                        .testTag(if (m == CutawayMode.SingleFloor) "layers-mode-single" else "layers-mode-stack")
                                        .weight(1f)
                                        .defaultMinSize(minHeight = SnSpace.hit)
                                        .selectable(selected = selected, role = Role.Tab) {
                                            onMode(m)
                                            if (m == CutawayMode.SingleFloor) open = false
                                        }
                                        .then(if (selected) Modifier.background(SnColor.surface, RoundedCornerShape(SnRadius.sm)) else Modifier)
                                        .padding(horizontal = SnSpace.s2, vertical = SnSpace.s1),
                                    contentAlignment = Alignment.Center,
                                ) {
                                    Text(
                                        str.get(lang),
                                        style = SnText.caption,
                                        color = if (selected) SnColor.ink else SnColor.ink2,
                                        maxLines = 1,
                                        softWrap = false,
                                        autoSize = layersTabAutoSize,
                                        overflow = TextOverflow.Ellipsis,
                                        textAlign = androidx.compose.ui.text.style.TextAlign.Center,
                                    )
                                }
                            }
                        }
                        if (stack) {
                            Column(
                                Modifier.testTag("layers-spread"),
                                verticalArrangement = Arrangement.spacedBy(2.dp),
                            ) {
                                Text("${Str.explode.get(lang)}  ${"%.1f".format(java.util.Locale.US, drawn)}×", style = SnText.caption, color = SnColor.ink2)
                                Slider(
                                    value = explode.coerceIn(1f, FloorRailModel.EXPLODE_MAX_SHORT),
                                    onValueChange = onExplode,
                                    valueRange = 1f..FloorRailModel.EXPLODE_MAX_SHORT,
                                    modifier = Modifier.height(32.dp).semantics { contentDescription = Str.explode.get(lang) },
                                    colors = SliderDefaults.colors(thumbColor = SnColor.surface, activeTrackColor = SnColor.brand, inactiveTrackColor = SnColor.fillPress),
                                )
                                if (explode > limit + 0.01f) {
                                    val k = "%.2f".format(java.util.Locale.US, limit).trimEnd('0').trimEnd('.')
                                    Text(
                                        Str.explodeLimited(storeys, k).get(lang),
                                        style = SnText.caption,
                                        color = SnColor.ink2,
                                        modifier = Modifier.testTag("layers-hint").semantics { liveRegion = LiveRegionMode.Polite },
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/** Reports this element's bounds in the root (the window: the app draws edge to edge) to [report] under [name] as it moves, and null once it leaves. */
@Composable
private fun Modifier.obstacle(name: String, report: (String, FloatArray?) -> Unit): Modifier {
    DisposableEffect(name) { onDispose { report(name, null) } }
    return onGloballyPositioned { val b = it.boundsInRoot(); report(name, floatArrayOf(b.left, b.top, b.right, b.bottom)) }
}

private val signAutoSize = TextAutoSize.StepBased(minFontSize = 8.sp, maxFontSize = SnText.sign.fontSize, stepSize = 0.5.sp)
private val layersTabAutoSize = TextAutoSize.StepBased(minFontSize = 9.sp, maxFontSize = SnText.caption.fontSize, stepSize = 0.5.sp)

/**
 * Floor switcher (`FloorRail.tsx`): top storey first; the one in view is an ink tag; storeys the
 * route touches carry a route-blue bar. Up to six storeys it shows them all at natural height.
 * A taller station renders all storeys in a bounded vertical scroll viewport (`5.5` rows tall so
 * a half-row peek signals scrollability) with top/bottom edge fades, off-screen route/result cues,
 * a bracket over the storeys "All floors" stacks, and a pinned button to every floor in a grouped
 * sheet ([FloorRailModel]).
 * While [navigating] it collapses to a single current-floor chip (tap to expand); picking a floor
 * collapses it again.
 */
@Composable
fun FloorRail(
    floors: List<FloorGroup>,
    rail: List<RailFloor>,
    activeFloor: Int,
    routeFloors: Set<Int>,
    counts: Map<Int, Int>,
    stacked: Set<Int>,
    lang: Lang,
    onFloor: (Int) -> Unit,
    modifier: Modifier = Modifier,
    navigating: Boolean = false,
    hereFloor: Int? = null,
    /** True when limited vertical space collapses the rail to its compact chip and opens [AllFloorsSheet] on tap. */
    compact: Boolean = false,
) {
    if (rail.isEmpty() || floors.isEmpty()) return
    val activePosition = rail.indexOfFirst { it.index == activeFloor }.coerceAtLeast(0)
    // Entering or leaving active navigation or space-constrained compact mode collapses the inline rail.
    var expanded by remember(navigating, compact) { mutableStateOf(false) }
    var gridOpen by remember(navigating) { mutableStateOf(false) }
    val haptics = LocalHapticFeedback.current
    val density = LocalDensity.current
    val context = LocalContext.current
    val reducedMotion = remember(context) {
        try {
            Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
        } catch (_: Throwable) {
            false
        }
    }

    val showCompactChip = rail.size > 1 && (compact || (navigating && !expanded))
    if (showCompactChip) {
        val idx = activeFloor.coerceIn(0, floors.lastIndex)
        val name = floors[idx].shortName
        val onRoute = idx in routeFloors
        val activeCount = counts[idx] ?: 0
        Box(
            modifier
                .testTag("nav.floorChip")
                .material(RoundedCornerShape(SnRadius.rail)),
        ) {
            RailPointerBarrier(Modifier.matchParentSize())
            Box(
                Modifier
                    .padding(SnSpace.s1)
                    .size(width = 48.dp, height = SnSpace.hit)
                    .clip(RoundedCornerShape(SnRadius.md))
                    .clickable(role = Role.Button) {
                        if (compact) gridOpen = true else expanded = true
                    }
                    .background(SnColor.ink)
                    .semantics {
                        contentDescription = listOfNotNull(
                            "${Str.floor.get(lang)} $name",
                            Str.expandFloors.get(lang),
                            activeCount.takeIf { it > 0 }?.toString(),
                        ).joinToString(", ")
                    },
                contentAlignment = Alignment.Center,
            ) {
                Text(name, style = SnText.sign, color = SnColor.onAccent, maxLines = 1, autoSize = signAutoSize, modifier = Modifier.padding(horizontal = 8.dp))
                if (idx == hereFloor) HereDot(onInk = true, modifier = Modifier.align(Alignment.CenterStart))
                if (onRoute) {
                    Box(
                        Modifier
                            .align(Alignment.CenterEnd)
                            .padding(end = 3.dp)
                            .size(width = 3.dp, height = 18.dp)
                            .clip(CircleShape)
                            .background(SnColor.surface),
                    )
                }
                if (activeCount > 0) CountBadge(activeCount, Modifier.align(Alignment.TopEnd))
            }
        }
    } else {
        val scrollable = FloorRailModel.isScrollable(rail.size)

        Box(
            modifier
                .testTag("floor-rail")
                .material(RoundedCornerShape(SnRadius.rail)),
        ) {
            RailPointerBarrier(Modifier.matchParentSize())
            Column(
                Modifier
                    .padding(SnSpace.s1)
                    .semantics { contentDescription = Str.floors.get(lang) }
                    .selectableGroup(),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
            if (scrollable) {
                val viewportHeight = SnSpace.hit * FloorRailModel.RAIL_VISIBLE_ROWS
                val rowHeightPx = with(density) { SnSpace.hit.toPx() }
                val viewportHeightPx = with(density) { viewportHeight.toPx() }
                val scrollState = rememberScrollState()
                var programmaticScroll by remember { mutableStateOf(false) }
                var hasInitialScrolled by remember(rail.size) { mutableStateOf(false) }

                LaunchedEffect(activeFloor, rail.size, expanded) {
                    snapshotFlow { scrollState.maxValue }.first { it < Int.MAX_VALUE }
                    val target = FloorRailModel.centeredScrollOffset(activePosition, rail.size, rowHeightPx, viewportHeightPx)
                        .roundToInt()
                        .coerceIn(0, scrollState.maxValue)
                    programmaticScroll = true
                    try {
                        if (!hasInitialScrolled || reducedMotion) {
                            scrollState.scrollTo(target)
                        } else {
                            scrollState.animateScrollTo(target)
                        }
                        hasInitialScrolled = true
                    } finally {
                        programmaticScroll = false
                    }
                }

                LaunchedEffect(scrollState, rail.size, rowHeightPx) {
                    var lastRow: Int? = null
                    snapshotFlow {
                        FloorRailModel.scrollRowTick(scrollState.value.toFloat(), rowHeightPx, rail.size)
                    }
                        .distinctUntilChanged()
                        .collect { row ->
                            if (lastRow != null && scrollState.isScrollInProgress && !programmaticScroll) {
                                haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            }
                            lastRow = row
                        }
                }

                val cues by remember(rail, routeFloors, counts, viewportHeightPx, rowHeightPx) {
                    derivedStateOf {
                        FloorRailModel.scrollCues(
                            floors = rail,
                            scrollOffset = scrollState.value.toFloat(),
                            viewportHeight = viewportHeightPx,
                            rowHeight = rowHeightPx,
                            routeFloors = routeFloors,
                            counts = counts,
                        )
                    }
                }

                Box(Modifier.width(48.dp).height(viewportHeight)) {
                    Column(
                        Modifier
                            .fillMaxSize()
                            .testTag("rail-scroll-list")
                            .verticalScroll(scrollState),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        for (entry in rail) {
                            val index = entry.index
                            RailCell(
                                name = floors[index].shortName,
                                active = index == activeFloor,
                                onRoute = index in routeFloors,
                                isHere = index == hereFloor,
                                count = counts[index] ?: 0,
                                stacked = index in stacked,
                                lang = lang,
                            ) {
                                haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                expanded = false
                                onFloor(index)
                            }
                        }
                    }
                    if (cues.canScrollUp) {
                        Box(
                            Modifier
                                .align(Alignment.TopCenter)
                                .fillMaxWidth()
                                .height(18.dp)
                                .background(Brush.verticalGradient(listOf(SnColor.material, SnColor.material.copy(alpha = 0f)))),
                        )
                    }
                    if (cues.canScrollDown) {
                        Box(
                            Modifier
                                .align(Alignment.BottomCenter)
                                .fillMaxWidth()
                                .height(18.dp)
                                .background(Brush.verticalGradient(listOf(SnColor.material.copy(alpha = 0f), SnColor.material))),
                        )
                    }
                    if (cues.routeAbove || cues.countAbove > 0) {
                        OffscreenEdgeCue(
                            above = true,
                            route = cues.routeAbove,
                            count = cues.countAbove,
                            lang = lang,
                            modifier = Modifier.align(Alignment.TopCenter),
                        )
                    }
                    if (cues.routeBelow || cues.countBelow > 0) {
                        OffscreenEdgeCue(
                            above = false,
                            route = cues.routeBelow,
                            count = cues.countBelow,
                            lang = lang,
                            modifier = Modifier.align(Alignment.BottomCenter),
                        )
                    }
                }
                Box(
                    Modifier
                        .padding(vertical = 3.dp)
                        .width(32.dp)
                        .height(1.dp)
                        .background(SnColor.hairline),
                )
                Box(
                    Modifier
                        .testTag("rail-all-floors")
                        .size(width = 48.dp, height = 36.dp)
                        .clip(RoundedCornerShape(SnRadius.sm))
                        .clickable(role = Role.Button) { gridOpen = true }
                        .semantics { contentDescription = Str.allFloorsOpen.get(lang) },
                    contentAlignment = Alignment.Center,
                ) { SnIcon(SnIcons.floorGrid, SnColor.ink2, size = 16.sp) }
            } else {
                for (entry in rail) {
                    val index = entry.index
                    RailCell(
                        name = floors[index].shortName,
                        active = index == activeFloor,
                        onRoute = index in routeFloors,
                        isHere = index == hereFloor,
                        count = counts[index] ?: 0,
                        stacked = false,
                        lang = lang,
                    ) {
                        haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                        expanded = false
                        onFloor(index)
                    }
                }
                }
            }
        }
    }
    if (gridOpen) {
        AllFloorsSheet(floors, rail, activeFloor, routeFloors, hereFloor, counts, stacked, lang, onDismiss = { gridOpen = false }) {
            expanded = false
            gridOpen = false
            onFloor(it)
        }
    }
}

/**
 * Background sibling barrier behind interactive rail content that consumes stray touches/drags on
 * rail padding or dividers on [PointerEventPass.Main] so they never bleed through to the underlying
 * map surface, without sitting as an ancestor of clickable/selectable cells (where consuming on
 * [PointerEventPass.Final] would cancel taps when touch hardware emits sub-slop MOVE frames).
 */
@Composable
private fun RailPointerBarrier(modifier: Modifier = Modifier) {
    Box(
        modifier.pointerInput(Unit) {
            awaitPointerEventScope {
                while (true) {
                    val event = awaitPointerEvent(PointerEventPass.Main)
                    for (change in event.changes) {
                        change.consume()
                    }
                }
            }
        },
    )
}

/** Compact edge cue signaling route floors or category results scrolled off the visible rail window. */
@Composable
private fun OffscreenEdgeCue(
    above: Boolean,
    route: Boolean,
    count: Int,
    lang: Lang,
    modifier: Modifier = Modifier,
) {
    val label = listOfNotNull(
        (if (above) Str.floorsAbove else Str.floorsBelow).get(lang),
        Str.onRoute.get(lang).takeIf { route },
        count.takeIf { it > 0 }?.toString(),
    ).joinToString(", ")
    Row(
        modifier
            .testTag(if (above) "rail-offscreen-above" else "rail-offscreen-below")
            .padding(top = if (above) 2.dp else 0.dp, bottom = if (above) 0.dp else 2.dp)
            .semantics { contentDescription = label },
        horizontalArrangement = Arrangement.spacedBy(3.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (route) {
            Box(
                Modifier
                    .testTag(if (above) "rail-offscreen-above-route" else "rail-offscreen-below-route")
                    .size(width = 16.dp, height = 3.dp)
                    .clip(CircleShape)
                    .background(SnColor.route),
            )
        }
        if (count > 0) {
            Box(
                Modifier
                    .size(6.dp)
                    .clip(CircleShape)
                    .background(SnColor.dest),
            )
        }
    }
}

@Composable
private fun RailCell(
    name: String,
    active: Boolean,
    onRoute: Boolean,
    isHere: Boolean,
    count: Int,
    stacked: Boolean,
    lang: Lang,
    onClick: () -> Unit,
) {
    val label = listOfNotNull(
        "${Str.floor.get(lang)} $name",
        Str.youAreHere.get(lang).takeIf { isHere },
        Str.onRoute.get(lang).takeIf { onRoute },
        Str.stackedFloors.get(lang).takeIf { stacked },
        count.takeIf { it > 0 }?.toString(),
    ).joinToString(", ")
    Box(
        Modifier
            .testTag("rail-floor-$name")
            .size(width = 48.dp, height = SnSpace.hit)
            .clip(RoundedCornerShape(SnRadius.md))
            .selectable(selected = active, role = Role.Tab, onClick = onClick)
            .background(if (active) SnColor.ink else Color.Transparent)
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        if (stacked) {
            // "All floors" stacks this storey: a bracket down the rail's leading edge.
            Box(Modifier.align(Alignment.CenterStart).padding(start = 1.dp).size(width = 2.5.dp, height = SnSpace.hit).background(SnColor.ink2.copy(alpha = 0.55f)))
        }
        if (isHere) HereDot(onInk = active, modifier = Modifier.align(Alignment.CenterStart))
        Text(name, style = SnText.sign, color = if (active) SnColor.onAccent else SnColor.ink, maxLines = 1, autoSize = signAutoSize, modifier = Modifier.padding(horizontal = 8.dp))
        if (onRoute) RouteBar(active, Modifier.align(Alignment.CenterEnd))
        if (count > 0) CountBadge(count, Modifier.align(Alignment.TopEnd))
    }
}

/** Crisp subtle blue location dot marking the user's current floor on the floor rail. */
@Composable
private fun HereDot(onInk: Boolean, modifier: Modifier = Modifier) {
    Box(
        modifier
            .padding(start = 4.dp)
            .size(8.dp)
            .clip(CircleShape)
            .background(if (onInk) SnColor.ink else SnColor.surface)
            .padding(1.dp)
            .clip(CircleShape)
            .background(SnColor.route),
    )
}

@Composable
private fun RouteBar(onInk: Boolean, modifier: Modifier = Modifier) {
    Box(
        modifier
            .padding(end = 3.dp)
            .size(width = 3.dp, height = 18.dp)
            .clip(CircleShape)
            .background(if (onInk) SnColor.surface else SnColor.route),
    )
}

@Composable
private fun CountBadge(count: Int, modifier: Modifier = Modifier) {
    Box(
        modifier
            .defaultMinSize(minWidth = 16.dp, minHeight = 16.dp)
            .clip(CircleShape)
            .background(SnColor.dest)
            .padding(horizontal = 4.dp),
        contentAlignment = Alignment.Center,
    ) { Text(count.toString(), style = SnText.micro.copy(fontSize = 10.sp, lineHeight = 12.sp), color = SnColor.onAccent) }
}

/** Every floor of a tall station in one grouped grid, one tap from the scrollable rail. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun AllFloorsSheet(
    floors: List<FloorGroup>,
    rail: List<RailFloor>,
    activeFloor: Int,
    routeFloors: Set<Int>,
    hereFloor: Int?,
    counts: Map<Int, Int>,
    stacked: Set<Int>,
    lang: Lang,
    onDismiss: () -> Unit,
    onPick: (Int) -> Unit,
) {
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        shape = RoundedCornerShape(topStart = SnRadius.sheet, topEnd = SnRadius.sheet),
        containerColor = SnColor.paper,
        contentColor = SnColor.ink,
        tonalElevation = 0.dp,
        scrimColor = SnColor.dim,
        dragHandle = { GrabberBar(Modifier.padding(top = SnSheet.grabberTop, bottom = SnSheet.grabberTop)) },
    ) {
        Column(
            Modifier
                .testTag("all-floors-sheet")
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = SnSpace.gutter)
                .padding(bottom = SnSpace.s6),
            verticalArrangement = Arrangement.spacedBy(SnSpace.s3),
        ) {
            Text(Str.allFloorsOpen.get(lang), style = SnText.headline, color = SnColor.ink, modifier = Modifier.semantics { heading() })
            for ((key, group) in FloorRailModel.floorGroups(rail)) {
                val title = when (key) {
                    FloorGroupKey.Above -> Str.floorsGroupAbove
                    FloorGroupKey.Ground -> Str.floorsGroupGround
                    FloorGroupKey.Below -> Str.floorsGroupBelow
                }.get(lang)
                Text(title, style = SnText.caption, color = SnColor.ink2, modifier = Modifier.semantics { heading() })
                for (row in group.chunked(4)) {
                    Row(horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
                        for (floor in row) {
                            val index = floor.index
                            val active = index == activeFloor
                            val name = floors[index].shortName
                            val count = counts[index] ?: 0
                            Box(
                                Modifier
                                    .testTag("grid-floor-$name")
                                    .weight(1f)
                                    .height(SnSpace.hit)
                                    .clip(RoundedCornerShape(SnRadius.sm))
                                    .background(if (active) SnColor.ink else SnColor.fill)
                                    .selectable(selected = active, role = Role.Tab) { onPick(index) }
                                    .semantics {
                                        contentDescription = listOfNotNull(
                                            "${Str.floor.get(lang)} $name",
                                            Str.youAreHere.get(lang).takeIf { index == hereFloor },
                                            Str.onRoute.get(lang).takeIf { index in routeFloors },
                                            Str.stackedFloors.get(lang).takeIf { index in stacked },
                                            count.takeIf { it > 0 }?.toString(),
                                        ).joinToString(", ")
                                    },
                                contentAlignment = Alignment.Center,
                            ) {
                                if (index == hereFloor) HereDot(onInk = active, modifier = Modifier.align(Alignment.CenterStart))
                                Text(name, style = SnText.sign, color = if (active) SnColor.onAccent else SnColor.ink, maxLines = 1, autoSize = signAutoSize)
                                if (index in routeFloors) RouteBar(active, Modifier.align(Alignment.CenterEnd))
                                if (count > 0) CountBadge(count, Modifier.align(Alignment.TopEnd))
                            }
                        }
                        // Keep a short last row on the grid's columns.
                        repeat(4 - row.size) { Spacer(Modifier.weight(1f)) }
                    }
                }
            }
        }
    }
}

/** The prompt shown while the next tap moves the demo traveller, or while confirming a map-picked endpoint. */
@Composable
fun PromptBar(
    text: String,
    cancel: String,
    onCancel: () -> Unit,
    modifier: Modifier = Modifier,
    confirm: String? = null,
    onConfirm: (() -> Unit)? = null,
) {
    if (confirm != null && onConfirm != null) {
        Column(
            modifier.fillMaxWidth().material(RoundedCornerShape(SnRadius.md)).padding(horizontal = SnSpace.s3, vertical = SnSpace.s2),
            verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
        ) {
            Text(text, style = SnText.callout, color = SnColor.ink)
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
                SnButton(cancel, ButtonKind.Soft, Modifier.weight(1f), small = true, onClick = onCancel)
                SnButton(confirm, ButtonKind.Primary, Modifier.weight(1f), small = true, onClick = onConfirm)
            }
        }
    } else {
        Row(
            modifier.fillMaxWidth().material(RoundedCornerShape(SnRadius.md)).padding(start = SnSpace.s4, end = SnSpace.s1),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
        ) {
            Text(text, style = SnText.callout, color = SnColor.ink, modifier = Modifier.weight(1f).padding(vertical = 10.dp))
            SnButton(cancel, ButtonKind.Soft, small = true, onClick = onCancel)
        }
    }
}

/** Fixed centre-pin crosshair drawn over the centre of the free map area during map-pick mode. */
@Composable
fun MapPickCrosshair(slot: RouteEndpointSlot, modifier: Modifier = Modifier) {
    val accent = if (slot == RouteEndpointSlot.Origin) SnColor.route else SnColor.brand
    Canvas(modifier.size(48.dp)) {
        val cx = size.width / 2f
        val cy = size.height / 2f
        val gap = 6.dp.toPx()
        val arm = 14.dp.toPx()
        // Subtle light halo under crosshair lines so it reads on both light floor and dark structures.
        val haloWidth = 3.dp.toPx()
        val lineWidth = 1.5.dp.toPx()
        for ((color, width) in listOf(SnColor.surface.copy(alpha = 0.85f) to haloWidth, SnColor.ink.copy(alpha = 0.55f) to lineWidth)) {
            drawLine(color, Offset(cx - arm, cy), Offset(cx - gap, cy), strokeWidth = width, cap = StrokeCap.Round)
            drawLine(color, Offset(cx + gap, cy), Offset(cx + arm, cy), strokeWidth = width, cap = StrokeCap.Round)
            drawLine(color, Offset(cx, cy + gap), Offset(cx, cy + arm), strokeWidth = width, cap = StrokeCap.Round)
        }
        // Target point at exact centre (cx, cy).
        drawCircle(SnColor.surface, radius = 5.dp.toPx(), center = Offset(cx, cy))
        drawCircle(accent, radius = 3.5.dp.toPx(), center = Offset(cx, cy))
        // Elevated pin head pointing directly at (cx, cy).
        val headY = cy - 14.dp.toPx()
        drawLine(SnColor.surface, Offset(cx, cy - 3.dp.toPx()), Offset(cx, headY + 5.dp.toPx()), strokeWidth = 4.dp.toPx(), cap = StrokeCap.Round)
        drawLine(accent, Offset(cx, cy - 3.dp.toPx()), Offset(cx, headY + 5.dp.toPx()), strokeWidth = 2.dp.toPx(), cap = StrokeCap.Round)
        drawCircle(SnColor.ink.copy(alpha = 0.22f), radius = 8.dp.toPx(), center = Offset(cx, headY + 1.5.dp.toPx()))
        drawCircle(accent, radius = 7.5.dp.toPx(), center = Offset(cx, headY))
        drawCircle(SnColor.surface, radius = 7.5.dp.toPx(), center = Offset(cx, headY), style = Stroke(width = 2.dp.toPx()))
        drawCircle(SnColor.surface, radius = 2.5.dp.toPx(), center = Offset(cx, headY))
    }
}

@Composable
fun ErrorBanner(text: String, modifier: Modifier = Modifier) {
    Text(
        text,
        style = SnText.caption,
        color = SnColor.dangerInk,
        modifier = modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(SnRadius.md))
            .background(SnColor.dangerSoft)
            .padding(SnSpace.s3)
            .semantics { liveRegion = LiveRegionMode.Polite },
    )
}

/** Shown until the first station is open. */
@Composable
fun LoadingPill(text: String, modifier: Modifier = Modifier) {
    Column(
        modifier.material(RoundedCornerShape(SnRadius.md)).padding(SnSpace.s3).semantics(mergeDescendants = true) {},
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
    ) {
        CircularProgressIndicator(Modifier.size(20.dp), color = SnColor.ink3, strokeWidth = 2.dp, trackColor = Color.Transparent)
        Text(text, style = SnText.caption, color = SnColor.ink3)
    }
}

/**
 * Visually-hidden live-region announcer for turn-by-turn guidance cues when TalkBack is active
 * and Android TTS is suppressed, ensuring every turn prompt is spoken once with zero TTS collision.
 */
@Composable
fun ScreenReaderCueAnnouncer(cue: ScreenReaderCue?, modifier: Modifier = Modifier) {
    if (cue == null || cue.text.isBlank()) return
    val mode = if (cue.priority == AnnouncePriority.ASSERTIVE) LiveRegionMode.Assertive else LiveRegionMode.Polite
    key(cue.id) {
        Box(
            modifier
                .size(1.dp)
                .testTag("nav.cue.announcer")
                .semantics {
                    liveRegion = mode
                    contentDescription = cue.text
                },
        )
    }
}

/** A short-lived message pill, also read out by TalkBack, with an optional action chip (e.g. 5 s Undo). */
@Composable
fun ToastPill(
    toast: Toast,
    lang: Lang,
    onDone: (Int) -> Unit,
    modifier: Modifier = Modifier,
    onAction: ((ToastAction) -> Unit)? = null,
) {
    LaunchedEffect(toast.id) {
        delay(toast.durationMs)
        onDone(toast.id)
    }
    val actionLabel = toast.actionLabel
    val action = toast.action
    if (actionLabel != null && action != null && onAction != null) {
        Row(
            modifier = modifier
                .clip(CircleShape)
                .background(SnColor.ink.copy(alpha = 0.90f))
                .padding(start = SnSpace.s4, end = SnSpace.s2, top = 6.dp, bottom = 6.dp)
                .testTag("toast.pill")
                .semantics { liveRegion = LiveRegionMode.Polite },
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
        ) {
            Text(
                toast.text.get(lang),
                style = SnText.callout,
                color = SnColor.onAccent,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f, fill = false),
            )
            Box(
                modifier = Modifier
                    .clickable(role = Role.Button) {
                        onAction(action)
                        onDone(toast.id)
                    }
                    .minimumInteractiveComponentSize()
                    .clip(CircleShape)
                    .background(SnColor.onAccent.copy(alpha = 0.18f))
                    .padding(horizontal = SnSpace.s3, vertical = 6.dp)
                    .testTag("toast.action"),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    actionLabel.get(lang),
                    style = SnText.callout.copy(fontWeight = FontWeight.Bold),
                    color = SnColor.onAccent,
                    maxLines = 1,
                )
            }
        }
    } else {
        Text(
            toast.text.get(lang),
            style = SnText.callout,
            color = SnColor.onAccent,
            modifier = modifier
                .clip(CircleShape)
                .background(SnColor.ink.copy(alpha = 0.88f))
                .padding(horizontal = SnSpace.s4, vertical = 10.dp)
                .testTag("toast.pill")
                .semantics { liveRegion = LiveRegionMode.Polite },
        )
    }
}

/**
 * Compact, opt-in HUD pill rendered ONLY while field trace recording is actively ON.
 * Shows a pulsing red indicator + tabular-figures monotonic clock (`REC MM:SS.t` at 10 Hz
 * for screen-recording frame sync), a `Mark` checkpoint button with count badge, and a Stop action.
 */
@Composable
fun FieldTraceHudPill(
    startedMonotonicMs: Long,
    markCount: Int,
    lang: Lang,
    onMark: () -> Unit,
    onStop: () -> Unit,
    onSnapshotPoll: () -> Unit,
    onObstacle: (String, FloatArray?) -> Unit,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    val reducedMotion = remember(context) {
        try {
            Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
        } catch (_: Throwable) {
            false
        }
    }
    var elapsedMs by remember(startedMonotonicMs) {
        mutableLongStateOf((SystemClock.elapsedRealtime() - startedMonotonicMs).coerceAtLeast(0L))
    }

    LaunchedEffect(startedMonotonicMs) {
        var tick = 0
        while (true) {
            elapsedMs = (SystemClock.elapsedRealtime() - startedMonotonicMs).coerceAtLeast(0L)
            if (tick % 5 == 0) {
                onSnapshotPoll()
            }
            tick++
            delay(100L)
        }
    }

    val dotAlpha = if (reducedMotion) {
        1f
    } else {
        val phase = ((elapsedMs % 1000L).toFloat() / 1000f)
        if (phase < 0.5f) 1f - phase * 1.2f else 0.4f + (phase - 0.5f) * 1.2f
    }
    val clockText = FieldTraceRecorder.formatRecClock(elapsedMs)
    val markLabel = if (markCount > 0) "${Str.fieldTraceMark.get(lang)} ($markCount)" else Str.fieldTraceMark.get(lang)

    Row(
        modifier = modifier
            .obstacle("field_trace", onObstacle)
            .material(RoundedCornerShape(SnRadius.lg))
            .padding(horizontal = SnSpace.s2, vertical = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(SnSpace.s1),
    ) {
        Row(
            modifier = Modifier
                .testTag("fieldTrace.recPill")
                .padding(start = SnSpace.s2, end = SnSpace.s1)
                .semantics(mergeDescendants = true) {
                    contentDescription = "${Str.fieldTraceRecordingLabel.get(lang)} $clockText"
                },
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Box(
                Modifier
                    .size(8.dp)
                    .graphicsLayer { alpha = dotAlpha }
                    .clip(CircleShape)
                    .background(SnColor.danger),
            )
            Text(
                clockText,
                style = SnText.sign.copy(fontFeatureSettings = "tnum"),
                color = SnColor.ink,
                maxLines = 1,
            )
        }
        Box(
            modifier = Modifier
                .weight(1f, fill = false)
                .testTag("fieldTrace.markButton")
                .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                .clip(RoundedCornerShape(SnRadius.md))
                .clickable(role = Role.Button, onClick = onMark)
                .padding(horizontal = SnSpace.s2, vertical = SnSpace.s1),
            contentAlignment = Alignment.Center,
        ) {
            Box(
                modifier = Modifier
                    .clip(CircleShape)
                    .background(SnColor.brandSoft)
                    .padding(horizontal = SnSpace.s3, vertical = 6.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    markLabel,
                    style = SnText.caption.copy(fontWeight = FontWeight.Bold, fontFeatureSettings = "tnum"),
                    color = SnColor.brandInk,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        Box(
            modifier = Modifier
                .testTag("fieldTrace.stopButton")
                .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                .clip(RoundedCornerShape(SnRadius.md))
                .clickable(role = Role.Button, onClick = onStop)
                .semantics { contentDescription = Str.fieldTraceStop.get(lang) },
            contentAlignment = Alignment.Center,
        ) {
            Box(
                modifier = Modifier
                    .size(30.dp)
                    .clip(CircleShape)
                    .background(SnColor.dangerSoft),
                contentAlignment = Alignment.Center,
            ) {
                SnIcon(SnIcons.stop, SnColor.danger, size = 14.sp)
            }
        }
    }
}
