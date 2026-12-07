package dev.kanizu.nav.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.kanizu.nav.core.FloorGroup
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.TransitionState
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.state.Format
import dev.kanizu.nav.state.Phase
import dev.kanizu.nav.state.RouteEndpointSlot
import dev.kanizu.nav.state.Toast
import dev.kanizu.nav.state.UiState
import kotlinx.coroutines.delay

/** The top of the screen: menu and search field, or menu and the step under way while navigating. */
@Composable
fun TopChrome(state: UiState, onMenu: () -> Unit, onSearch: () -> Unit, modifier: Modifier = Modifier) {
    val lang = state.lang
    Row(modifier, verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
        // The menu stays beside the banner while navigating: the demo walk's pause and resume live in it.
        SnIconButton(SnIcons.menu, Str.menu.get(lang), Modifier.material(CircleShape), onMenu)
        val nav = state.phase as? Phase.Navigating
        if (nav != null) {
            NavBanner(nav, lang, Modifier.weight(1f))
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
fun NavBanner(nav: Phase.Navigating, lang: Lang, modifier: Modifier = Modifier) {
    val state = nav.nav
    val banner = state?.banner
    val transition = state?.transition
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
    Row(
        modifier
            .testTag("nav.banner")
            .softShadow(shape, SnShadow.banner)
            .clip(shape)
            .background(bgColor)
            .padding(horizontal = SnSpace.s3, vertical = SnSpace.s3)
            .semantics(mergeDescendants = true) {},
        horizontalArrangement = Arrangement.spacedBy(SnSpace.s3),
        verticalAlignment = Alignment.Top,
    ) {
        if (banner != null) {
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
                banner.countdownM?.let { meters ->
                    val countdownText = when {
                        meters == 0 -> Str.navNow.get(lang)
                        banner.approximate -> "~${Format.metres(meters.toDouble())}"
                        else -> Format.metres(meters.toDouble())
                    }
                    Text(
                        countdownText,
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
                val anchorJa = banner.anchorJa
                if (lang != Lang.Ja && !anchorJa.isNullOrBlank() && anchorJa != banner.primary.text) {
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
                if (transition != null) {
                    TransitionCueRow(transition, lang)
                }
            }
        } else {
            // Brief fallback when a fake session doesn't emit NavState.
            val steps = nav.plan.guidance?.steps.orEmpty()
            val idx = nav.progress?.stepIndex?.coerceIn(0, (steps.size - 1).coerceAtLeast(0)) ?: 0
            val step = steps.getOrNull(idx)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                if (nav.arrived) {
                    Text(Str.arrived.get(lang), style = SnText.title, color = SnColor.onAccent)
                    Text(nav.destination.label(lang), style = SnText.callout, color = SnColor.onAccent.copy(alpha = 0.9f))
                } else {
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
                }
            }
        }
    }
}

@Composable
private fun TransitionCueRow(transition: TransitionState, lang: Lang) {
    val wrongStopText = if (transition.stage == "wrong_stop" && transition.observedStop != null) {
        if (lang == Lang.Ja) {
            "${transition.observedStop.shortName}（途中階）· ${transition.to.shortName}まで乗ったまま"
        } else {
            "This is ${transition.observedStop.shortName} · stay on for ${transition.to.shortName}"
        }
    } else {
        "${transition.from.shortName} → ${transition.to.shortName}"
    }
    val doorHint = when (transition.door?.exit) {
        "rear" -> Str.doorRear.get(lang)
        "front" -> Str.doorFront.get(lang)
        "left" -> Str.doorLeft.get(lang)
        "right" -> Str.doorRight.get(lang)
        else -> null
    }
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
        if (transition.stops.isNotEmpty()) {
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                for (stop in transition.stops) {
                    val isTarget = stop == transition.to.shortName
                    val isObserved = stop == transition.observedStop?.shortName
                    val bg = when {
                        isTarget -> SnColor.onAccent
                        isObserved -> SnColor.danger
                        else -> SnColor.onAccent.copy(alpha = 0.16f)
                    }
                    val fg = if (isTarget) SnColor.ink else SnColor.onAccent
                    Text(
                        stop,
                        style = SnText.micro,
                        color = fg,
                        modifier = Modifier
                            .clip(RoundedCornerShape(SnRadius.xs))
                            .background(bg)
                            .padding(horizontal = 6.dp, vertical = 2.dp),
                    )
                }
            }
        }
    }
}

/** Floor rail, 2D/3D, and re-centre, floating at the trailing edge. */
@Composable
fun MapControls(
    floors: List<FloorGroup>,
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
    navigating: Boolean = false,
) {
    Column(modifier, verticalArrangement = Arrangement.spacedBy(SnSpace.s2), horizontalAlignment = Alignment.End) {
        FloorRail(floors, activeFloor, routeFloors, railFloors, navigating, lang, onFloor, Modifier.obstacle("rail", onObstacle))
        val control = RoundedCornerShape(SnRadius.md)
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
        if (showRecenter) {
            SnIconButton(SnIcons.headingUp, Str.recenter.get(lang), Modifier.obstacle("recenter", onObstacle).material(control), onRecenter)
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

/**
 * Floor switcher (`FloorRail.tsx`): every storey (or only [only]) always visible during browse,
 * collapsing to a single current-floor chip while actively navigating (tap to expand).
 */
@Composable
private fun FloorRail(
    floors: List<FloorGroup>,
    activeFloor: Int,
    routeFloors: Set<Int>,
    only: Set<Int>?,
    navigating: Boolean,
    lang: Lang,
    onFloor: (Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    var expanded by remember(navigating) { mutableStateOf(false) }
    val order = floors.indices.filter { only == null || it in only }.sortedByDescending { floors[it].zM }

    if (navigating && !expanded && floors.size > 1) {
        val idx = activeFloor.coerceIn(0, floors.lastIndex)
        val name = floors[idx].shortName
        val onRoute = idx in routeFloors
        Box(
            modifier
                .testTag("nav.floorChip")
                .material(RoundedCornerShape(SnRadius.rail))
                .padding(SnSpace.s1),
        ) {
            Box(
                Modifier
                    .size(width = 48.dp, height = SnSpace.hit)
                    .clip(RoundedCornerShape(SnRadius.md))
                    .clickable(role = Role.Button) { expanded = true }
                    .background(SnColor.ink)
                    .semantics { contentDescription = "${Str.floor.get(lang)} $name, ${Str.expandFloors.get(lang)}" },
                contentAlignment = Alignment.Center,
            ) {
                Text(name, style = SnText.sign, color = SnColor.onAccent, maxLines = 1, autoSize = signAutoSize, modifier = Modifier.padding(horizontal = 8.dp))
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
            }
        }
        return
    }

    Column(
        modifier
            .material(RoundedCornerShape(SnRadius.rail))
            .padding(SnSpace.s1)
            .semantics { contentDescription = Str.floors.get(lang) }
            .selectableGroup(),
    ) {
        for (index in order) {
            val active = index == activeFloor
            val onRoute = index in routeFloors
            val name = floors[index].shortName
            val label = listOfNotNull("${Str.floor.get(lang)} $name", Str.onRoute.get(lang).takeIf { onRoute }).joinToString(", ")
            Box(
                Modifier
                    .size(width = 48.dp, height = SnSpace.hit)
                    .clip(RoundedCornerShape(SnRadius.md))
                    .selectable(selected = active, role = Role.Tab) {
                        if (navigating) expanded = false
                        onFloor(index)
                    }
                    .background(if (active) SnColor.ink else Color.Transparent)
                    .semantics { contentDescription = label },
                contentAlignment = Alignment.Center,
            ) {
                Text(name, style = SnText.sign, color = if (active) SnColor.onAccent else SnColor.ink, maxLines = 1, autoSize = signAutoSize, modifier = Modifier.padding(horizontal = 8.dp))
                if (onRoute) {
                    Box(
                        Modifier
                            .align(Alignment.CenterEnd)
                            .padding(end = 3.dp)
                            .size(width = 3.dp, height = 18.dp)
                            .clip(CircleShape)
                            .background(if (active) SnColor.surface else SnColor.route),
                    )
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

/** A short-lived message pill, also read out by TalkBack. */
@Composable
fun ToastPill(toast: Toast, lang: Lang, onDone: (Int) -> Unit, modifier: Modifier = Modifier) {
    LaunchedEffect(toast.id) {
        delay(2200)
        onDone(toast.id)
    }
    Text(
        toast.text.get(lang),
        style = SnText.callout,
        color = SnColor.onAccent,
        modifier = modifier
            .clip(CircleShape)
            .background(SnColor.ink.copy(alpha = 0.88f))
            .padding(horizontal = SnSpace.s4, vertical = 10.dp)
            .semantics { liveRegion = LiveRegionMode.Polite },
    )
}
