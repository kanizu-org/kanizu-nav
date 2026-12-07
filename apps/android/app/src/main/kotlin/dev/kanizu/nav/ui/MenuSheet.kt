@file:OptIn(ExperimentalMaterial3Api::class)

package dev.kanizu.nav.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.ProvideTextStyle
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.material3.minimumInteractiveComponentSize
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.guidance.VoicePreference
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.state.DemoWalk
import dev.kanizu.nav.state.Phase
import dev.kanizu.nav.state.UiState
import kotlinx.coroutines.launch
import java.io.File

/** A `.knznav` the app can open: one of the bundled synthetic fixtures, or one pushed to its files folder. */
data class PackageEntry(val file: File, val bundled: Boolean) {
    val title: String get() = file.nameWithoutExtension
}

/**
 * The menu (`MenuDrawer.tsx` + `DemoWalkPanel.tsx`): language, the demo walk
 * simulator, and station data. As on iOS it is a sheet over the station sheet,
 * half the screen first and the whole of it when pulled up, laid out as a
 * grouped list. Demo controls live here, never in the HUD.
 */
@Composable
fun MenuSheet(
    state: UiState,
    packages: List<PackageEntry>,
    current: PackageEntry?,
    abiVersion: Int,
    onClose: () -> Unit,
    onPackage: (PackageEntry) -> Unit,
    onLang: (Lang) -> Unit,
    onAutoWalk: (Boolean) -> Unit,
    onSpeed: (Float) -> Unit,
    onPlaying: (Boolean) -> Unit,
    onTeleport: () -> Unit,
    onResetHome: () -> Unit,
    isHeadphones: Boolean = false,
    onVoicePref: (VoicePreference) -> Unit = {},
    onHapticsEnabled: (Boolean) -> Unit = {},
    onPrepareHaptics: (Boolean) -> Unit = {},
    onLiveSensorsEnabled: (Boolean) -> Unit = {},
    onTripRecordingEnabled: (Boolean) -> Unit = {},
) {
    val lang = state.lang
    val sheet = rememberModalBottomSheetState()
    val scope = rememberCoroutineScope()
    // Slides the sheet away, then takes it out of the composition.
    val close = { scope.launch { sheet.hide() }.invokeOnCompletion { onClose() }; Unit }
    ModalBottomSheet(
        onDismissRequest = onClose,
        // Pulled all the way up it stops short of the status bar, as the station sheet does.
        modifier = Modifier.statusBarsPadding().padding(top = SnSheet.largeGap),
        sheetState = sheet,
        shape = RoundedCornerShape(topStart = SnRadius.sheet, topEnd = SnRadius.sheet),
        containerColor = SnColor.paper,
        contentColor = SnColor.ink,
        tonalElevation = 0.dp,
        scrimColor = SnColor.dim,
        dragHandle = { GrabberBar(Modifier.padding(top = SnSheet.grabberTop, bottom = SnSheet.grabberTop)) },
    ) {
        Box(Modifier.fillMaxWidth().defaultMinSize(minHeight = SnSpace.hit).padding(horizontal = SnSpace.s1)) {
            Text(Str.appName.get(lang), style = SnText.headline, color = SnColor.ink, modifier = Modifier.align(Alignment.Center).semantics { heading() })
            Text(
                Str.done.get(lang),
                style = SnText.headline,
                color = SnColor.brand,
                modifier = Modifier
                    .align(Alignment.CenterEnd)
                    .clip(RoundedCornerShape(SnRadius.sm))
                    .clickable(role = Role.Button, onClick = close)
                    .minimumInteractiveComponentSize()
                    .padding(horizontal = SnSpace.s3, vertical = 11.dp),
            )
        }
        Column(Modifier.verticalScroll(rememberScrollState()).padding(horizontal = SnSpace.s4).padding(bottom = SnSpace.s6)) {
            MenuSection(Str.language.get(lang), choice = true) {
                for (option in Lang.entries) {
                    row { LangRow(option, option == lang) { onLang(option) } }
                }
            }

            val nav = state.phase as? Phase.Navigating
            // A previewed route was planned from where the traveller stood, and a map tap means nothing
            // in a preview: the start point only moves from the plain station view.
            val startLocked = nav != null || state.phase is Phase.Preview || state.phase is Phase.PickOnMap
            MenuSection(Str.demoWalkSimulator.get(lang), footer = { Text(Str.demoWalkHint.get(lang)) }) {
                row { SwitchRow(Str.autoDemoWalk.get(lang), state.autoWalk, onAutoWalk) }
                row { SpeedRow(state.walkSpeed, lang, onSpeed) }
                if (nav != null) {
                    val label = when {
                        nav.arrived -> Str.replay
                        nav.walk.playing -> Str.pause
                        else -> Str.resume
                    }
                    row { ButtonRow(label.get(lang)) { onPlaying(!nav.walk.playing) } }
                } else {
                    row { Text(Str.demoWalkStartHint.get(lang), style = SnText.caption, color = SnColor.ink3, modifier = Modifier.padding(horizontal = SnSpace.s4, vertical = SnSpace.s3)) }
                }
                row { ButtonRow(Str.moveStartPoint.get(lang), enabled = !startLocked) { onTeleport(); close() } }
                row { ButtonRow(Str.resetStartPoint.get(lang), enabled = !startLocked, onClick = onResetHome) }
            }

            MenuSection(
                Str.voiceGuidance.get(lang),
                footer = if (state.voicePref == VoicePreference.AUTO) {
                    { Text((if (isHeadphones) Str.headphonesAlerts else Str.speakerMuted).get(lang)) }
                } else {
                    null
                },
            ) {
                val voiceOptions = listOf(
                    VoicePreference.AUTO to Str.voiceAuto,
                    VoicePreference.OFF to Str.voiceOff,
                    VoicePreference.ALERTS to Str.voiceAlerts,
                    VoicePreference.FULL to Str.voiceFull,
                )
                for ((pref, label) in voiceOptions) {
                    row {
                        VoiceOptionRow(label.get(lang), state.voicePref == pref, pref) { onVoicePref(pref) }
                    }
                }
                row { SwitchRow(Str.haptics.get(lang), state.hapticsEnabled, onHapticsEnabled) }
                if (state.hapticsEnabled) {
                    row { SwitchRow(Str.prepareHaptics.get(lang), state.prepareHaptics, onPrepareHaptics) }
                }
            }

            MenuSection(
                Str.liveSensors.get(lang),
                footer = { Text(Str.tripRecordingHint.get(lang)) },
            ) {
                row { SwitchRow(Str.liveSensors.get(lang), state.liveSensorsEnabled, onLiveSensorsEnabled) }
                row { SwitchRow(Str.tripRecording.get(lang), state.tripRecordingEnabled, onTripRecordingEnabled) }
            }

            MenuSection(
                Str.dataPackage.get(lang),
                footer = {
                    if (state.station != null && current?.bundled == true) Text(Str.synthetic.get(lang))
                    Text(Str.pushHint.get(lang))
                    Text("${Str.coreInfo.get(lang)}: knz-ffi ABI $abiVersion")
                },
                choice = true,
            ) {
                for (entry in packages) {
                    row { PackageRow(entry, entry == current, lang) { onPackage(entry); close() } }
                }
            }
        }
    }
}

