package dev.kanizu.nav.ui

import android.Manifest
import android.app.Activity
import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.currentStateAsState
import dev.kanizu.nav.StationViewModel
import dev.kanizu.nav.state.FloorRailModel
import dev.kanizu.nav.core.MapFrame
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.map.MapOverlay
import dev.kanizu.nav.map.MarkerLayer
import dev.kanizu.nav.map.MapSurfaceView
import dev.kanizu.nav.map.obstaclesJson
import dev.kanizu.nav.state.Phase
import dev.kanizu.nav.state.RouteEndpoint
import dev.kanizu.nav.state.RouteEndpointSlot
import dev.kanizu.nav.state.StationController
import dev.kanizu.nav.state.ToastAction
import dev.kanizu.nav.state.UiState
import dev.kanizu.nav.state.WalkPacer
import dev.kanizu.nav.state.resolveTransitionMetadata
import java.io.File
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlinx.coroutines.delay

/**
 * The one screen: the map, the floating chrome over it, and a persistent
 * bottom sheet whose content follows the controller's phase. The menu is a
 * second sheet over it.
 */
@Composable
fun StaNaviApp(vm: StationViewModel) {
    val controller by vm.controller.collectAsState()
    val catalog by vm.catalog.collectAsState()
    val buildingLogos by vm.buildingLogos.collectAsState()
    val packages by vm.packages.collectAsState()
    val current by vm.current.collectAsState()
    val error by vm.error.collectAsState()
    val loading by vm.loading.collectAsState()
    val frame by vm.mapHost.frames.collectAsState()
    val onboarding by vm.onboarding.state.collectAsState()
    val state = controller?.let { active -> key(active) { active.state.collectAsState().value } } ?: UiState()
    val lang = state.lang
    val info = state.station
    val phase = state.phase
    val nav = phase as? Phase.Navigating
    val pickOnMap = phase as? Phase.PickOnMap

    var menuOpen by rememberSaveable { mutableStateOf(false) }
    val sheet = rememberSheetState()
    var navCompactHeightPx by remember { mutableFloatStateOf(0f) }
    val navCompactActive = nav != null && !nav.arrived
    LaunchedEffect(navCompactActive) {
        if (!navCompactActive) navCompactHeightPx = 0f
    }
    val context = LocalContext.current
    val sensorPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestMultiplePermissions(),
    ) {
        vm.refreshSensorPermissions()
        val locationOk = ContextCompat.checkSelfPermission(context, Manifest.permission.ACCESS_FINE_LOCATION) == PackageManager.PERMISSION_GRANTED ||
            ContextCompat.checkSelfPermission(context, Manifest.permission.ACCESS_COARSE_LOCATION) == PackageManager.PERMISSION_GRANTED
        controller?.onSensorPermissionResult(granted = locationOk)
    }
    val packagePicker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) {
            menuOpen = false
            vm.importPackage(uri)
        }
    }
    // A sidecar `.zip` of place content for the station on show (Storage Access Framework, no permission).
    val sidecarPicker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        uri?.let(vm::importSidecar)
    }
    val readHero: (String) -> ByteArray? = { poiId -> controller?.contentImage(poiId) }
    val localDensity = LocalDensity.current
    val localLayoutDirection = LocalLayoutDirection.current
    val density = localDensity.density
    val insets = remember { MapInsets() }
    val statusBarTopPx = WindowInsets.statusBars.getTop(localDensity).toFloat()
    val navBarBottomPx = WindowInsets.navigationBars.getBottom(localDensity).toFloat()
    val bottomSystemInsetPx = max(navBarBottomPx, WindowInsets.displayCutout.getBottom(localDensity).toFloat())
    val safeLeftPx = WindowInsets.safeDrawing.getLeft(localDensity, localLayoutDirection).toFloat()
    val safeRightPx = WindowInsets.safeDrawing.getRight(localDensity, localLayoutDirection).toFloat()
    val viewportWidthDp = insets.size.width / density
    val viewportHeightDp = insets.size.height / density
    val safeLeftDp = safeLeftPx / density
    val safeRightDp = safeRightPx / density
    val safeWidthDp = max(0f, viewportWidthDp - safeLeftDp - safeRightDp)
    val topInsetDp = statusBarTopPx / density
    val bottomInsetDp = bottomSystemInsetPx / density
    val navLayout = if (nav != null && insets.size.width > 0 && insets.size.height > 0) {
        navLayoutFor(
            heightDp = viewportHeightDp,
            safeWidthDp = safeWidthDp,
            topInsetDp = topInsetDp,
            bottomInsetDp = bottomInsetDp,
            fontScale = localDensity.fontScale,
        )
    } else {
        NavLayout.Stacked
    }
    val sideLaneDp = navCameraSidePaddingDp(
        layout = navLayout,
        viewportWidthDp = viewportWidthDp,
        safeLeftDp = safeLeftDp,
        safeRightDp = safeRightDp,
        navigating = nav != null,
        viewportHeightDp = viewportHeightDp,
        topInsetDp = topInsetDp,
        bottomInsetDp = bottomInsetDp,
        fontScale = localDensity.fontScale,
    )
    SideEffect {
        if (insets.sideLaneDp != sideLaneDp) insets.sideLaneDp = sideLaneDp
    }
    val controlsGapDp = if (navLayout == NavLayout.Stacked) SnSpace.s2 else SnSpace.s1
    val activeTransition = nav?.nav?.transition
    val resolvedTransition = remember(
        info?.stationId,
        info?.generation,
        nav?.plan,
        activeTransition,
        state.connectorViews,
    ) {
        activeTransition?.let { resolveTransitionMetadata(it, info, state.connectorViews) }
    }
    val controlObstaclesDp = insets.obstacles.entries
        .filter { it.key != "pip" }
        .map { (_, rect) -> floatArrayOf(rect[0] / density, rect[1] / density, rect[2] / density, rect[3] / density) }
    val pipFit = evaluateCutawayPipFit(
        viewportWidthDp = viewportWidthDp,
        viewportHeightDp = viewportHeightDp,
        safeLeftDp = safeLeftDp,
        safeRightDp = safeRightDp,
        topInsetDp = topInsetDp,
        bottomInsetDp = bottomInsetDp,
        fontScale = localDensity.fontScale,
        chromeBottomDp = insets.chromeBottom / density,
        sheetHeightDp = sheet.height / density,
        controlObstaclesDp = controlObstaclesDp,
        sideLaneDp = sideLaneDp,
    )
    val pipSuppressed = activeTransition != null && !pipFit.allowCollapsed

    // Framing fits what the chrome and the sheet leave of the map, clear of the controls floating over it. Only once
    // the sheet rests: the map holds still while it is dragged or springs, and a phase change that moves the sheet,
    // the chrome and the controls together is framed again once, when its sheet settles. The controller is told
    // once the sheet rests at its own phase's detent, even when that leaves the padding as it was: a package opened
    // over another's sheet waits for that to frame its blue dot.
    val laidOutController by rememberUpdatedState(controller)
    val laidOutPhase by rememberUpdatedState(phase)
    LaunchedEffect(insets, density) {
        snapshotFlow {
            resolveSettledMapLayout(
                controller = laidOutController,
                composedPhase = laidOutPhase,
                sheetKind = sheet.kind,
                sheetHeight = sheet.height,
                sheetSettled = sheet.settled,
                sheetTargetHeight = sheet.targetHeight,
                density = density,
                paddingFor = insets::padding,
                obstacles = { obstaclesJson(insets.obstacles.values.toList(), density) },
            )
        }
            .collect { chrome ->
                val (padding, obstacles, owner) = chrome ?: return@collect
                // Obstacles first: the padding's framing then keeps clear of them.
                vm.mapHost.setObstacles(obstacles)
                val (top, right, bottom, left) = padding
                vm.mapHost.setPadding(top, right, bottom, left)
                owner?.let(vm::onLayoutSettled)
            }
    }

    // The demo walk's clock: frame time, so it stops when the app is not on screen. One step a frame, and a
    // stall of the UI thread is paid back over the next frames, not in one jump (WalkPacer). It starts afresh
    // when the app comes back to the front, as the iOS shell's does: time spent in the background is not owed.
    // It also stops while the app is paused but visible (a system dialog over it): the map is suspended then
    // (MapHost.onPause) and draws nothing, as on iOS, where the display link that clocks the walk stops when the
    // app resigns active. A walk going on unseen would jump when the dialog closes.
    val resumed = LocalLifecycleOwner.current.lifecycle.currentStateAsState().value.isAtLeast(Lifecycle.State.RESUMED)
    val hostView = LocalView.current
    val keepAwake = nav != null && !nav.arrived && resumed
    DisposableEffect(hostView, keepAwake) {
        hostView.keepScreenOn = keepAwake
        onDispose { hostView.keepScreenOn = false }
    }

    LaunchedEffect(state.screenReaderCue?.id) {
        val cue = state.screenReaderCue ?: return@LaunchedEffect
        if (cue.text.isNotBlank()) {
            @Suppress("DEPRECATION")
            hostView.announceForAccessibility(cue.text)
        }
    }

    LaunchedEffect(state.pendingFieldTraceSharePath) {
        val path = state.pendingFieldTraceSharePath ?: return@LaunchedEffect
        controller?.consumeFieldTraceShare()
        shareFieldTrace(context, File(path))
    }

    LaunchedEffect(controller, nav?.walk?.playing == true, resumed) {
        val c = controller ?: return@LaunchedEffect
        if (nav?.walk?.playing != true || !resumed) return@LaunchedEffect
        val pacer = WalkPacer()
        var last = withFrameNanos { it }
        while (true) {
            val now = withFrameNanos { it }
            val step = pacer.step((now - last) / 1e9)
            last = now
            if (step > 0.0) c.tick(step)
        }
    }

    // An open trip reads its route warnings again now and then: outage data goes stale with time alone.
    LaunchedEffect(controller, nav != null, resumed) {
        val c = controller ?: return@LaunchedEffect
        if (nav == null || !resumed) return@LaunchedEffect
        while (true) {
            delay((StationController.WARNINGS_REFRESH_INTERVAL_S * 1000).toLong())
            c.refreshRouteWarnings()
        }
    }

    // The menu sheet takes its own back press (and the predictive back gesture) while it is open.
    BackHandler(enabled = phase != Phase.Browse || state.teleportArmed) {
        val closingOptions = nav?.optionsOpen == true
        controller?.back()
        if (closingOptions) sheet.lower()
    }
    // Composed later, so first: in any phase, back brings a pulled-up sheet down to where the phase opened it.
    BackHandler(enabled = pickOnMap == null && sheet.expanded) {
        if (nav?.optionsOpen == true) controller?.toggleNavOptions()
        sheet.lower()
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
                        onPointerDownChanged = vm::setMapPointerDown,
                    )
                },
                modifier = Modifier.fillMaxSize(),
            )
            MapOverlay(
                frame,
                catalog,
                lang,
                Modifier.fillMaxSize(),
                relocatedSeq = state.relocatedSeq,
                bitmapCache = vm.labelBitmapCache,
                buildingLogos = buildingLogos,
            )
            MarkerLayer(
                frame = frame,
                markers = state.markers,
                catalog = catalog,
                lang = lang,
                onTap = { controller?.onMarkerTap(it) },
                onResultPinTap = { controller?.onResultPinTap(it, catalog) },
                modifier = Modifier.fillMaxSize(),
            )

            val freeTopPx = insets.chromeBottom.coerceIn(0f, insets.size.height.toFloat())
            val freeBottomPx = (insets.size.height - navBarBottomPx).coerceAtLeast(freeTopPx)
            val pickCenterXPx = insets.size.width / 2f
            val pickCenterYPx = (freeTopPx + freeBottomPx) / 2f
            if (pickOnMap != null && insets.size.width > 0 && insets.size.height > 0) {
                val crosshairHalfPx = with(localDensity) { 24.dp.toPx() }
                MapPickCrosshair(
                    slot = pickOnMap.slot,
                    modifier = Modifier.offset {
                        IntOffset((pickCenterXPx - crosshairHalfPx).roundToInt(), (pickCenterYPx - crosshairHalfPx).roundToInt())
                    },
                )
            }

            Column(
                Modifier
                    .align(Alignment.TopCenter)
                    .fillMaxWidth()
                    .statusBarsPadding()
                    .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal))
                    .padding(horizontal = SnSpace.s3)
                    .padding(top = SnSpace.s2)
                    // Under a sheet pulled over the map nothing here can be reached by touch, so not by TalkBack either.
                    .then(if (pickOnMap == null && sheet.covering) Modifier.clearAndSetSemantics { } else Modifier),
                verticalArrangement = Arrangement.spacedBy(controlsGapDp),
            ) {
                Column(
                    Modifier.onGloballyPositioned { insets.chromeBottom = it.positionInRoot().y + it.size.height },
                    verticalArrangement = Arrangement.spacedBy(SnSpace.s2),
                ) {
                    if (pickOnMap != null) {
                        val prompt = when (pickOnMap.slot) {
                            RouteEndpointSlot.Origin -> Str.pickStartOnMapPrompt
                            RouteEndpointSlot.Destination -> Str.pickDestinationOnMapPrompt
                        }.get(lang)
                        PromptBar(
                            text = prompt,
                            cancel = Str.cancel.get(lang),
                            onCancel = { controller?.back() },
                            confirm = Str.confirm.get(lang),
                            onConfirm = { controller?.confirmMapPick(pickCenterXPx / density, pickCenterYPx / density) },
                        )
                    } else {
                        TopChrome(
                            state,
                            onMenu = { menuOpen = true },
                            onSearch = { controller?.openSearch() },
                            heroForPoi = { poiId -> rememberHeroPhoto(vm.heroPhotos, state.placeContent, poiId, readHero) },
                            layout = navLayout,
                            resolvedTransition = resolvedTransition,
                        )
                        if (state.teleportArmed) PromptBar(Str.pickTeleportPrompt.get(lang), Str.cancel.get(lang), onCancel = { controller?.armTeleport(false) })
                    }
                    val failure = error
                    // With no station on show the failure is all there is: it stays as a banner. A failed
                    // switch over a working station is reported once in an alert instead.
                    if (failure != null && info == null) {
                        ErrorBanner("${Str.loadFailed.get(lang)}: $failure")
                    } else if (info == null) {
                        LoadingPill(Str.loading.get(lang))
                    }
                }
                Row(verticalAlignment = Alignment.Top) {
                    val traceStartMono = state.fieldTraceStartedMonotonicMs
                    Box(modifier = Modifier.weight(1f), contentAlignment = Alignment.TopStart) {
                        if (state.fieldTraceRecording && traceStartMono != null) {
                            FieldTraceHudPill(
                                startedMonotonicMs = traceStartMono,
                                markCount = state.fieldTraceMarkCount,
                                lang = lang,
                                onMark = { controller?.recordFieldTraceMark() },
                                onStop = { controller?.setFieldTraceRecording(false) },
                                onSnapshotPoll = { controller?.pollFieldTraceSnapshot() },
                                onObstacle = { name, rect -> if (rect != null) insets.obstacles[name] = rect else insets.obstacles.remove(name) },
                                modifier = Modifier.padding(end = SnSpace.s2),
                            )
                        }
                    }
                    if (info != null && phase !is Phase.Search) {
                        val in3d = frame?.viewMode == MapFrame.VIEW_OBLIQUE_3D
                        val rail = remember(info) { FloorRailModel.railFloors(info) }
                        val floorOfLevel = remember(info) { info.levels.mapNotNull { l -> l.floor?.let { l.levelId to it } }.toMap() }
                        val hereFloor = state.here?.levelId?.let { floorOfLevel[it] }
                        // A category's results, per storey: badged on the rail and on the steppers past it.
                        val counts = (phase as? Phase.Results)?.takeIf { it.categoryId != null }?.results
                            ?.mapNotNull { floorOfLevel[it.levelId] }?.groupingBy { it }?.eachCount().orEmpty()
                        val controlsAvailableDp = mapControlsAvailableHeightPx(
                            viewportHeightPx = insets.size.height.toFloat(),
                            chromeBottomPx = insets.chromeBottom,
                            sheetHeightPx = sheet.height,
                            bottomInsetPx = bottomSystemInsetPx,
                            topGapPx = with(localDensity) { controlsGapDp.toPx() },
                            bottomClearancePx = with(localDensity) { controlsGapDp.toPx() },
                            hasSheet = pickOnMap == null,
                        )?.let { it / density }
                        val previewRailFloors = (phase as? Phase.Preview)?.floors?.mapNotNull { it.floorIndex }?.toSet()?.takeIf { it.isNotEmpty() && !in3d }
                        val shownFloorCount = if (previewRailFloors == null) rail.size else rail.count { it.index in previewRailFloors }
                        val showControls = navControlsFit(
                            navigating = nav != null,
                            availableHeightDp = controlsAvailableDp,
                            floorCount = shownFloorCount,
                        )
                        val controlsMaxHeight = when {
                            navLayout != NavLayout.Stacked -> COMPACT_FLOOR_CHIP_HEIGHT_DP.dp
                            controlsAvailableDp != null -> controlsAvailableDp.dp
                            else -> Dp.Unspecified
                        }
                        if (showControls) {
                            MapControls(
                                floors = info.floors,
                                rail = rail,
                                counts = counts,
                                cutawayMode = state.cutawayMode,
                                explode = state.explode,
                                onCutawayMode = { controller?.setCutawayMode(it) },
                                onExplode = { controller?.setExplode(it) },
                                activeFloor = frame?.activeFloor ?: 0,
                                routeFloors = routeFloors,
                                // A route paged floor by floor in the plan: the rail offers only its storeys.
                                railFloors = previewRailFloors,
                                is3D = in3d,
                                showRecenter = nav != null && !nav.following && !nav.arrived,
                                lang = lang,
                                onFloor = { controller?.setFloor(it) },
                                onMode = { controller?.setMapMode(!in3d) },
                                onRecenter = { controller?.setFollowing(true) },
                                // Labels stay out from under the controls, and framing keeps clear of them.
                                onObstacle = { name, rect -> if (rect != null) insets.obstacles[name] = rect else insets.obstacles.remove(name) },
                                navigating = nav != null,
                                hereFloor = hereFloor,
                                cameraAzimuthRad = state.cameraAzimuthRad,
                                onLocate = { controller?.locate() },
                                onResetNorth = { controller?.resetNorth(is3D = in3d) },
                                maxHeight = controlsMaxHeight,
                                primaryControlsOnly = navPrimaryControlsOnly(
                                    layout = navLayout,
                                    safeWidthDp = safeWidthDp,
                                    navigating = nav != null,
                                    viewportHeightDp = viewportHeightDp,
                                    topInsetDp = topInsetDp,
                                    bottomInsetDp = bottomInsetDp,
                                    fontScale = localDensity.fontScale,
                                ),
                            )
                        }
                    }
                }
            }

            if (pickOnMap == null) {
                val pipBottomPadDp = ((sheet.height / density).coerceAtLeast(0f) + PIP_SHEET_GAP_DP).dp
                CutawayPipOverlay(
                    transition = if (pipFit.allowCollapsed) activeTransition else null,
                    pipReady = frame?.pipReady == true,
                    lang = lang,
                    onObstacle = { name, rect -> if (rect != null) insets.obstacles[name] = rect else insets.obstacles.remove(name) },
                    onSetPip = { payload -> vm.mapHost.setPip(payload) },
                    allowExpand = pipFit.allowExpanded,
                    resolvedTransition = resolvedTransition,
                    modifier = Modifier
                        .align(Alignment.BottomStart)
                        .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal))
                        .padding(start = SnSpace.s3, bottom = pipBottomPadDp),
                )
            }

            ScreenReaderCueAnnouncer(
                cue = state.screenReaderCue,
                modifier = Modifier.align(Alignment.TopStart),
            )

            if (pickOnMap == null) {
                val activeLevelId = info?.floors?.getOrNull(frame?.activeFloor ?: 0)?.canonicalLevelId ?: state.here?.levelId
                StationSheet(
                    SheetKind.of(phase),
                    sheet,
                    lang,
                    minOpenHeightPx = if (navCompactActive) navCompactHeightPx else 0f,
                    useMeasuredNavOpen = navLayout != NavLayout.Stacked,
                ) {
                    when (phase) {
                        Phase.Browse -> BrowseContent(
                            station = info,
                            here = state.here?.floorShortName,
                            categories = state.categories,
                            allCategories = state.allCategories,
                            lang = lang,
                            onCategory = { controller?.openCategory(it) },
                            positionStatus = state.positionStatus,
                            zoneAmbiguous = state.here?.zoneAmbiguous == true,
                            suggestedLevelId = state.here?.suggestedLevelId,
                            floorName = floorName,
                            onZonePrompt = { controller?.openZoneDialog() },
                            onConfirmArrivedFloor = { controller?.confirmArrivedFloor(it) },
                            mySpots = state.mySpots,
                            onOpenMySpots = { controller?.openMySpots() },
                            onOpenSavedSpot = { controller?.openSavedSpot(it) },
                        )
                        is Phase.Search -> SearchContent(
                            phase = phase,
                            lang = lang,
                            floorName = floorName,
                            canUseCurrentLocation = state.canUseCurrentLocation,
                            hereFloor = state.here?.floorShortName,
                            onQuery = { controller?.setQuery(it) },
                            onSubmit = { controller?.submitSearch() },
                            onPick = { controller?.selectPoi(it.poiId) },
                            onCurrentLocation = { controller?.selectCurrentLocationForEndpoint() },
                            onPickOnMap = { controller?.beginMapPick() },
                            onCancel = { controller?.back() },
                            mySpots = state.mySpots,
                            onPickSavedSpot = { controller?.openSavedSpot(it) },
                        )
                        is Phase.Results -> ResultsContent(
                            phase = phase,
                            hasZones = state.hasZones,
                            floorName = floorName,
                            lang = lang,
                            onFilter = { controller?.setResultFilter(it, activeLevelId = activeLevelId) },
                            onPick = { controller?.selectPoi(it.poiId) },
                            onRoute = { controller?.directions(it) },
                            onClose = { controller?.back() },
                            content = state.placeContent,
                            heroFor = { rememberHeroPhoto(vm.heroPhotos, state.placeContent, it.poiId, readHero) },
                            hasPosition = state.canUseCurrentLocation,
                        )
                        Phase.MySpots -> MySpotsContent(
                            spots = state.mySpots,
                            lang = lang,
                            onOpen = { controller?.openSavedSpot(it) },
                            onRouteTo = { controller?.routeToSavedSpot(it) },
                            onStartFrom = { controller?.startFromSavedSpot(it) },
                            onRename = { id, name -> controller?.renameMySpot(id, name) },
                            onRemove = { controller?.removeMySpot(it) },
                            onClose = { controller?.back() },
                        )
                        is Phase.Detail -> {
                            val saved = state.mySpots.firstOrNull { it.poi?.poiId == phase.poi.poiId }?.spot
                            DetailContent(
                                phase.poi,
                                floorName(phase.poi.levelId),
                                lang,
                                onClose = { controller?.back() },
                                onDirections = { controller?.directions(phase.poi) },
                                onStartHere = { controller?.startFromHere(phase.poi) },
                                savedSpot = saved,
                                onToggleSave = { controller?.toggleSavePoi(phase.poi) },
                                onRenameSpot = { id, name -> controller?.renameMySpot(id, name) },
                                content = state.placeContent[phase.poi.poiId],
                                hero = rememberHeroPhoto(vm.heroPhotos, state.placeContent, phase.poi.poiId, readHero),
                            )
                        }
                        is Phase.Designated -> {
                            val saved = state.mySpots.firstOrNull {
                                (phase.point.savedSpotId != null && it.spot.id == phase.point.savedSpotId) ||
                                    (it.spot.poiId == null && it.resolvedLevelId == phase.point.levelId && kotlin.math.hypot(it.eastM - phase.point.x, it.northM - phase.point.y) < 0.5)
                            }?.spot
                            DesignatedContent(
                                floorName = phase.point.floorShortName ?: floorName(phase.point.levelId).takeIf { it != "—" },
                                lang = lang,
                                onClose = { controller?.back() },
                                onDirections = { controller?.directionsToPoint() },
                                onStartHere = { controller?.startFromPoint() },
                                savedSpot = saved,
                                onToggleSave = { controller?.toggleSavePoint(phase.point) },
                                onRenameSpot = { id, name -> controller?.renameMySpot(id, name) },
                            )
                        }
                        is Phase.Preview -> PreviewContent(
                            phase = phase,
                            floorNames = floorName,
                            lang = lang,
                            onClose = { controller?.back() },
                            onEditEndpoint = { controller?.editEndpoint(it) },
                            onSwap = { controller?.swapEndpoints() },
                            onProfile = { controller?.setProfile(it) },
                            onPreferIndoor = { controller?.setPreferIndoor(it) },
                            onStart = { controller?.startNav() },
                            onPickWhereIAm = { controller?.openFixSheet() },
                            heroForPoi = { poiId -> rememberHeroPhoto(vm.heroPhotos, state.placeContent, poiId, readHero) },
                        )
                        is Phase.Navigating -> {
                            val raiseReason = navRaiseReason(phase)
                            // Saved, so a recreated activity doesn't re-raise a sheet the user dragged down.
                            var raisedFor by rememberSaveable { mutableStateOf<String?>(null) }
                            LaunchedEffect(raiseReason) {
                                if (raiseReason != null && raiseReason != raisedFor && !sheet.expanded) sheet.expand()
                                raisedFor = raiseReason
                            }
                            val destPoi = (phase.destination as? RouteEndpoint.Place)?.poi
                            val destPoint = (phase.destination as? RouteEndpoint.Picked)?.point
                            val destSavedSpot = when {
                                destPoi != null -> state.mySpots.firstOrNull { it.poi?.poiId == destPoi.poiId }?.spot
                                destPoint != null -> state.mySpots.firstOrNull {
                                    (destPoint.savedSpotId != null && it.spot.id == destPoint.savedSpotId) ||
                                        (it.spot.poiId == null && it.resolvedLevelId == destPoint.levelId && kotlin.math.hypot(it.eastM - destPoint.x, it.northM - destPoint.y) < 0.5)
                                }?.spot
                                else -> null
                            }
                            val destContent = destPoi?.let { state.placeContent[it.poiId] }
                            val destHero = destPoi?.let { rememberHeroPhoto(vm.heroPhotos, state.placeContent, it.poiId, readHero) }
                            val onToggleSaveDest: (() -> Unit)? = when {
                                destPoi != null -> ({ controller?.toggleSavePoi(destPoi) })
                                destPoint != null -> ({ controller?.toggleSavePoint(destPoint) })
                                else -> null
                            }
                            NavHud(
                                phase = phase,
                                nowMs = System.currentTimeMillis(),
                                lang = lang,
                                onOverview = { following -> controller?.setFollowing(following) },
                                onEnd = { controller?.endNav() },
                                floorNames = floorName,
                                onToggleOptions = {
                                    val opening = !phase.optionsOpen
                                    controller?.toggleNavOptions()
                                    applyNavOptionsToggleToSheet(opening = opening, sheet = sheet)
                                },
                                onSelectProfile = { controller?.setNavOptions(profile = it) },
                                onPreferIndoor = { controller?.setNavOptions(preferIndoor = it) },
                                onTogglePlaying = { controller?.setPlaying(!phase.walk.playing) },
                                onStepPrev = { controller?.navStepPrev() },
                                onStepNext = { controller?.navStepNext() },
                                onConfirmFloor = { controller?.confirmFloor(it) },
                                onConfirmArrivedFloor = { controller?.confirmArrivedFloor(it) },
                                suggestedLevelId = state.here?.suggestedLevelId,
                                positionStatus = state.positionStatus,
                                zoneAmbiguous = state.here?.zoneAmbiguous == true,
                                onZonePrompt = { controller?.openZoneDialog() },
                                onAcceptReroute = { controller?.acceptReroute() },
                                onDismissReroute = { controller?.dismissReroute() },
                                onConfirmArrival = { controller?.confirmArrival() },
                                onFixPosition = { controller?.openFixSheet() },
                                onBlockConnector = { controller?.blockCurrentConnector() },
                                onPeekFloor = { idx, levelId -> controller?.peekRouteFloor(idx, levelId) },
                                voicePref = state.voicePref,
                                hapticsEnabled = state.hapticsEnabled,
                                prepareHaptics = state.prepareHaptics,
                                isHeadphones = vm.isHeadphonesConnected(),
                                onVoicePref = { controller?.setVoicePref(it) },
                                onHapticsEnabled = { controller?.setHapticsEnabled(it) },
                                onPrepareHaptics = { controller?.setPrepareHaptics(it) },
                                savedSpot = destSavedSpot,
                                destinationContent = destContent,
                                destinationHero = destHero,
                                heroForPoi = { poiId -> rememberHeroPhoto(vm.heroPhotos, state.placeContent, poiId, readHero) },
                                onToggleSaveDestination = onToggleSaveDest,
                                onViewDetails = destPoi?.let { ({ controller?.openArrivedDetails() }) },
                                showDemoControls = state.showDemoControls,
                                liveSensorsEnabled = state.liveSensorsEnabled,
                                onScrub = { controller?.scrubDemoProgress(it) },
                                onCompactHeightPx = { navCompactHeightPx = it },
                                layout = navLayout,
                                pipSuppressed = pipSuppressed,
                                sheetExpanded = sheet.expanded,
                                resolvedTransition = resolvedTransition,
                            )
                        }
                        is Phase.PickOnMap -> Unit
                    }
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
                    onImportPackage = { packagePicker.launch(arrayOf("*/*")) },
                    onLang = vm::setLang,
                    onAutoWalk = { controller?.setAutoWalk(it) },
                    onShowDemoControls = { controller?.setShowDemoControls(it) },
                    onSpeed = { controller?.setSpeed(it) },
                    onPlaying = { controller?.setPlaying(it) },
                    onTeleport = { controller?.armTeleport() },
                    onResetHome = { controller?.resetHome() },
                    isHeadphones = vm.isHeadphonesConnected(),
                    onVoicePref = { controller?.setVoicePref(it) },
                    onHapticsEnabled = { controller?.setHapticsEnabled(it) },
                    onPrepareHaptics = { controller?.setPrepareHaptics(it) },
                    onTestHaptic = { controller?.previewHaptic(it) },
                    onLiveSensorsEnabled = { enabled ->
                        if (enabled) {
                            val locationOk = ContextCompat.checkSelfPermission(context, Manifest.permission.ACCESS_FINE_LOCATION) == PackageManager.PERMISSION_GRANTED ||
                                ContextCompat.checkSelfPermission(context, Manifest.permission.ACCESS_COARSE_LOCATION) == PackageManager.PERMISSION_GRANTED
                            if (!locationOk) {
                                val needed = buildList {
                                    add(Manifest.permission.ACCESS_FINE_LOCATION)
                                    add(Manifest.permission.ACCESS_COARSE_LOCATION)
                                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q &&
                                        ContextCompat.checkSelfPermission(context, Manifest.permission.ACTIVITY_RECOGNITION) != PackageManager.PERMISSION_GRANTED
                                    ) {
                                        add(Manifest.permission.ACTIVITY_RECOGNITION)
                                    }
                                }
                                sensorPermissionLauncher.launch(needed.toTypedArray())
                            } else {
                                controller?.setLiveSensorsEnabled(true)
                            }
                        } else {
                            controller?.setLiveSensorsEnabled(false)
                        }
                    },
                    onTripRecordingEnabled = { controller?.setTripRecordingEnabled(it) },
                    onAppVersionTap = { controller?.onAppVersionTap() },
                    onFieldTraceRecording = { controller?.setFieldTraceRecording(it) },
                    onExportLastTrace = {
                        state.lastFieldTracePath?.let { path -> shareFieldTrace(context, File(path)) }
                    },
                    onOpenTutorial = { vm.onboarding.openTutorial() },
                    onOpenMySpots = { controller?.openMySpots() },
                    onLoadPlaceContent = { sidecarPicker.launch(arrayOf("application/zip", "application/x-zip-compressed", "application/octet-stream")) },
                    onClearPlaceContent = vm::clearSidecar,
                    isUsingGlesFallback = vm.isUsingGlesFallback,
                    onResetGpuBackend = vm::resetGpuBackendFallback,
                )
            }

            if (state.fixSheetOpen) {
                FixLocationSheet(
                    quickPicks = state.quickPicks,
                    hasZones = state.hasZones,
                    zoneAmbiguous = state.here?.zoneAmbiguous == true,
                    floorNames = floorName,
                    lang = lang,
                    onPick = { controller?.applyQuickPick(it) },
                    onConfirmZone = { controller?.confirmZone(it) },
                    onTapOnMap = { controller?.startMapTeleportFromFixSheet() },
                    onClose = { controller?.closeFixSheet() },
                    onScanAnchor = { controller?.scanAnchor(it, asCode = true) == true },
                    onClearPosition = if (state.here != null) ({ controller?.requestClearPosition() }) else null,
                )
            }

            state.toast?.let { toast ->
                val toastOffsetPx = if (pickOnMap == null) (sheet.height + with(localDensity) { 12.dp.toPx() }).roundToInt() else with(localDensity) { 24.dp.toPx() }.roundToInt()
                Box(
                    Modifier
                        .align(Alignment.BottomCenter)
                        .offset { IntOffset(0, -toastOffsetPx) }
                        .padding(horizontal = SnSpace.s4),
                ) {
                    ToastPill(
                        toast = toast,
                        lang = lang,
                        onDone = { id -> controller?.consumeToast(id) },
                        onAction = { action ->
                            when (action) {
                                ToastAction.UndoEndNav -> controller?.undoEndNav()
                                ToastAction.OpenSettings -> {
                                    val intent = Intent(
                                        Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                                        Uri.fromParts("package", context.packageName, null),
                                    ).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                                    runCatching { context.startActivity(intent) }
                                }
                            }
                        },
                    )
                }
            }

            if (state.noPositionDialogOpen) {
                SnChoiceDialog(
                    title = Str.noPosition.get(lang),
                    body = Str.noPositionBody.get(lang),
                    choices = listOf(
                        DialogChoice(
                            id = "dialog.noPosition.pick",
                            label = Str.pickWhereIAm.get(lang),
                            kind = ButtonKind.Primary,
                            onSelect = { controller?.openFixSheet() },
                        ),
                    ),
                    lang = lang,
                    onCancel = { controller?.dismissNoPositionDialog() },
                    tag = "dialog.noPosition",
                )
            }

            if (state.zoneDialogOpen) {
                SnChoiceDialog(
                    title = Str.zoneAmbiguousPrompt.get(lang),
                    body = Str.zoneAmbiguousBody.get(lang),
                    choices = listOf(
                        DialogChoice(
                            id = "dialog.zone.inside",
                            label = Str.paidZone.get(lang),
                            kind = ButtonKind.Primary,
                            onSelect = { controller?.confirmZone(paid = true) },
                        ),
                        DialogChoice(
                            id = "dialog.zone.outside",
                            label = Str.freeZone.get(lang),
                            kind = ButtonKind.Tinted,
                            onSelect = { controller?.confirmZone(paid = false) },
                        ),
                    ),
                    lang = lang,
                    onCancel = { controller?.dismissZoneDialog() },
                    tag = "dialog.zone",
                )
            }

            if (state.clearPositionConfirmOpen) {
                SnConfirmDialog(
                    title = Str.clearPosition.get(lang),
                    body = Str.clearPositionConfirm.get(lang),
                    confirmLabel = Str.clearPosition.get(lang),
                    lang = lang,
                    destructive = true,
                    onConfirm = { controller?.confirmClearPosition() },
                    onCancel = { controller?.dismissClearPositionConfirm() },
                    tag = "dialog.clearPosition",
                )
            }

            val alertFailure = error
            if (alertFailure != null && info != null) {
                SnAlertDialog(
                    title = Str.loadFailed.get(lang),
                    body = alertFailure,
                    lang = lang,
                    onDismiss = vm::dismissError,
                    tag = "dialog.loadFailed",
                )
            }

            if (loading) {
                LoadingOverlay(Str.loadingStation.get(lang))
            }

            if (!onboarding.termsAccepted) {
                TermsConsentModal(
                    lang = lang,
                    onAgree = { vm.onboarding.acceptTerms() },
                )
            } else if (onboarding.tutorialOpen) {
                OnboardingTutorialModal(
                    lang = lang,
                    onComplete = { vm.onboarding.completeTutorial() },
                )
            }
        }
    }
}

