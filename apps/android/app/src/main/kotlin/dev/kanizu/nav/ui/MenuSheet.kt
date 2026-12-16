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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.kanizu.nav.BuildConfig
import dev.kanizu.nav.core.L10n
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.guidance.VoicePreference
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.state.AboutContent
import dev.kanizu.nav.state.DemoWalk
import dev.kanizu.nav.state.LegalDocumentKind
import dev.kanizu.nav.state.MySpotStrings
import dev.kanizu.nav.state.Phase
import dev.kanizu.nav.state.PlaceContentStrings
import dev.kanizu.nav.state.UiState
import kotlinx.coroutines.launch
import java.io.File

internal object PackageImportStrings {
    val action = L10n(ja = ".knznav をインポート", en = "Import .knznav", zhHant = "匯入 .knznav", zhHans = "导入 .knznav", ko = ".knznav 가져오기")
    val failed = L10n(
        ja = "ファイルを読み込めませんでした。有効な .knznav ファイルを選んでください。",
        en = "Could not read this file. Choose a valid .knznav station package.",
        zhHant = "無法讀取檔案。請選擇有效的 .knznav 車站資料檔。",
        zhHans = "无法读取文件。请选择有效的 .knznav 车站数据文件。",
        ko = "파일을 읽을 수 없습니다. 올바른 .knznav 역 데이터 파일을 선택하세요.",
    )
}

enum class PackageSource { Bundled, Imported, Pushed }

