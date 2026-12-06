package dev.kanizu.nav.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.viewinterop.AndroidView
import dev.kanizu.nav.StationViewModel
import dev.kanizu.nav.core.MapFrame
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.map.MapHost
import dev.kanizu.nav.map.MapOverlay
import dev.kanizu.nav.map.MapSurfaceView
import dev.kanizu.nav.state.Phase
import dev.kanizu.nav.state.UiState
import kotlin.math.max
import kotlin.math.min

/**
 * The one screen: the map, the floating chrome over it, and a persistent
 * bottom sheet whose content follows the controller's phase. The menu is a
 * second sheet over it.
 */
@Composable
fun StaNaviApp(vm: StationViewModel) {
    val controller by vm.controller.collectAsState()
    val catalog by vm.catalog.collectAsState()
    val packages by vm.packages.collectAsState()
    val current by vm.current.collectAsState()
    val error by vm.error.collectAsState()
    val frame by vm.mapHost.frames.collectAsState()
    val state = controller?.state?.collectAsState()?.value ?: UiState()
    val lang = state.lang
    val info = state.station
    val phase = state.phase
    val nav = phase as? Phase.Navigating

    var menuOpen by rememberSaveable { mutableStateOf(false) }
    val sheet = rememberSheetState()
    val density = LocalDensity.current
    val insets = remember { MapInsets(vm.mapHost) }
    insets.density = density.density

    // Framing fits what the chrome, the sheet and the floor rail leave of the map.
    LaunchedEffect(sheet) {
        snapshotFlow { sheet.height }.collect { insets.sheetHeight = it }
    }

    // The demo walk's clock: frame time, so it stops when the app is not on screen.
    LaunchedEffect(controller, nav?.walk?.playing == true) {
        val c = controller ?: return@LaunchedEffect
        if (nav?.walk?.playing != true) return@LaunchedEffect
        var last = withFrameNanos { it }
        var owed = 0.0
        while (true) {
            val now = withFrameNanos { it }
            owed += (now - last) / 1e9
            last = now
            // About twenty position fixes a second: smooth enough under a springy camera.
            if (owed >= 0.05) {
                c.tick(owed)
                owed = 0.0
            }
        }
    }

    // The menu sheet takes its own back press (and the predictive back gesture) while it is open.
    val stepsBack = phase != Phase.Browse || state.teleportArmed
    BackHandler(enabled = stepsBack) { controller?.back() }
    // At the station view, back first brings a pulled-up sheet down again.
    BackHandler(enabled = !stepsBack && sheet.expanded) { sheet.collapse() }

    val floorName = { levelId: String? -> info?.levels?.firstOrNull { it.levelId == levelId }?.shortName ?: "—" }
    val routeFloors = remember(phase, info) {
        val plan = when (phase) {
            is Phase.Preview -> phase.selected
            is Phase.Navigating -> phase.plan
            else -> null
        }
        plan?.guidance?.points?.mapNotNull { info?.levels?.getOrNull(it.level)?.floor }?.toSet().orEmpty()
    }

    CompositionLocalProvider(LocalIndication provides SnIndication) {
        Box(Modifier.fillMaxSize().background(SnColor.paper).onSizeChanged { insets.size = it }) {
            AndroidView(
                factory = { context ->
                    // Read the controller at event time: a package switch replaces it.
                    MapSurfaceView(
                        context,
                        vm.mapHost,
                        onTap = { x, y -> vm.controller.value?.onMapTap(x, y) },
                        onUserGesture = { vm.controller.value?.onUserGesture() },
                    )
                },
                modifier = Modifier.fillMaxSize(),
            )
            MapOverlay(frame, catalog, lang, Modifier.fillMaxSize())

            Column(
                Modifier
                    .align(Alignment.TopCenter)
                    .fillMaxWidth()
                    .statusBarsPadding()
                    .padding(horizontal = SnSpace.s3)
                    .padding(top = SnSpace.s2)
                    // Under a sheet pulled over the map nothing here can be reached by touch, so not by TalkBack either.
                    .then(if (sheet.covering) Modifier.clearAndSetSemantics { } else Modifier),
                verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
            ) {
                Column(
                    Modifier.onGloballyPositioned { insets.chromeBottom = it.positionInRoot().y + it.size.height },
                    verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
                ) {
                    TopChrome(state, onMenu = { menuOpen = true }, onSearch = { controller?.openSearch() })
                    if (state.teleportArmed) PromptBar(Str.pickTeleportPrompt.get(lang), Str.cancel.get(lang), onCancel = { controller?.armTeleport(false) })
                    val failure = error
                    if (failure != null) {
                        ErrorBanner("${Str.loadFailed.get(lang)}: $failure")
                    } else if (info == null) {
                        LoadingPill(Str.loading.get(lang))
                    }
                }
                Row(verticalAlignment = Alignment.Top) {
                    Box(Modifier.weight(1f).padding(end = SnSpace.s2)) {
                        state.toast?.let { ToastPill(it, lang, onDone = { id -> controller?.consumeToast(id) }) }
                    }
                    if (info != null && phase !is Phase.Search) {
                        val in3d = frame?.viewMode == MapFrame.VIEW_OBLIQUE_3D
                        MapControls(
                            floors = info.floors,
                            activeFloor = frame?.activeFloor ?: 0,
                            routeFloors = routeFloors,
                            is3D = in3d,
                            showRecenter = nav != null && !nav.following && !nav.arrived,
                            lang = lang,
                            onFloor = { controller?.setFloor(it) },
                            onMode = { controller?.setMapMode(!in3d) },
                            onRecenter = { controller?.setFollowing(true) },
                            // Framing keeps routes clear of the floor rail.
                            modifier = Modifier.onGloballyPositioned { insets.controlsLeft = it.positionInRoot().x },
                        )
                        DisposableEffect(insets) { onDispose { insets.controlsLeft = null } }
                    }
                }
            }

            StationSheet(SheetKind.of(phase), sheet, lang) {
                when (phase) {
                    Phase.Browse -> BrowseContent(info, state.here?.floorShortName, lang)
                    is Phase.Search -> SearchContent(
                        phase,
                        lang,
                        floorName,
                        onQuery = { controller?.setQuery(it) },
                        onPick = { controller?.selectPoi(it.poiId) },
                        onCancel = { controller?.back() },
                    )
                    is Phase.Detail -> DetailContent(
                        phase.poi,
                        floorName(phase.poi.levelId),
                        lang,
                        onClose = { controller?.back() },
                        onDirections = { controller?.directions(phase.poi) },
                        onStartHere = { controller?.startFromHere(phase.poi) },
                    )
                    is Phase.Preview -> PreviewContent(
                        phase,
                        floorName,
                        lang,
                        onClose = { controller?.back() },
                        onProfile = { controller?.setProfile(it) },
                        onStart = { controller?.startNav() },
                    )
                    is Phase.Navigating -> NavHud(
                        phase,
                        System.currentTimeMillis(),
                        lang,
                        onOverview = { following -> controller?.setFollowing(following) },
                        onEnd = { controller?.endNav() },
                    )
                }
            }

            if (menuOpen) {
                MenuSheet(
                    state = state,
                    packages = packages,
                    current = current,
                    abiVersion = vm.abiVersion,
                    onClose = { menuOpen = false },
                    onPackage = vm::open,
                    onLang = vm::setLang,
                    onAutoWalk = { controller?.setAutoWalk(it) },
                    onSpeed = { controller?.setSpeed(it) },
                    onPlaying = { controller?.setPlaying(it) },
                    onTeleport = { controller?.armTeleport() },
                    onResetHome = { controller?.resetHome() },
                )
            }
        }
    }
}

