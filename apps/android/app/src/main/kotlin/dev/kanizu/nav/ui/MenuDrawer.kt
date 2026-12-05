package dev.kanizu.nav.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.state.DemoWalk
import dev.kanizu.nav.state.Phase
import dev.kanizu.nav.state.UiState
import java.io.File

/** A `.knznav` the app can open: one of the bundled synthetic fixtures, or one pushed to its files folder. */
data class PackageEntry(val file: File, val bundled: Boolean) {
    val title: String get() = file.nameWithoutExtension
}

/**
 * The menu (`MenuDrawer.tsx` + `DemoWalkPanel.tsx`): station data, language,
 * and the demo walk simulator. Demo controls live here, never in the HUD.
 */
@Composable
fun MenuDrawer(
    state: UiState,
    packages: List<PackageEntry>,
    current: PackageEntry?,
    abiVersion: Int,
    onPackage: (PackageEntry) -> Unit,
    onLang: (Lang) -> Unit,
    onAutoWalk: (Boolean) -> Unit,
    onSpeed: (Float) -> Unit,
    onPlaying: (Boolean) -> Unit,
    onTeleport: () -> Unit,
    onResetHome: () -> Unit,
) {
    val lang = state.lang
    Column(
        Modifier.fillMaxHeight().width(320.dp).background(SnColor.paper).statusBarsPadding().verticalScroll(rememberScrollState()).padding(SnSpace.s4),
        verticalArrangement = Arrangement.spacedBy(SnSpace.s3),
    ) {
        Text(Str.appName.get(lang), style = SnText.display, color = SnColor.ink)

        Section(Str.language.get(lang)) {
            SnButton(Str.switchLang.get(lang), ButtonKind.Soft, Modifier.fillMaxWidth()) { onLang(if (lang == Lang.Ja) Lang.En else Lang.Ja) }
        }

        Section(Str.demoWalkSimulator.get(lang)) {
            Text(Str.demoWalkHint.get(lang), style = SnText.caption, color = SnColor.ink3)
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(Str.autoDemoWalk.get(lang), style = SnText.callout, color = SnColor.ink, modifier = Modifier.weight(1f))
                Switch(state.autoWalk, onAutoWalk, colors = SwitchDefaults.colors(checkedTrackColor = SnColor.brand))
            }
            Text("${Str.walkSpeed.get(lang)}  ×${"%.1f".format(state.walkSpeed)}", style = SnText.callout, color = SnColor.ink)
            Slider(
                value = state.walkSpeed,
                onValueChange = onSpeed,
                valueRange = DemoWalk.MIN_SPEED..DemoWalk.MAX_SPEED,
                colors = SliderDefaults.colors(thumbColor = SnColor.brand, activeTrackColor = SnColor.brand),
            )
            val nav = state.phase as? Phase.Navigating
            if (nav != null) {
                val label = when {
                    nav.arrived -> Str.replay
                    nav.walk.playing -> Str.pause
                    else -> Str.resume
                }
                SnButton(label.get(lang), ButtonKind.Tinted, Modifier.fillMaxWidth()) { onPlaying(!nav.walk.playing) }
            } else {
                Text(Str.demoWalkStartHint.get(lang), style = SnText.caption, color = SnColor.ink3)
            }
            SnButton(Str.moveStartPoint.get(lang), ButtonKind.Soft, Modifier.fillMaxWidth(), enabled = nav == null, onClick = onTeleport)
            SnButton(Str.resetStartPoint.get(lang), ButtonKind.Soft, Modifier.fillMaxWidth(), enabled = nav == null, onClick = onResetHome)
        }

        Section(Str.dataPackage.get(lang)) {
            for (entry in packages) {
                val active = entry == current
                Row(
                    Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(SnRadius.md))
                        .background(if (active) SnColor.brandSoft else SnColor.fill)
                        .clickable(role = Role.Button) { onPackage(entry) }
                        .padding(horizontal = SnSpace.s3, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f)) {
                        Text(entry.title, style = SnText.callout, color = if (active) SnColor.brandInk else SnColor.ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text((if (entry.bundled) Str.bundled else Str.onDevice).get(lang), style = SnText.caption, color = SnColor.ink3)
                    }
                    if (active) Text("✓", style = SnText.headline, color = SnColor.brand)
                }
            }
            if (state.station != null && packages.firstOrNull { it == current }?.bundled == true) {
                Text(Str.synthetic.get(lang), style = SnText.caption, color = SnColor.ink3)
            }
            Text(Str.pushHint.get(lang), style = SnText.caption, color = SnColor.ink3)
        }

        Text("${Str.coreInfo.get(lang)}: knz-ffi ABI $abiVersion", style = SnText.micro, color = SnColor.ink3)
    }
}

@Composable
private fun Section(title: String, content: @Composable () -> Unit) {
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(SnRadius.lg)).background(SnColor.surface).padding(SnSpace.s4),
        verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
    ) {
        Text(title, style = SnText.headline, color = SnColor.ink)
        content()
    }
}
