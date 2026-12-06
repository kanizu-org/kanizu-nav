package dev.kanizu.nav.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.material3.minimumInteractiveComponentSize
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.kanizu.nav.core.L10n
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.core.RoutePlan
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.i18n.categoryLabel
import dev.kanizu.nav.state.Format
import dev.kanizu.nav.state.Phase
import dev.kanizu.nav.state.RouteEndpointSlot
import dev.kanizu.nav.state.RouteProfile

/** What a phase puts in the station sheet: it scrolls when the sheet is shorter than it. */
@Composable
private fun SheetContent(spacing: Dp, content: @Composable ColumnScope.() -> Unit) {
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(top = SnSpace.s4, bottom = SnSpace.s4),
        verticalArrangement = Arrangement.spacedBy(spacing),
        content = content,
    )
}

/** Name in the reading language, with the other language under it (bilingual type). */
@Composable
private fun BilingualTitle(name: L10n, lang: Lang, closeLabel: String? = null, onClose: (() -> Unit)? = null) {
    Row(Modifier.padding(horizontal = SnSpace.s4), verticalAlignment = Alignment.Top) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(name.get(lang), style = SnText.title, color = SnColor.ink, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.semantics { heading() })
            name.other(lang)?.let { Text(it, style = SnText.callout, color = SnColor.ink3, maxLines = 1, overflow = TextOverflow.Ellipsis) }
        }
        if (onClose != null && closeLabel != null) {
            Spacer(Modifier.width(SnSpace.s2))
            CloseButton(closeLabel, onClose)
        }
    }
}

@Composable
fun BrowseContent(station: PackageInfo?, here: String?, lang: Lang) {
    SheetContent(SnSpace.s2) {
        BilingualTitle(station?.name ?: Str.appName, lang)
        Row(Modifier.padding(horizontal = SnSpace.s4), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
            station?.let { Tag("${it.floors.size} ${Str.floorCountUnit.get(lang)}") }
            here?.let { Tag("${Str.youAreHere.get(lang)} · $it", bg = SnColor.routeSoft, fg = SnColor.route) }
        }
        Text(Str.prototypeNote.get(lang), style = SnText.caption, color = SnColor.ink3, modifier = Modifier.padding(horizontal = SnSpace.s4))
    }
}