/**
 * Where the floating chrome ends, how tall the sheet is and where the floor rail starts, in pixels of the
 * window; the map frames into what is between. The same limits as the iOS shell's `MapHost.currentViewport`.
 */
private class MapInsets(private val host: MapHost) {
    var density = 1f
        set(value) { field = value; apply() }
    var size = IntSize.Zero
        set(value) { field = value; apply() }
    var chromeBottom = 0f
        set(value) { field = value; apply() }
    var sheetHeight = 0f
        set(value) { field = value; apply() }
    /** Null while no controls are on show. */
    var controlsLeft: Float? = null
        set(value) { field = value; apply() }

    private fun apply() {
        val width = size.width.toFloat()
        val height = size.height.toFloat()
        if (width < 1 || height < 1) return
        // The sheet's real height, but at most MAX_BOTTOM of the view, and never so much with the chrome that no map is left to frame into.
        val bottom = min(max(0f, sheetHeight), height * MAX_BOTTOM)
        val top = max(0f, minOf(chromeBottom, height / 2, height * (1 - MIN_FRAMED_HEIGHT) - bottom))
        val right = controlsLeft?.let { min(max(0f, width - it), width * (1 - MIN_FRAMED_WIDTH)) } ?: 0f
        host.setPadding(top / density, right / density, bottom / density, 0f)
    }

    private companion object {
        /** The most of the view's height the sheet may pad off; a taller sheet hides the rest of the map anyway. */
        const val MAX_BOTTOM = 0.7f
        /** The least of the view, as fractions of width and height, left to frame into after padding. */
        const val MIN_FRAMED_WIDTH = 0.5f
        const val MIN_FRAMED_HEIGHT = 0.25f
    }
}
