package dev.kanizu.nav.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.kanizu.nav.core.FloorGroup
import dev.kanizu.nav.core.GuideStep
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.state.Format
import dev.kanizu.nav.state.Toast
import kotlinx.coroutines.delay

/** Menu button and the search field, floating over the map. */
@Composable
fun TopBar(lang: Lang, stationName: String, onMenu: () -> Unit, onSearch: () -> Unit, modifier: Modifier = Modifier) {
    Row(modifier, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
        MenuButton(lang, onMenu)
        Column(
            Modifier
                .weight(1f)
                .material(RoundedCornerShape(SnRadius.lg))
                .clickable(role = Role.Button, onClick = onSearch)
                .padding(horizontal = SnSpace.s4, vertical = 9.dp),
        ) {
            Text("⌕  " + Str.searchPlaceholder.get(lang), style = SnText.body, color = SnColor.ink2, maxLines = 1)
            Text(stationName, style = SnText.caption, color = SnColor.ink3, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

/** The round ☰ that opens the menu drawer: in the top bar, and beside the nav banner while navigating. */
@Composable
fun MenuButton(lang: Lang, onMenu: () -> Unit, modifier: Modifier = Modifier) {
    Box(modifier.material(RoundedCornerShape(50))) {
        GlyphButton("☰", Str.menu.get(lang), onClick = onMenu)
    }
}

/**
 * Floor switcher (`FloorRail.tsx`): every storey always visible, top storey first;
 * the one in view is an ink tag; storeys the route touches carry a route-blue bar.
 */
@Composable
fun FloorRail(floors: List<FloorGroup>, activeFloor: Int, routeFloors: Set<Int>, lang: Lang, onFloor: (Int) -> Unit, modifier: Modifier = Modifier) {
    val order = floors.indices.sortedByDescending { floors[it].zM }
    Column(
        modifier.material(RoundedCornerShape(SnRadius.rail)).padding(4.dp).semantics { contentDescription = Str.floors.get(lang) },
    ) {
        for (index in order) {
            val active = index == activeFloor
            Box(
                Modifier
                    .size(width = 48.dp, height = SnSpace.hit)
                    .clip(RoundedCornerShape(SnRadius.md))
                    .background(if (active) SnColor.ink else SnColor.surface.copy(alpha = 0f))
                    .clickable(role = Role.Tab) { onFloor(index) }
                    .semantics { selected = active },
                contentAlignment = Alignment.Center,
            ) {
                Text(floors[index].shortName, style = SnText.sign, color = if (active) SnColor.onAccent else SnColor.ink)
                if (index in routeFloors) {
                    Box(
                        Modifier
                            .align(Alignment.CenterEnd)
                            .padding(end = 3.dp)
                            .size(width = 3.dp, height = 18.dp)
                            .clip(RoundedCornerShape(2.dp))
                            .background(if (active) SnColor.surface else SnColor.route),
                    )
                }
            }
        }
    }
}

/** A single map control in the floating cluster (2D/3D, re-centre). */
@Composable
fun MapControl(text: String, label: String, onClick: () -> Unit, modifier: Modifier = Modifier) {
    Box(
        modifier
            .size(SnSpace.hit + 4.dp)
            .material(RoundedCornerShape(SnRadius.md))
            .clickable(role = Role.Button, onClickLabel = label, onClick = onClick)
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Text(text, style = SnText.sign, color = SnColor.ink)
    }
}

/** The step under way, across the top of the map while navigating. */
@Composable
fun NavBanner(step: GuideStep?, toStepEndM: Double, arrived: Boolean, destination: Poi, lang: Lang, modifier: Modifier = Modifier) {
    Column(
        modifier
            .fillMaxWidth()
            .material(RoundedCornerShape(SnRadius.lg), elevation = 8.dp)
            .background(if (arrived) SnColor.ok else SnColor.route)
            .padding(horizontal = SnSpace.s4, vertical = SnSpace.s3),
    ) {
        if (arrived) {
            Text(Str.arrived.get(lang), style = SnText.title, color = SnColor.onAccent)
            Text(destination.name.get(lang), style = SnText.callout, color = SnColor.onAccent.copy(alpha = 0.9f))
        } else {
            Text(Format.metres(toStepEndM), style = SnText.display, color = SnColor.onAccent)
            Text(step?.instruction?.get(lang).orEmpty(), style = SnText.headline, color = SnColor.onAccent, maxLines = 2, overflow = TextOverflow.Ellipsis)
        }
    }
}

/** A short-lived message pill above the sheet. */
@Composable
fun ToastPill(toast: Toast?, lang: Lang, onDone: (Int) -> Unit, modifier: Modifier = Modifier) {
    toast ?: return
    LaunchedEffect(toast.id) {
        delay(2200)
        onDone(toast.id)
    }
    Text(
        toast.text.get(lang),
        style = SnText.callout,
        color = SnColor.onAccent,
        modifier = modifier.clip(RoundedCornerShape(50)).background(SnColor.ink.copy(alpha = 0.88f)).padding(horizontal = SnSpace.s4, vertical = 10.dp),
    )
}

/** The prompt shown while the next tap moves the demo traveller. */
@Composable
fun PromptBar(text: String, cancel: String, onCancel: () -> Unit, modifier: Modifier = Modifier) {
    Row(
        modifier.fillMaxWidth().material(RoundedCornerShape(SnRadius.md)).padding(start = SnSpace.s4, end = SnSpace.s1),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(text, style = SnText.callout, color = SnColor.ink, modifier = Modifier.weight(1f).padding(vertical = 10.dp))
        Spacer(Modifier.width(SnSpace.s2))
        SnButton(cancel, ButtonKind.Soft, small = true, onClick = onCancel)
        Spacer(Modifier.height(SnSpace.s1))
    }
}