private fun shareFieldTrace(context: Context, file: File) {
    if (!file.exists()) return
    val uri = runCatching {
        FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", file)
    }.getOrNull() ?: return
    val send = Intent(Intent.ACTION_SEND).apply {
        type = "application/x-ndjson"
        putExtra(Intent.EXTRA_STREAM, uri)
        putExtra(Intent.EXTRA_SUBJECT, file.name)
        clipData = ClipData.newRawUri(file.name, uri)
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    }
    val chooser = Intent.createChooser(send, file.name).apply {
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        if (context !is Activity) addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    }
    runCatching { context.startActivity(chooser) }
}

/**
 * Snapshot of settled map-chrome geometry ready to apply to [dev.kanizu.nav.map.MapHost] and
 * report to [owner].
 */
internal data class SettledMapLayout(
    val padding: List<Float>,
    val obstacles: String,
    val owner: StationController?,
)

internal fun resolveSettledMapLayout(
    controller: StationController?,
    composedPhase: Phase,
    sheetKind: SheetKind?,
    sheetHeight: Float,
    sheetSettled: Boolean,
    sheetTargetHeight: Float?,
    density: Float,
    paddingFor: (density: Float, sheetHeight: Float) -> List<Float>?,
    obstacles: () -> String,
): SettledMapLayout? {
    val activePhase = controller?.state?.value?.phase ?: composedPhase
    val isPickOnMap = activePhase is Phase.PickOnMap
    val composedPickOnMap = composedPhase is Phase.PickOnMap
    // Reject any transient frame where the active controller's sheet mode disagrees with the composed phase.
    if (isPickOnMap != composedPickOnMap || (!isPickOnMap && SheetKind.of(activePhase) != SheetKind.of(composedPhase))) {
        return null
    }
    if (!isPickOnMap) {
        val expectedKind = SheetKind.of(activePhase)
        if (!sheetSettled || sheetKind != expectedKind || sheetTargetHeight == null || abs(sheetHeight - sheetTargetHeight) >= 0.5f) {
            return null
        }
    }
    val effectiveSheetHeight = if (isPickOnMap) 0f else sheetHeight
    val padding = paddingFor(density, effectiveSheetHeight) ?: return null
    return SettledMapLayout(padding, obstacles(), controller)
}