data class PackageEntry(val file: File, val source: PackageSource) {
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
    onImportPackage: () -> Unit,
    onLang: (Lang) -> Unit,
    onAutoWalk: (Boolean) -> Unit,
    onShowDemoControls: (Boolean) -> Unit = {},
    onSpeed: (Float) -> Unit,
    onPlaying: (Boolean) -> Unit,
    onTeleport: () -> Unit,
    onResetHome: () -> Unit,
    isHeadphones: Boolean = false,
    onVoicePref: (VoicePreference) -> Unit = {},
    onHapticsEnabled: (Boolean) -> Unit = {},
    onPrepareHaptics: (Boolean) -> Unit = {},
    onTestHaptic: (String) -> Unit = {},
    onLiveSensorsEnabled: (Boolean) -> Unit = {},
    onTripRecordingEnabled: (Boolean) -> Unit = {},
    onAppVersionTap: () -> Unit = {},
    onFieldTraceRecording: (Boolean) -> Unit = {},
    onExportLastTrace: () -> Unit = {},
    onOpenTutorial: () -> Unit = {},
    onOpenMySpots: () -> Unit = {},
    onLoadPlaceContent: () -> Unit = {},
    onClearPlaceContent: () -> Unit = {},
    isUsingGlesFallback: Boolean = false,
    onResetGpuBackend: () -> Unit = {},
    appVersion: String = BuildConfig.VERSION_NAME,
    isDebugBuild: Boolean = BuildConfig.DEBUG,
) {
    val lang = state.lang
    val menuConfig = remember(isDebugBuild, lang) { AboutContent.menuSections(isDebugBuild, lang) }
    val licences = remember { AboutContent.loadLicences() }
    var activeLegalDoc by remember { mutableStateOf<LegalDocumentKind?>(null) }
    var licencesOpen by remember { mutableStateOf(false) }
    var q8InspectorOpen by remember { mutableStateOf(false) }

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

            // Every build: riders pick the station here; the rest of the old Developer data list stays debug-only.
            if (packages.isNotEmpty()) {
                MenuSection(
                    Str.dataPackage.get(lang),
                    choice = true,
                    footer = if (state.station != null && current?.source == PackageSource.Bundled) {
                        { Text(Str.synthetic.get(lang)) }
                    } else {
                        null
                    },
                ) {
                    for (entry in packages) {
                        row { PackageRow(entry, entry == current, lang) { onPackage(entry); close() } }
                    }
                    row { ButtonRow(PackageImportStrings.action.get(lang), tag = "menu.package.import", onClick = onImportPackage) }
                }
            }

            MenuSection(MySpotStrings.mySpots.get(lang)) {
                row {
                    val summary = if (state.mySpots.isNotEmpty()) {
                        "${MySpotStrings.mySpots.get(lang)} (${state.mySpots.size})"
                    } else {
                        MySpotStrings.mySpots.get(lang)
                    }
                    DisclosureRow(summary, tag = "menu.mySpots") {
                        onOpenMySpots()
                        close()
                    }
                }
            }

            if (state.station != null) {
                val content = state.placeContent
                MenuSection(
                    PlaceContentStrings.section.get(lang),
                    footer = if (content.loaded) {
                        { Text(PlaceContentStrings.loaded(content.records.size).get(lang)) }
                    } else {
                        null
                    },
                ) {
                    row { ButtonRow(PlaceContentStrings.load.get(lang), tag = "menu.placeContent.load") { onLoadPlaceContent() } }
                    if (content.loaded) {
                        row { ButtonRow(PlaceContentStrings.clear.get(lang), tag = "menu.placeContent.clear", onClick = onClearPlaceContent) }
                    }
                }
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
                    row { FeelTurnPatternsRow(lang, onTestHaptic) }
                }
            }

            MenuSection(
                Str.aboutSection.get(lang),
                footer = if (menuConfig.showMachineTranslationDisclosure) {
                    {
                        Text(
                            Str.machineTranslationTitle.get(lang),
                            style = SnText.footnote.copy(fontWeight = FontWeight.SemiBold),
                            color = SnColor.ink2,
                            modifier = Modifier.testTag("about.machineTranslation"),
                        )
                        Text(Str.machineTranslationNotice.get(lang))
                    }
                } else {
                    null
                },
            ) {
                row {
                    DisclosureRow(Str.howToUse.get(lang), tag = "about.howToUse") {
                        onOpenTutorial()
                        close()
                    }
                }
                row {
                    DisclosureRow(Str.termsOfUse.get(lang), tag = "about.terms") {
                        activeLegalDoc = LegalDocumentKind.Terms
                    }
                }
                row {
                    DisclosureRow(Str.privacyPolicy.get(lang), tag = "about.privacy") {
                        activeLegalDoc = LegalDocumentKind.Privacy
                    }
                }
                row {
                    DisclosureRow(Str.contactFeedback.get(lang), tag = "about.contact") {
                        activeLegalDoc = LegalDocumentKind.Contact
                    }
                }
                row {
                    DisclosureRow(Str.openSourceLicences.get(lang), tag = "about.licences") {
                        licencesOpen = true
                    }
                }
                row { InfoRow(Str.appVersion.get(lang), appVersion, tag = "about.appVersion", onClick = onAppVersionTap) }
                row { InfoRow(Str.contentVersion.get(lang), AboutContent.contentVersionText(state.station, lang), tag = "about.contentVersion") }
            }

            if (isDebugBuild || state.fieldToolsUnlocked) {
                val hasLastTrace = state.lastFieldTracePath?.let { File(it).exists() } == true
                MenuSection(
                    Str.fieldDiagnosticsSection.get(lang),
                    footer = { Text(Str.fieldTraceHint.get(lang)) },
                ) {
                    if (!menuConfig.showDeveloper) {
                        row {
                            SwitchRow(
                                text = Str.liveSensors.get(lang),
                                checked = state.liveSensorsEnabled,
                                onChange = onLiveSensorsEnabled,
                                tag = "menu.fieldTrace.liveSensors",
                            )
                        }
                    }
                    row {
                        SwitchRow(
                            text = Str.recordFieldTrace.get(lang),
                            checked = state.fieldTraceRecording,
                            onChange = onFieldTraceRecording,
                            tag = "menu.fieldTrace.toggle",
                        )
                    }
                    if (hasLastTrace) {
                        row {
                            ButtonRow(
                                text = Str.exportLastTrace.get(lang),
                                tag = "menu.fieldTrace.export",
                                onClick = onExportLastTrace,
                            )
                        }
                    }
                }
            }

            if (menuConfig.showDeveloper) {
                val nav = state.phase as? Phase.Navigating
                // A previewed route was planned from where the traveller stood, and a map tap means nothing
                // in a preview: the start point only moves from the plain station view.
                val startLocked = nav != null || state.phase is Phase.Preview || state.phase is Phase.PickOnMap
                val unreviewedKeys = AboutContent.unreviewedKeysForLang(lang, isDebugBuild = isDebugBuild)

                MenuSection(
                    Str.developerSection.get(lang),
                    footer = {
                        Text(Str.developerDebugOnlyHint.get(lang))
                        Text(Str.demoWalkHint.get(lang))
                        Text(Str.tripRecordingHint.get(lang))
                        Text(Str.pushHint.get(lang))
                        Text("${Str.coreInfo.get(lang)}: knz-ffi ABI $abiVersion")
                    },
                ) {
                    row { SubheaderRow(Str.demoWalkSimulator.get(lang)) }
                    row { SwitchRow(Str.autoDemoWalk.get(lang), state.autoWalk, onAutoWalk) }
                    row { SwitchRow(Str.showDemoControls.get(lang), state.showDemoControls, onShowDemoControls, tag = "menu.showDemoControls") }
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

                    row { SubheaderRow(Str.liveSensors.get(lang)) }
                    row { SwitchRow(Str.liveSensors.get(lang), state.liveSensorsEnabled, onLiveSensorsEnabled) }
                    row { SwitchRow(Str.tripRecording.get(lang), state.tripRecordingEnabled, onTripRecordingEnabled) }

                    row {
                        DisclosureRow(
                            title = Str.q8UnreviewedInspector.get(lang),
                            detail = if (unreviewedKeys.isEmpty()) "0" else "${unreviewedKeys.size}",
                            tag = "developer.q8Inspector",
                        ) {
                            q8InspectorOpen = true
                        }
                    }
                    if (isUsingGlesFallback) {
                        row {
                            ButtonRow("Reset GPU fallback (GLES -> Auto)") {
                                onResetGpuBackend()
                                close()
                            }
                        }
                    }
                }
            }
        }
    }

    activeLegalDoc?.let { kind ->
        LegalDocumentModal(
            doc = AboutContent.legalDocument(kind, lang),
            lang = lang,
            onClose = { activeLegalDoc = null },
        )
    }
    if (licencesOpen) {
        LicencesModal(
            entries = licences,
            lang = lang,
            onClose = { licencesOpen = false },
        )
    }
    if (q8InspectorOpen && menuConfig.showDeveloper) {
        Q8InspectorModal(
            lang = lang,
            keys = AboutContent.unreviewedKeysForLang(lang, isDebugBuild = isDebugBuild),
            onClose = { q8InspectorOpen = false },
        )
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
private fun ButtonRow(text: String, enabled: Boolean = true, tag: String? = null, onClick: () -> Unit) {
    Box(
        Modifier
            .fillMaxWidth()
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .minimumInteractiveComponentSize()
            .padding(horizontal = SnSpace.s4, vertical = SnSpace.s2)
            .then(if (tag != null) Modifier.testTag(tag) else Modifier),
        contentAlignment = Alignment.CenterStart,
    ) {
        Text(text, style = SnText.row, color = if (enabled) SnColor.brand else SnColor.ink4)
    }
}

/** A navigable row opening a document, modal, or inspector. */
@Composable
private fun DisclosureRow(title: String, detail: String? = null, tag: String? = null, onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .clickable(role = Role.Button, onClick = onClick)
            .minimumInteractiveComponentSize()
            .padding(horizontal = SnSpace.s4, vertical = SnSpace.s2)
            .then(if (tag != null) Modifier.testTag(tag) else Modifier),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
    ) {
        Text(title, style = SnText.row, color = SnColor.ink, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
        if (detail != null) {
            Text(detail, style = SnText.callout, color = SnColor.ink3, maxLines = 1)
        }
        SnIcon(SnIcons.chevronRight, SnColor.ink4, size = 16.sp)
    }
}

/** A read-only key/value metadata row (app version, content version), with optional tap hook. */
@Composable
private fun InfoRow(label: String, value: String, tag: String? = null, onClick: (() -> Unit)? = null) {
    Row(
        Modifier
            .fillMaxWidth()
            .then(if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier)
            .defaultMinSize(minHeight = SnSpace.hit)
            .padding(horizontal = SnSpace.s4, vertical = SnSpace.s2)
            .then(if (tag != null) Modifier.testTag(tag) else Modifier),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
    ) {
        Text(label, style = SnText.row, color = SnColor.ink, modifier = Modifier.weight(1f))
        Text(value, style = SnText.callout, color = SnColor.ink3, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

/** A compact subgroup heading inside the Developer card. */
@Composable
private fun SubheaderRow(title: String) {
    Box(
        Modifier
            .fillMaxWidth()
            .background(SnColor.fill)
            .padding(horizontal = SnSpace.s4, vertical = 6.dp),
    ) {
        Text(title, style = SnText.footnote.copy(fontWeight = FontWeight.SemiBold), color = SnColor.ink2)
    }
}

@Composable
private fun SwitchRow(text: String, checked: Boolean, onChange: (Boolean) -> Unit, tag: String? = null) {
    Row(
        Modifier
            .fillMaxWidth()
            .toggleable(checked, role = Role.Switch, onValueChange = onChange)
            .minimumInteractiveComponentSize()
            .padding(horizontal = SnSpace.s4, vertical = 6.dp)
            .then(if (tag != null) Modifier.testTag(tag) else Modifier),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
    ) {
        Text(text, style = SnText.row, color = SnColor.ink, modifier = Modifier.weight(1f))
        SnSwitch(checked)
    }
}

/** Compact Left / Right feel-test chips so riders can learn pocket turn rhythms in 5 seconds. */
@Composable
private fun FeelTurnPatternsRow(lang: Lang, onTestHaptic: (String) -> Unit) {
    Column(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = SnSpace.s4, vertical = SnSpace.s2),
        verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
    ) {
        Text(Str.feelTurnPatterns.get(lang), style = SnText.caption, color = SnColor.ink3)
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(SnSpace.s2),
        ) {
            SnButton(
                text = Str.testTurnLeft.get(lang),
                kind = ButtonKind.Soft,
                small = true,
                icon = SnIcons.turnLeft,
                maxLines = 1,
                modifier = Modifier.weight(1f).testTag("menu.haptics.testLeft"),
                onClick = { onTestHaptic("turn_left") },
            )
            SnButton(
                text = Str.testTurnRight.get(lang),
                kind = ButtonKind.Soft,
                small = true,
                icon = SnIcons.turnRight,
                maxLines = 1,
                modifier = Modifier.weight(1f).testTag("menu.haptics.testRight"),
                onClick = { onTestHaptic("turn_right") },
            )
        }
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
            Text((if (entry.source == PackageSource.Bundled) Str.bundled else Str.onDevice).get(lang), style = SnText.caption, color = SnColor.ink3)
        }
        if (active) SnIcon(SnIcons.check, SnColor.brand)
    }
}
