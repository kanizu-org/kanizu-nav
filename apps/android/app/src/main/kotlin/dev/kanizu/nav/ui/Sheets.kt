package dev.kanizu.nav.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.core.RoutePlan
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.i18n.categoryLabel
import dev.kanizu.nav.state.Format
import dev.kanizu.nav.state.Phase
import dev.kanizu.nav.state.RouteProfile

/** The sheet's frame: grabber, content, and room for the gesture bar. */
@Composable
fun Sheet(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    Column(modifier.fillMaxWidth().sheet().navigationBarsPadding().padding(bottom = SnSpace.s3)) {
        Box(Modifier.fillMaxWidth().padding(top = 6.dp, bottom = 4.dp), contentAlignment = Alignment.Center) {
            Box(Modifier.size(width = 36.dp, height = 5.dp).clip(RoundedCornerShape(50)).background(SnColor.ink4.copy(alpha = 0.6f)))
        }
        content()
    }
}

/** Name in the reading language, with the other language under it (bilingual type). */
@Composable
private fun BilingualTitle(name: dev.kanizu.nav.core.L10n, lang: Lang, onClose: (() -> Unit)?, closeLabel: String) {
    Row(Modifier.padding(horizontal = SnSpace.s4), verticalAlignment = Alignment.Top) {
        Column(Modifier.weight(1f)) {
            Text(name.get(lang), style = SnText.title, color = SnColor.ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
            name.other(lang)?.let { Text(it, style = SnText.callout, color = SnColor.ink3, maxLines = 1) }
        }
        if (onClose != null) {
            Box(Modifier.clip(RoundedCornerShape(50)).background(SnColor.fill)) { GlyphButton("✕", closeLabel, onClick = onClose) }
        }
    }
}

@Composable
fun BrowseSheet(station: PackageInfo?, here: String?, lang: Lang, modifier: Modifier = Modifier) {
    Sheet(modifier) {
        BilingualTitle(station?.name ?: Str.appName, lang, null, "")
        Row(Modifier.padding(horizontal = SnSpace.s4, vertical = SnSpace.s2), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
            station?.let { Tag("${it.floors.size} ${Str.floorCountUnit.get(lang)}") }
            here?.let { Tag("${Str.youAreHere.get(lang)} · $it", bg = SnColor.routeSoft, fg = SnColor.route) }
        }
        Text(Str.prototypeNote.get(lang), style = SnText.caption, color = SnColor.ink3, modifier = Modifier.padding(horizontal = SnSpace.s4))
    }
}

@Composable
fun DetailSheet(poi: Poi, floorName: String, lang: Lang, onClose: () -> Unit, onDirections: () -> Unit, onStartHere: () -> Unit, modifier: Modifier = Modifier) {
    Sheet(modifier) {
        BilingualTitle(poi.name, lang, onClose, Str.close.get(lang))
        Row(Modifier.padding(horizontal = SnSpace.s4, vertical = SnSpace.s3), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
            Tag(floorName, bg = SnColor.ink, fg = SnColor.onAccent)
            Tag(categoryLabel(poi.category).get(lang))
            if (poi.stepFreeReachable) Tag("♿ " + Str.stepFreeAccess.get(lang), bg = SnColor.stepfreeSoft, fg = SnColor.stepfreeInk)
        }
        Row(Modifier.padding(horizontal = SnSpace.s4), horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
            SnButton(Str.goHere.get(lang), ButtonKind.Primary, Modifier.weight(1f), onClick = onDirections)
            SnButton(Str.startHere.get(lang), ButtonKind.Soft, Modifier.weight(1f), onClick = onStartHere)
        }
    }
}

@Composable
fun PreviewSheet(
    phase: Phase.Preview,
    floorNames: (String?) -> String,
    lang: Lang,
    onClose: () -> Unit,
    onProfile: (RouteProfile) -> Unit,
    onStart: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Sheet(modifier) {
        Row(Modifier.padding(horizontal = SnSpace.s4), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text("${Str.from.get(lang)}  ${Str.here.get(lang)}", style = SnText.caption, color = SnColor.ink3)
                Text("${Str.to.get(lang)}  ${phase.destination.name.get(lang)}", style = SnText.headline, color = SnColor.ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            Box(Modifier.clip(RoundedCornerShape(50)).background(SnColor.fill)) { GlyphButton("✕", Str.close.get(lang), onClick = onClose) }
        }
        Segmented(
            options = RouteProfile.entries,
            selected = phase.profile,
            onSelect = onProfile,
            modifier = Modifier.padding(horizontal = SnSpace.s4, vertical = SnSpace.s3).fillMaxWidth().semantics { contentDescription = Str.profile.get(lang) },
        ) { profile, active ->
            val plan = phase.options[profile]
            Column {
                Text(profile.label.get(lang), style = SnText.caption, color = if (profile == RouteProfile.StepFree) SnColor.stepfreeInk else SnColor.ink2)
                Text(
                    if (plan?.isRoute == true) "${Format.minutes(plan.durationS, lang)} · ${Format.metres(plan.distanceM)}" else "—",
                    style = SnText.sign,
                    color = if (active) SnColor.ink else SnColor.ink2,
                )
            }
        }
        val selected = phase.selected
        when {
            selected == null -> Unit
            !selected.isRoute -> RefusalNotice(selected, phase.profile, lang)
            else -> {
                if (selected.stepFree) {
                    Tag("♿ " + Str.noStairs.get(lang), bg = SnColor.stepfreeSoft, fg = SnColor.stepfreeInk, modifier = Modifier.padding(start = SnSpace.s4, bottom = SnSpace.s2))
                }
                StepList(selected, floorNames, lang, Modifier.heightIn(max = 200.dp))
                SnButton(Str.start.get(lang), ButtonKind.Primary, Modifier.fillMaxWidth().padding(horizontal = SnSpace.s4, vertical = SnSpace.s2), onClick = onStart)
            }
        }
    }
}

/** A refused request, said plainly — and never answered with a stepped route (ADR-05). */
@Composable
private fun RefusalNotice(plan: RoutePlan, profile: RouteProfile, lang: Lang) {
    Column(
        Modifier.padding(horizontal = SnSpace.s4, vertical = SnSpace.s2).fillMaxWidth().clip(RoundedCornerShape(SnRadius.md)).background(SnColor.dangerSoft).padding(SnSpace.s3),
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
private fun StepList(plan: RoutePlan, floorNames: (String?) -> String, lang: Lang, modifier: Modifier = Modifier) {
    val steps = plan.guidance?.steps.orEmpty()
    LazyColumn(modifier.fillMaxWidth().semantics { contentDescription = Str.stepList.get(lang) }) {
        itemsIndexed(steps) { i, step ->
            Row(Modifier.padding(horizontal = SnSpace.s4, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(floorNames(step.levelId), style = SnText.micro, color = SnColor.ink2, modifier = Modifier.width(34.dp))
                Text(step.instruction.get(lang), style = SnText.callout, color = SnColor.ink, modifier = Modifier.weight(1f))
                if (i > 0 && step.distanceM >= 1) Text(Format.metres(step.distanceM), style = SnText.caption, color = SnColor.ink3)
            }
        }
    }
}

/** The navigation HUD (`NavHeader` in `NavSheet.tsx`): 残り / m / 着, progress, 全体 and 終了. */
@Composable
fun NavHud(phase: Phase.Navigating, nowMs: Long, lang: Lang, onOverview: (Boolean) -> Unit, onEnd: () -> Unit, modifier: Modifier = Modifier) {
    val total = phase.walk.totalM.coerceAtLeast(0.1)
    val progressM = phase.walk.progressM
    val remainingM = phase.progress?.remainingM ?: (total - progressM)
    val remainingS = phase.progress?.remainingS ?: (remainingM / 1.3)
    val arrived = phase.arrived
    Sheet(modifier) {
        Column(Modifier.padding(horizontal = SnSpace.s4)) {
            Row(verticalAlignment = Alignment.Bottom) {
                Text(
                    if (arrived) Str.arrivedShort.get(lang) else Format.remaining(remainingS, lang),
                    style = SnText.display,
                    color = if (arrived) SnColor.ok else SnColor.ink,
                )
                if (!arrived) {
                    Spacer(Modifier.width(10.dp))
                    Text("${Format.metres(remainingM)} · ${Format.arrival(nowMs, remainingS, lang)}", style = SnText.sign.copy(fontWeight = androidx.compose.ui.text.font.FontWeight.Medium), color = SnColor.ink2, modifier = Modifier.padding(bottom = 3.dp))
                }
            }
            val fraction = if (arrived) 1f else (progressM / total).toFloat().coerceIn(0f, 1f)
            Box(
                Modifier
                    .padding(top = 10.dp)
                    .fillMaxWidth()
                    .size(height = 3.dp, width = 0.dp)
                    .clip(RoundedCornerShape(50))
                    .background(SnColor.paperDeep)
                    .semantics {
                        contentDescription = Str.routeProgress.get(lang)
                        progressBarRangeInfo = ProgressBarRangeInfo(fraction, 0f..1f)
                    },
            ) {
                Box(Modifier.fillMaxWidth(fraction).size(height = 3.dp, width = 0.dp).background(SnColor.route))
            }
            Row(Modifier.padding(top = SnSpace.s3), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                if (arrived) {
                    SnButton(Str.done.get(lang), ButtonKind.Primary, Modifier.weight(1f), onClick = onEnd)
                } else {
                    val following = phase.following
                    SnButton(
                        if (following) "▦  " + Str.overview.get(lang) else "➤  " + Str.headingUp.get(lang),
                        if (following) ButtonKind.Soft else ButtonKind.Tinted,
                        Modifier.weight(1f),
                    ) { onOverview(!following) }
                    SnButton(Str.end.get(lang), ButtonKind.Danger, Modifier.width(96.dp), onClick = onEnd)
                }
            }
        }
    }
}
