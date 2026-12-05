package dev.kanizu.nav.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.Text
import androidx.compose.material3.rememberDrawerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import dev.kanizu.nav.StationViewModel
import dev.kanizu.nav.core.MapFrame
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.map.MapOverlay
import dev.kanizu.nav.map.MapSurfaceView
import dev.kanizu.nav.state.Phase
import dev.kanizu.nav.state.RouteGeometry
import dev.kanizu.nav.state.UiState
import androidx.compose.runtime.withFrameNanos
import kotlinx.coroutines.launch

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

    val drawer = rememberDrawerState(DrawerValue.Closed)
    val scope = rememberCoroutineScope()
    val density = LocalDensity.current
    var topPx by remember { mutableIntStateOf(0) }
    var bottomPx by remember { mutableIntStateOf(0) }

    // Framing fits what the chrome leaves of the map.
    LaunchedEffect(topPx, bottomPx) {
        with(density) { vm.mapHost.setPadding(topPx.toDp().value, 0f, bottomPx.toDp().value, 0f) }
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

    BackHandler(enabled = drawer.isOpen || phase != Phase.Browse || state.teleportArmed) {
        if (drawer.isOpen) scope.launch { drawer.close() } else controller?.back()
    }

    val floorName = { levelId: String? -> info?.levels?.firstOrNull { it.levelId == levelId }?.shortName ?: "—" }
    val routeFloors = remember(phase, info) {
        val plan = when (phase) {
            is Phase.Preview -> phase.selected
            is Phase.Navigating -> phase.plan
            else -> null
        }
        plan?.guidance?.points?.mapNotNull { info?.levels?.getOrNull(it.level)?.floor }?.toSet().orEmpty()
    }

    ModalNavigationDrawer(
        drawerState = drawer,
        gesturesEnabled = drawer.isOpen,
        drawerContent = {
            MenuDrawer(
                state = state,
                packages = packages,
                current = current,
                abiVersion = vm.abiVersion,
                onPackage = {
                    vm.open(it)
                    scope.launch { drawer.close() }
                },
                onLang = vm::setLang,
                onAutoWalk = { controller?.setAutoWalk(it) },
                onSpeed = { controller?.setSpeed(it) },
                onPlaying = { controller?.setPlaying(it) },
                onTeleport = {
                    controller?.armTeleport()
                    scope.launch { drawer.close() }
                },
                onResetHome = { controller?.resetHome() },
            )
        },
    ) {
        Box(Modifier.fillMaxSize().background(SnColor.paper)) {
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
                Modifier.align(Alignment.TopCenter).fillMaxWidth().onSizeChanged { topPx = it.height }.statusBarsPadding().padding(horizontal = SnSpace.s3, vertical = SnSpace.s2),
                verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
            ) {
                val openMenu = { scope.launch { drawer.open() }; Unit }
                if (nav != null) {
                    val guidance = nav.plan.guidance
                    val stepIndex = guidance?.let { RouteGeometry.stepAt(it, nav.walk.progressM) } ?: 0
                    val step = guidance?.steps?.getOrNull(stepIndex)
                    // The menu stays where the top bar had it: the demo walk's pause and resume live in the drawer.
                    Row(verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(SnSpace.s2)) {
                        MenuButton(lang, onMenu = openMenu)
                        NavBanner(step, (step?.cumulativeM ?: 0.0) - nav.walk.progressM, nav.arrived, nav.destination, lang, Modifier.weight(1f))
                    }
                } else {
                    TopBar(lang, info?.name?.get(lang).orEmpty(), onMenu = openMenu, onSearch = { controller?.openSearch() })
                }
                if (state.teleportArmed) PromptBar(Str.pickTeleportPrompt.get(lang), Str.cancel.get(lang), onCancel = { controller?.armTeleport(false) })
                error?.let {
                    Text(
                        "${Str.loadFailed.get(lang)}: $it",
                        style = SnText.caption,
                        color = SnColor.dangerInk,
                        modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(SnRadius.md)).background(SnColor.dangerSoft).padding(SnSpace.s3),
                    )
                }
            }

            if (info != null && phase !is Phase.Search) {
                Column(
                    Modifier.align(Alignment.TopEnd).padding(top = with(density) { topPx.toDp() }, end = SnSpace.s3),
                    verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
                    horizontalAlignment = Alignment.End,
                ) {
                    FloorRail(info.floors, frame?.activeFloor ?: 0, routeFloors, lang, onFloor = { controller?.setFloor(it) })
                    val in3d = frame?.viewMode == MapFrame.VIEW_OBLIQUE_3D
                    MapControl(if (in3d) "2D" else "3D", (if (in3d) Str.view2d else Str.view3d).get(lang), onClick = { controller?.setMapMode(!in3d) })
                    if (nav != null && !nav.following && !nav.arrived) {
                        MapControl("◎", Str.recenter.get(lang), onClick = { controller?.setFollowing(true) })
                    }
                }
            }

            Column(Modifier.align(Alignment.BottomCenter).fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
                ToastPill(state.toast, lang, onDone = { controller?.consumeToast(it) }, modifier = Modifier.padding(bottom = SnSpace.s2))
                Box(Modifier.fillMaxWidth().onSizeChanged { bottomPx = it.height }) {
                    when (phase) {
                        Phase.Browse, is Phase.Search -> BrowseSheet(info, state.here?.floorShortName, lang)
                        is Phase.Detail -> DetailSheet(
                            phase.poi,
                            floorName(phase.poi.levelId),
                            lang,
                            onClose = { controller?.back() },
                            onDirections = { controller?.directions(phase.poi) },
                            onStartHere = { controller?.startFromHere(phase.poi) },
                        )
                        is Phase.Preview -> PreviewSheet(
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
            }

            if (phase is Phase.Search) {
                SearchPanel(
                    phase,
                    lang,
                    floorName,
                    onQuery = { controller?.setQuery(it) },
                    onPick = { controller?.selectPoi(it.poiId) },
                    onClose = { controller?.back() },
                )
            }
        }
    }
}
