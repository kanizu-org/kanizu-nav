import SwiftUI
import UIKit

/// The one screen: the map, the floating chrome over it, and a persistent
/// bottom sheet whose content follows the controller's phase.
struct StationScreen: View {
    let store: StationStore
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    /// Not one of the browse detents, so the sheet opens at the browse default (StationSheet falls back to it).
    @State private var detent: PresentationDetent = .large
    @State private var sheetPresented = false
    @State private var menuOpen = false
    @State private var shareItem: ShareTraceItem?
    @State private var floorTaps = 0
    @State private var chromeBottom: CGFloat = 0
    @State private var safeFrame: CGRect = .zero

    private var diagnosticsEnabled: Bool { UserDefaults.standard.bool(forKey: "KNZDiagnostics") }

    var body: some View {
        let controller = store.controller
        let state = controller?.state ?? UiState()
        let lang = state.lang
        let navigation = state.phase.navigation
        let pickOnMap = state.phase.mapPick
        let onboardingActive = store.onboarding.isActive
        // A failed switch over a working station is reported once in an alert; with no station the banner stays.
        let loadFailure = state.station == nil ? nil : store.error
        // The sheet is already down while loading; it stays down while the failure is read, so the alert
        // can sit in this ZStack instead of fighting a presented sheet.
        let shouldShowSheet = pickOnMap == nil && !onboardingActive && !store.loading && loadFailure == nil
        let freeTop = min(max(chromeBottom, safeFrame.minY), safeFrame.maxY)
        let freeBottom = max(safeFrame.maxY, freeTop)
        let pickCenterX = safeFrame.midX
        let pickCenterY = (freeTop + freeBottom) / 2
        ZStack(alignment: .top) {
            MapViewRepresentable(
                host: store.mapHost,
                label: "\(Str.stationMap.get(lang)) · \(state.station?.name.get(lang) ?? "")",
                onTap: { point in store.controller?.onMapTap(x: Double(point.x), y: Double(point.y)) },
                onUserGesture: { store.controller?.onUserGesture() }
            )
            .ignoresSafeArea()

            MapOverlay(
                frames: store.mapHost.frames,
                catalog: store.catalog,
                lang: lang,
                relocatedSeq: state.relocatedSeq,
                externalBitmapCache: store.labelBitmapCache,
                buildingLogos: store.buildingLogos
            )
                .ignoresSafeArea()

            MarkerLayer(
                frames: store.mapHost.frames,
                markers: state.markers,
                catalog: store.catalog,
                lang: lang,
                onTap: { store.controller?.onMarkerTap($0) },
                onResultPinTap: { store.controller?.onResultPinTap($0, catalog: store.catalog) }
            )
            .ignoresSafeArea()

            if let pickOnMap, safeFrame.width > 0, safeFrame.height > 0 {
                Color.clear
                    .ignoresSafeArea()
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
                    .overlay {
                        GeometryReader { geo in
                            let frame = geo.frame(in: .global)
                            MapPickCrosshair(slot: pickOnMap.slot)
                                .position(
                                    x: pickCenterX - frame.minX,
                                    y: pickCenterY - frame.minY
                                )
                        }
                        .allowsHitTesting(false)
                    }
            }

            VStack(alignment: .leading, spacing: SnSpace.s2) {
                VStack(alignment: .leading, spacing: SnSpace.s2) {
                    if let pickOnMap {
                        let prompt = (pickOnMap.slot == .origin ? Str.pickStartOnMapPrompt : Str.pickDestinationOnMapPrompt).get(lang)
                        PromptBar(
                            text: prompt,
                            cancel: Str.cancel.get(lang),
                            confirm: Str.confirm.get(lang),
                            onConfirm: { controller?.confirmMapPick(x: Double(pickCenterX), y: Double(pickCenterY)) },
                            onCancel: { controller?.back() }
                        )
                    } else {
                        TopChrome(
                            state: state,
                            onMenu: { menuOpen = true },
                            onSearch: { controller?.openSearch() },
                            loadHero: { await store.heroPhoto(for: $0) }
                        )
                        if state.teleportArmed {
                            PromptBar(text: Str.pickTeleportPrompt.get(lang), cancel: Str.cancel.get(lang), onCancel: { controller?.armTeleport(false) })
                        }
                    }
                    if let error = store.error, state.station == nil {
                        ErrorBanner(text: "\(Str.loadFailed.get(lang)): \(error)")
                    } else if store.loading && state.station == nil {
                        ProgressView(Str.loading.get(lang))
                            .padding(SnSpace.s3)
                            .material(RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
                    }
                }
                .reportFrame(\.maxY) { bottom in
                    chromeBottom = bottom
                    store.mapHost.setInsets(chromeBottom: bottom)
                }

                HStack(alignment: .top) {
                    if state.fieldTraceRecording, let startMono = state.fieldTraceStartedMonotonicMs {
                        FieldTraceHudPill(
                            startedMonotonicMs: startMono,
                            markCount: state.fieldTraceMarkCount,
                            lang: lang,
                            onMark: { controller?.recordFieldTraceMark() },
                            onStop: { controller?.setFieldTraceRecording(false) },
                            onSnapshotPoll: { controller?.pollFieldTraceSnapshot() },
                            onObstacle: { name, frame in store.mapHost.setObstacle(name, frame) }
                        )
                    }
                    Spacer(minLength: 0)
                    if let info = state.station, !isSearching(state.phase) {
                        MapControls(
                            floors: info.floors,
                            rail: FloorRailModel.railFloors(info),
                            activeFloor: store.mapHost.frames.activeFloor,
                            routeFloors: routeFloors(state),
                            railFloors: railFloors(state),
                            navigating: navigation != nil,
                            is3D: store.mapHost.frames.is3D,
                            showRecenter: navigation.map { !$0.following && !$0.arrived } ?? false,
                            lang: lang,
                            counts: floorCounts(state),
                            cutawayMode: state.cutawayMode,
                            explode: state.explode,
                            hereFloor: hereFloor(state),
                            cameraAzimuthRad: state.cameraAzimuthRad,
                            onFloor: { floor in
                                floorTaps += 1
                                controller?.setFloor(floor)
                            },
                            onMode: { controller?.setMapMode(threeD: !store.mapHost.frames.is3D) },
                            onCutawayMode: { controller?.setCutawayMode($0) },
                            onExplode: { controller?.setExplode($0) },
                            onRecenter: { controller?.setFollowing(true) },
                            onLocate: { controller?.locate() },
                            onResetNorth: { controller?.resetNorth(is3D: store.mapHost.frames.is3D) },
                            // Labels stay out from under the controls, and framing keeps clear of them.
                            onObstacle: { name, frame in store.mapHost.setObstacle(name, frame) }
                        )
                    }
                }
                if diagnosticsEnabled {
                    // Read by the UI test: whether frames reach the screen.
                    Text(store.mapHost.frames.diagnostics)
                        .font(.caption2.monospaced())
                        .foregroundStyle(SnColor.ink3)
                        .accessibilityIdentifier("map.diagnostics")
                }
                Spacer(minLength: 0)
                // Toast and PiP share one bottom-aligned layer: each keeps its own clearance, so a toast
                // never shifts the PiP (or the GPU rect it reports).
                ZStack(alignment: .bottom) {
                    if pickOnMap == nil {
                        HStack {
                            CutawayPipOverlay(
                                transition: navigation?.nav?.transition,
                                pipReady: store.mapHost.frames.pipReady,
                                lang: lang,
                                onObstacle: { name, frame in store.mapHost.setObstacle(name, frame) },
                                onSetPip: { frame, radius, expanded, trIndex in
                                    store.mapHost.setPip(
                                        windowRect: frame,
                                        cornerRadiusPt: radius,
                                        expanded: expanded,
                                        transitionIndex: trIndex
                                    )
                                }
                            )
                            Spacer(minLength: 0)
                        }
                        .padding(.bottom, max(store.mapHost.frames.bottomInsetPt, 0) + SnSpace.s2)
                    }
                    if let toast = state.toast {
                        HStack {
                            Spacer(minLength: 0)
                            ToastPill(
                                toast: toast,
                                lang: lang,
                                onDone: { controller?.consumeToast(toast.id) },
                                onAction: { action in
                                    switch action {
                                    case .undoEndNav:
                                        controller?.undoEndNav()
                                    case .openSettings:
                                        if let url = URL(string: UIApplication.openSettingsURLString) {
                                            UIApplication.shared.open(url)
                                        }
                                    }
                                }
                            )
                            Spacer(minLength: 0)
                        }
                        // Just above the sheet's actual top, as the PiP does, not a fixed guess at its height.
                        .padding(.bottom, pickOnMap == nil ? max(store.mapHost.frames.bottomInsetPt, 0) + SnSpace.s2 : SnSpace.s6)
                    }
                }
            }
            .padding(.horizontal, SnSpace.s3)
            .padding(.top, SnSpace.s2)

            if store.loading {
                LoadingOverlay(text: Str.loadingStation.get(lang))
            }

            if let loadFailure, !store.loading {
                SnAlertDialog(
                    title: Str.loadFailed.get(lang),
                    bodyText: loadFailure,
                    lang: lang,
                    onDismiss: { store.dismissError() },
                    identifier: "dialog.loadFailed"
                )
            }

            if !store.onboarding.termsAccepted {
                TermsConsentView(
                    lang: lang,
                    onAgree: { store.onboarding.acceptTerms() }
                )
            } else if store.onboarding.tutorialOpen {
                OnboardingTutorialView(
                    lang: lang,
                    onComplete: { store.onboarding.completeTutorial() }
                )
            }
        }
        .background(
            GeometryReader { geo in
                let frame = geo.frame(in: .global)
                SnColor.paper
                    .ignoresSafeArea()
                    .onAppear { safeFrame = frame }
                    .onChange(of: frame) { _, next in safeFrame = next }
            }
        )
        .sheet(isPresented: $sheetPresented) {
            StationSheet(store: store, menuOpen: $menuOpen, detent: $detent)
        }
        .background(
            Color.clear.sheet(item: $shareItem) { item in
                ShareSheetView(activityItems: [item.url])
            }
        )
        .onChange(of: state.pendingFieldTraceSharePath) { _, path in
            guard !sheetPresented, let path, FileManager.default.fileExists(atPath: path) else { return }
            controller?.consumeFieldTraceShare()
            shareItem = ShareTraceItem(url: URL(fileURLWithPath: path))
        }
        .onChange(of: shouldShowSheet, initial: true) { _, show in
            sheetPresented = show
        }
        .onChange(of: pickOnMap != nil) { _, picking in
            if picking && safeFrame.maxY > 0 {
                store.mapHost.setInsets(sheetTop: safeFrame.maxY + 200)
            }
        }
        .onChange(of: WalkClock(controller: controller.map { ObjectIdentifier($0) }, playing: navigation?.walk.playing == true && scenePhase == .active), initial: true) { _, clock in
            runWalkClock(clock.playing)
        }
        .onChange(of: navigation != nil && !(navigation?.arrived ?? false) && scenePhase == .active, initial: true) { _, keepAwake in
            UIApplication.shared.isIdleTimerDisabled = keepAwake
        }
        .onDisappear {
            UIApplication.shared.isIdleTimerDisabled = false
        }
        .task(id: OpenTrip(controller: controller.map { ObjectIdentifier($0) }, open: navigation != nil && scenePhase == .active)) {
            // An open trip reads its route warnings again now and then: outage data goes stale with time alone.
            guard navigation != nil, scenePhase == .active else { return }
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(StationController.warningsRefreshIntervalS))
                guard !Task.isCancelled else { return }
                controller?.refreshRouteWarnings()
            }
        }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active { store.refreshPackages() }
        }
        .onChange(of: reduceMotion, initial: true) { _, reduced in
            store.setReducedMotion(reduced)
        }
        .onChange(of: store.controller.map { ObjectIdentifier($0) }) { _, _ in
            store.setReducedMotion(reduceMotion)
        }
        .sensoryFeedback(.selection, trigger: floorTaps)
        .sensoryFeedback(trigger: navigation != nil) { _, navigating in navigating ? SensoryFeedback.start : SensoryFeedback.stop }
        .sensoryFeedback(.success, trigger: navigation?.arrived == true) { _, arrived in arrived }
        .sensoryFeedback(.warning, trigger: refused(state.phase)) { _, refused in refused }
        .sensoryFeedback(.impact(weight: .light), trigger: state.toast?.id) { _, id in id != nil }
    }

    private struct WalkClock: Equatable {
        var controller: ObjectIdentifier?
        var playing: Bool
    }

    private struct OpenTrip: Equatable {
        var controller: ObjectIdentifier?
        var open: Bool
    }

    /// The demo walk's clock while playing and in front: the map's display link, which moves the walk on
    /// in the same callback that draws the frame, so the traveller and the camera step together.
    private func runWalkClock(_ playing: Bool) {
        guard playing, let controller = store.controller else {
            store.mapHost.frameClock = nil
            return
        }
        store.mapHost.frameClock = { [weak controller] dt in controller?.tick(dt) }
    }

    private func isSearching(_ phase: Phase) -> Bool {
        if case .search = phase { return true }
        return false
    }

    private func refused(_ phase: Phase) -> Bool {
        guard let selected = phase.preview?.selected else { return false }
        return !selected.isRoute
    }

    /// A route paged floor by floor in the plan: the rail offers only its storeys.
    private func railFloors(_ state: UiState) -> Set<Int>? {
        guard let floors = state.phase.preview?.floors, !store.mapHost.frames.is3D else { return nil }
        let shown = Set(floors.compactMap(\.floorIndex))
        return shown.isEmpty ? nil : shown
    }

    /// A category's results, per storey: badged on the rail and on the steppers past it.
    private func floorCounts(_ state: UiState) -> [Int: Int] {
        guard let results = state.phase.results, results.categoryId != nil, let levels = state.station?.levels else { return [:] }
        var floorOf: [String: Int] = [:]
        for level in levels {
            if let floor = level.floor { floorOf[level.levelId] = floor }
        }
        var counts: [Int: Int] = [:]
        for poi in results.results {
            if let floor = floorOf[poi.levelId] { counts[floor, default: 0] += 1 }
        }
        return counts
    }

    /// The floor index where the traveller is currently located, or nil without a position fix.
    private func hereFloor(_ state: UiState) -> Int? {
        guard let levelId = state.here?.levelId, let levels = state.station?.levels else { return nil }
        return levels.first(where: { $0.levelId == levelId })?.floor
    }

    /// The storeys the route on show passes through: the floor rail marks them.
    private func routeFloors(_ state: UiState) -> Set<Int> {
        let plan = state.phase.preview?.selected ?? state.phase.navigation?.plan
        guard let points = plan?.guidance?.points, let levels = state.station?.levels else { return [] }
        return Set(points.compactMap { point in levels.indices.contains(point.level) ? levels[point.level].floor : nil })
    }
}

extension View {
    /// Calls `action` with this view's frame in window coordinates, now and whenever it moves, and with nil
    /// once it leaves the screen.
    func reportRect(action: @escaping (CGRect?) -> Void) -> some View {
        background(
            GeometryReader { geometry in
                let frame = geometry.frame(in: .global)
                Color.clear
                    .onAppear { action(frame) }
                    .onChange(of: frame) { _, next in action(next) }
                    .onDisappear { action(nil) }
            }
        )
    }

    /// Calls `action` with one edge of this view's frame in window coordinates, now and whenever it moves.
    func reportFrame(_ edge: KeyPath<CGRect, CGFloat>, action: @escaping (CGFloat) -> Void) -> some View {
        background(
            GeometryReader { geometry in
                let value = geometry.frame(in: .global)[keyPath: edge]
                Color.clear
                    .onAppear { action(value) }
                    .onChange(of: value) { _, next in action(next) }
            }
        )
    }
}