/**
 * Where the floating chrome ends, in pixels of the window; with the sheet's height, the map frames into what is
 * below it. The same limits as the iOS shell's `MapHost.currentViewport`. The controls floating over the map
 * (the floor rail, the 2D/3D and re-centre buttons) are obstacles, not padding: each covers part of an edge.
 */
internal class MapInsets {
    var size by mutableStateOf(IntSize.Zero)
    var chromeBottom by mutableFloatStateOf(0f)
    /** Snapshot-backed horizontal side lane (dp) reserved beside a single-row compact control strip. */
    var sideLaneDp by mutableStateOf(SideLaneDp())
    /** Each control on show by name, `[left, top, right, bottom]` in pixels of the window (the map fills it). */
    val obstacles = mutableStateMapOf<String, FloatArray>()

    /**
     * The points the chrome and a sheet [sheetHeight] pixels tall cover at the top, right, bottom and left, from
     * whole pixels so that a spring's last fractions of one change nothing. Null before layout.
     */
    fun padding(density: Float, sheetHeight: Float): List<Float>? {
        val width = size.width.toFloat()
        val height = size.height.toFloat()
        if (width < 1 || height < 1) return null
        // The sheet's real height, but at most MAX_BOTTOM of the view, and never so much with the chrome that no map is left to frame into.
        val bottom = min(max(0f, sheetHeight), height * MAX_BOTTOM).roundToInt()
        val top = max(0f, minOf(chromeBottom, height / 2, height * (1 - MIN_FRAMED_HEIGHT) - bottom)).roundToInt()
        val maxHorizontal = (width * (1 - MIN_FRAMED_WIDTH)).roundToInt()
        val left = max(0f, sideLaneDp.leftDp * density).roundToInt().coerceAtMost(maxHorizontal)
        val right = max(0f, sideLaneDp.rightDp * density).roundToInt().coerceAtMost((maxHorizontal - left).coerceAtLeast(0))
        return listOf(top / density, right / density, bottom / density, left / density)
    }

    private companion object {
        /** The most of the view's height the sheet may pad off; a taller sheet hides the rest of the map anyway. */
        const val MAX_BOTTOM = 0.7f
        /** The least of the view's height left to frame into after padding. */
        const val MIN_FRAMED_HEIGHT = 0.25f
        /** The least of the view's width left to frame into after horizontal side padding. */
        const val MIN_FRAMED_WIDTH = 0.25f
    }
}