@Composable
fun DetailContent(poi: Poi, floorName: String, lang: Lang, onClose: () -> Unit, onDirections: () -> Unit, onStartHere: () -> Unit) {
    SheetContent(SnSpace.s3) {
        BilingualTitle(poi.name, lang, Str.close.get(lang), onClose)
        Row(Modifier.padding(horizontal = SnSpace.s4), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
            Tag(floorName, bg = SnColor.ink, fg = SnColor.onAccent)
            Tag(categoryLabel(poi.category).get(lang))
            if (poi.stepFreeReachable) Tag("♿ " + Str.stepFreeAccess.get(lang), bg = SnColor.stepfreeSoft, fg = SnColor.stepfreeInk, modifier = Modifier.weight(1f, fill = false))
        }
        Row(Modifier.padding(horizontal = SnSpace.s4).height(IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
            SnButton(Str.goHere.get(lang), ButtonKind.Primary, Modifier.weight(1f).fillMaxHeight(), onClick = onDirections)
            SnButton(Str.startHere.get(lang), ButtonKind.Soft, Modifier.weight(1f).fillMaxHeight(), onClick = onStartHere)
        }
    }
}

/** 指定した場所: a spot tapped on the floor, with the two ways a route can use it. */
@Composable
fun DesignatedContent(floorName: String?, lang: Lang, onClose: () -> Unit, onDirections: () -> Unit, onStartHere: () -> Unit) {
    SheetContent(SnSpace.s3) {
        BilingualTitle(Str.selectedPoint, lang, Str.close.get(lang), onClose)
        Row(Modifier.padding(horizontal = SnSpace.s4), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2), verticalAlignment = Alignment.CenterVertically) {
            floorName?.let { Tag(it, bg = SnColor.ink, fg = SnColor.onAccent) }
            Text(Str.selectedPointHint.get(lang), style = SnText.caption, color = SnColor.ink3, maxLines = 2, overflow = TextOverflow.Ellipsis)
        }
        Row(Modifier.padding(horizontal = SnSpace.s4).height(IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
            SnButton(Str.directionsHere.get(lang), ButtonKind.Primary, Modifier.weight(1f).fillMaxHeight(), onClick = onDirections)
            SnButton(Str.startHere.get(lang), ButtonKind.Soft, Modifier.weight(1f).fillMaxHeight(), onClick = onStartHere)
        }
    }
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
                SnButton(Str.start.get(lang), ButtonKind.Primary, Modifier.fillMaxWidth().padding(horizontal = SnSpace.s4), onClick = onStart)
                StepList(selected, floorNames, lang)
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
private fun StepList(plan: RoutePlan, floorNames: (String?) -> String, lang: Lang) {
    val steps = plan.guidance?.steps.orEmpty()
    Column(Modifier.fillMaxWidth()) {
        Text(
            Str.stepList.get(lang),
            style = SnText.micro,
            color = SnColor.ink3,
            modifier = Modifier.padding(horizontal = SnSpace.s4).padding(bottom = SnSpace.s1).semantics { heading() },
        )
        steps.forEachIndexed { i, step ->
            Row(
                Modifier.padding(horizontal = SnSpace.s4, vertical = 6.dp).semantics(mergeDescendants = true) {},
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
            ) {
                Text(floorNames(step.levelId), style = SnText.micro, color = SnColor.ink2, modifier = Modifier.widthIn(min = 34.dp))
                Text(step.instruction.get(lang), style = SnText.callout, color = SnColor.ink, modifier = Modifier.weight(1f))
                if (i > 0 && step.distanceM >= 1) Text(Format.metres(step.distanceM), style = SnText.caption, color = SnColor.ink3)
            }
        }
    }
}

/** The navigation HUD (`NavHeader` in `NavSheet.tsx`): 残り / m / 着, progress, 全体 and 終了. */
@Composable
fun NavHud(phase: Phase.Navigating, nowMs: Long, lang: Lang, onOverview: (Boolean) -> Unit, onEnd: () -> Unit) {
    val total = phase.walk.totalM.coerceAtLeast(0.1)
    val progressM = phase.walk.progressM
    val remainingM = phase.progress?.remainingM ?: (total - progressM)
    val remainingS = phase.progress?.remainingS ?: (remainingM / 1.3)
    val arrived = phase.arrived
    val fraction = if (arrived) 1f else (progressM / total).toFloat().coerceIn(0f, 1f)
    SheetContent(SnSpace.s3) {
        Row(Modifier.padding(horizontal = SnSpace.s4), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(
                if (arrived) Str.arrivedShort.get(lang) else Format.remaining(remainingS, lang),
                style = SnText.display,
                color = if (arrived) SnColor.ok else SnColor.ink,
                modifier = Modifier.alignByBaseline(),
            )
            if (!arrived) {
                Text(
                    "${Format.metres(remainingM)} · ${Format.arrival(nowMs, remainingS, lang)}",
                    style = SnText.sign.copy(fontWeight = FontWeight.Medium),
                    color = SnColor.ink2,
                    modifier = Modifier.alignByBaseline(),
                )
            }
        }
        Box(
            Modifier
                .padding(horizontal = SnSpace.s4)
                .fillMaxWidth()
                .height(SnSpace.s1)
                .clip(CircleShape)
                .background(SnColor.fill)
                .semantics {
                    contentDescription = Str.routeProgress.get(lang)
                    progressBarRangeInfo = ProgressBarRangeInfo(fraction, 0f..1f)
                },
        ) {
            Box(Modifier.fillMaxWidth(fraction).fillMaxHeight().clip(CircleShape).background(SnColor.route))
        }
        Row(Modifier.padding(horizontal = SnSpace.s4).height(IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            if (arrived) {
                SnButton(Str.done.get(lang), ButtonKind.Primary, Modifier.weight(1f), onClick = onEnd)
            } else {
                val following = phase.following
                SnButton(
                    (if (following) Str.overview else Str.headingUp).get(lang),
                    if (following) ButtonKind.Soft else ButtonKind.Tinted,
                    Modifier.weight(1f).fillMaxHeight(),
                    icon = if (following) SnIcons.map else SnIcons.headingUp,
                ) { onOverview(!following) }
                SnButton(Str.end.get(lang), ButtonKind.Danger, Modifier.widthIn(min = 96.dp).fillMaxHeight(), onClick = onEnd)
            }
        }
    }
}