/** The rows of one section; a hairline is ruled between them. */
private class MenuRows {
    val rows = mutableListOf<@Composable () -> Unit>()

    fun row(content: @Composable () -> Unit) {
        rows += content
    }
}

/** A group of the list: a small header, the rows on a white card, and notes under it. */
@Composable
private fun MenuSection(header: String, footer: (@Composable ColumnScope.() -> Unit)? = null, choice: Boolean = false, rows: MenuRows.() -> Unit) {
    val content = MenuRows().apply(rows).rows
    Text(
        header.uppercase(),
        style = SnText.footnote,
        color = SnColor.ink3,
        // The capitals are for the eye; TalkBack reads the word.
        modifier = Modifier.padding(start = SnSpace.s4, end = SnSpace.s4, top = SnSpace.s5, bottom = 6.dp).semantics { heading(); contentDescription = header },
    )
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(SnRadius.sm)).background(SnColor.surface).then(if (choice) Modifier.selectableGroup() else Modifier)) {
        content.forEachIndexed { i, row ->
            if (i > 0) HorizontalDivider(Modifier.padding(start = SnSpace.s4), thickness = 0.5.dp, color = SnColor.hairline)
            row()
        }
    }
    if (footer != null) {
        ProvideTextStyle(SnText.footnote.copy(color = SnColor.ink3)) {
            Column(Modifier.padding(start = SnSpace.s4, end = SnSpace.s4, top = 6.dp), verticalArrangement = Arrangement.spacedBy(SnSpace.s1), content = footer)
        }
    }
}

/** A row that is an action: its title in the brand colour, as a button in a system list. */
@Composable
private fun ButtonRow(text: String, enabled: Boolean = true, onClick: () -> Unit) {
    Box(
        Modifier
            .fillMaxWidth()
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .minimumInteractiveComponentSize()
            .padding(horizontal = SnSpace.s4, vertical = SnSpace.s2),
        contentAlignment = Alignment.CenterStart,
    ) {
        Text(text, style = SnText.row, color = if (enabled) SnColor.brand else SnColor.ink4)
    }
}

@Composable
private fun SwitchRow(text: String, checked: Boolean, onChange: (Boolean) -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .toggleable(checked, role = Role.Switch, onValueChange = onChange)
            .minimumInteractiveComponentSize()
            .padding(horizontal = SnSpace.s4, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
    ) {
        Text(text, style = SnText.row, color = SnColor.ink, modifier = Modifier.weight(1f))
        SnSwitch(checked)
    }
}

@Composable
private fun SpeedRow(speed: Float, lang: Lang, onSpeed: (Float) -> Unit) {
    val value = "×${"%.1f".format(speed)}"
    val range = DemoWalk.MIN_SPEED..DemoWalk.MAX_SPEED
    Column(Modifier.padding(horizontal = SnSpace.s4, vertical = SnSpace.s2)) {
        Text("${Str.walkSpeed.get(lang)}  $value", style = SnText.callout, color = SnColor.ink)
        Slider(
            value = speed,
            onValueChange = onSpeed,
            valueRange = range,
            modifier = Modifier.semantics {
                contentDescription = Str.walkSpeed.get(lang)
                stateDescription = value
            },
            thumb = {
                Box(Modifier.size(28.dp).softShadow(CircleShape, SnShadow.knob).background(SnColor.surface, CircleShape))
            },
            track = {
                val fraction = ((speed - range.start) / (range.endInclusive - range.start)).coerceIn(0f, 1f)
                Canvas(Modifier.fillMaxWidth().height(SnSpace.s1)) {
                    val round = CornerRadius(size.height / 2)
                    drawRoundRect(SnColor.fillPress, cornerRadius = round)
                    drawRoundRect(SnColor.brand, size = Size(size.width * fraction, size.height), cornerRadius = round)
                }
            },
        )
    }
}

/** Test tag of the language picker row for [lang]. */
fun langRowTag(lang: Lang) = "lang-${lang.bcp47}"

/** One UI language, named in itself and set in its own Han glyphs; the one in use is ticked. */
@Composable
internal fun LangRow(option: Lang, active: Boolean, onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .selectable(selected = active, role = Role.RadioButton, onClick = onClick)
            .minimumInteractiveComponentSize()
            .padding(horizontal = SnSpace.s4, vertical = SnSpace.s2)
            .testTag(langRowTag(option)),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
    ) {
        Text(option.autonym, style = SnText.row.inLang(option), color = if (active) SnColor.brandInk else SnColor.ink, modifier = Modifier.weight(1f))
        if (active) SnIcon(SnIcons.check, SnColor.brand)
    }
}

/** One voice guidance mode choice. */
@Composable
private fun VoiceOptionRow(label: String, active: Boolean, pref: VoicePreference, onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .selectable(selected = active, role = Role.RadioButton, onClick = onClick)
            .minimumInteractiveComponentSize()
            .padding(horizontal = SnSpace.s4, vertical = SnSpace.s2)
            .testTag("menu.voice.${pref.name.lowercase()}"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
    ) {
        Text(label, style = SnText.row, color = if (active) SnColor.brandInk else SnColor.ink, modifier = Modifier.weight(1f))
        if (active) SnIcon(SnIcons.check, SnColor.brand)
    }
}

/** One station package; the one in use is brand-coloured and ticked. */
@Composable
private fun PackageRow(entry: PackageEntry, active: Boolean, lang: Lang, onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .selectable(selected = active, role = Role.RadioButton, onClick = onClick)
            .minimumInteractiveComponentSize()
            .padding(horizontal = SnSpace.s4, vertical = SnSpace.s2),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
    ) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(entry.title, style = SnText.row, color = if (active) SnColor.brandInk else SnColor.ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text((if (entry.bundled) Str.bundled else Str.onDevice).get(lang), style = SnText.caption, color = SnColor.ink3)
        }
        if (active) SnIcon(SnIcons.check, SnColor.brand)
    }
}
