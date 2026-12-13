import Foundation
import SwiftUI

/// Which sheet the phase shows; the detents follow it.
private enum SheetKind: Hashable {
    case browse, search, results, detail, preview, navigating

    init?(_ phase: Phase) {
        switch phase {
        case .browse: self = .browse
        case .search: self = .search
        case .results, .mySpots: self = .results
        case .detail, .designated: self = .detail
        case .preview: self = .preview
        case .pickOnMap: return nil
        case .navigating: self = .navigating
        }
    }
}

/// A centred dialog shown over the bottom sheet, one at a time.
private enum SheetDialog: Hashable, Identifiable {
    case noPosition
    case zone
    case clearPosition

    var id: Self { self }
}

/// The persistent bottom sheet (a native sheet with detents, like Maps).
/// It never dismisses; the map behind stays live up to the medium detent.
struct StationSheet: View {
    let store: StationStore
    @Binding var menuOpen: Bool
    @Binding var detent: PresentationDetent
    @State private var pendingTutorial = false
    @State private var pendingFixSheet = false
    @State private var pendingClearPosition = false
    @State private var shareItem: ShareTraceItem?
    /// The centred dialog on show; follows `requestedDialog` without a presentation slide.
    @State private var shownDialog: SheetDialog?
    @ScaledMetric(relativeTo: .body) private var browseHeight: CGFloat = 164
    @ScaledMetric(relativeTo: .body) private var detailHeight: CGFloat = 230
    @ScaledMetric(relativeTo: .body) private var navHeight: CGFloat = 132

    var body: some View {
        let state = store.controller?.state ?? UiState()
        let kind = SheetKind(state.phase)
        let detents: Set<PresentationDetent> = kind.map { self.detents(for: $0) } ?? [detent]
        let fallback: PresentationDetent = kind.map { defaultDetent(for: $0) } ?? detent
        content(state)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
            .reportFrame(\.minY) { top in
                if store.controller?.state.phase.mapPick == nil {
                    store.mapHost.setInsets(sheetTop: top)
                }
            }
            .presentationDetents(detents, selection: Binding(
                get: { detents.contains(detent) ? detent : fallback },
                set: { detent = $0 }
            ))
            .presentationDragIndicator(.visible)
            .presentationBackgroundInteraction(.enabled(upThrough: .medium))
            .presentationBackground(SnColor.surface)
            .presentationCornerRadius(SnRadius.sheet)
            .interactiveDismissDisabled()
            .onAppear {
                if let kind { detent = defaultDetent(for: kind) }
            }
            .onChange(of: kind) { _, next in
                guard let next else { return }
                // A trip that starts with arrival or a prompt already up skips the collapsed detent:
                // the raise handler below may run before this one and see the old detent.
                let base = defaultDetent(for: next)
                let reason = Self.navRaiseReason(
                    arrived: state.phase.navigation?.arrived == true,
                    promptKind: state.phase.navigation?.nav?.prompt?.kind
                )
                detent = reason != nil && base == .height(navHeight) ? .medium : base
            }
            .onChange(of: requestedDialog(state), initial: true) { _, next in
                var transaction = Transaction()
                transaction.disablesAnimations = true
                withTransaction(transaction) { shownDialog = next }
            }
            .onChange(of: Self.navRaiseReason(
                arrived: state.phase.navigation?.arrived == true,
                promptKind: state.phase.navigation?.nav?.prompt?.kind
            )) { _, reason in
                if reason != nil && detent == .height(navHeight) {
                    detent = .medium
                }
            }
            .onChange(of: state.pendingFieldTraceSharePath) { _, _ in
                presentPendingTraceShareIfReady(state)
            }
            .sheet(isPresented: $menuOpen, onDismiss: {
                if pendingTutorial {
                    pendingTutorial = false
                    store.onboarding.openTutorial()
                } else {
                    presentPendingTraceShareIfReady(store.controller?.state ?? UiState())
                }
            }) {
                MenuView(
                    store: store,
                    onClose: { menuOpen = false },
                    onRequestTutorial: {
                        pendingTutorial = true
                        menuOpen = false
                    }
                )
                    .presentationDetents([.medium, .large])
                    .presentationDragIndicator(.visible)
            }
            .background(
                ZStack {
                    Color.clear
                        .sheet(isPresented: Binding(
                            get: { store.controller?.state.fixSheetOpen ?? false },
                            set: { open in if !open { store.controller?.closeFixSheet() } }
                        ), onDismiss: {
                            // The confirmation is presented once the sheet is gone, never over it.
                            if pendingClearPosition {
                                pendingClearPosition = false
                                store.controller?.requestClearPosition()
                            } else {
                                presentPendingTraceShareIfReady(store.controller?.state ?? UiState())
                            }
                        }) {
                            FixLocationSheet(
                                quickPicks: state.quickPicks,
                                hasZones: state.hasZones,
                                zoneAmbiguous: state.here?.zoneAmbiguous ?? false,
                                floorName: { levelId in
                                    state.station?.levels.first { $0.levelId == levelId }?.shortName ?? "—"
                                },
                                lang: state.lang,
                                onPick: { store.controller?.applyQuickPick($0) },
                                onConfirmZone: { paid in store.controller?.confirmZone(paid: paid) },
                                onTapOnMap: { store.controller?.startMapTeleportFromFixSheet() },
                                onClose: { store.controller?.closeFixSheet() },
                                onScanAnchor: { store.controller?.scanAnchor($0, asCode: true) ?? false },
                                onClearPosition: state.here == nil ? nil : { () -> Void in
                                    pendingClearPosition = true
                                    store.controller?.closeFixSheet()
                                }
                            )
                            .presentationDetents([.medium, .large])
                            .presentationDragIndicator(.visible)
                        }
                    Color.clear
                        .fullScreenCover(item: $shownDialog, onDismiss: {
                            if pendingFixSheet {
                                pendingFixSheet = false
                                store.controller?.openFixSheet()
                            } else {
                                presentPendingTraceShareIfReady(store.controller?.state ?? UiState())
                            }
                        }) { dialog in
                            dialogView(dialog, lang: state.lang)
                                .presentationBackground(.clear)
                        }
                    Color.clear
                        .sheet(item: $shareItem) { item in
                            ShareSheetView(activityItems: [item.url])
                        }
                }
            )
    }

    private func presentPendingTraceShareIfReady(_ state: UiState) {
        guard !menuOpen, !state.fixSheetOpen, shownDialog == nil,
              let path = state.pendingFieldTraceSharePath,
              FileManager.default.fileExists(atPath: path) else {
            return
        }
        store.controller?.consumeFieldTraceShare()
        shareItem = ShareTraceItem(url: URL(fileURLWithPath: path))
    }

    /// At most one dialog at a time; a confirmation the user asked for wins over a prompt the app raised.
    private func requestedDialog(_ state: UiState) -> SheetDialog? {
        if state.clearPositionConfirmOpen { return .clearPosition }
        if state.zoneDialogOpen { return .zone }
        if state.noPositionDialogOpen { return .noPosition }
        return nil
    }

    @ViewBuilder
    private func dialogView(_ dialog: SheetDialog, lang: Lang) -> some View {
        switch dialog {
        case .noPosition:
            SnChoiceDialog(
                title: Str.noPosition.get(lang),
                bodyText: Str.noPositionBody.get(lang),
                choices: [
                    DialogChoice(id: "dialog.noPosition.pick", label: Str.pickWhereIAm.get(lang), kind: .primary) {
                        pendingFixSheet = true
                        store.controller?.dismissNoPositionDialog()
                    },
                ],
                lang: lang,
                onCancel: { store.controller?.dismissNoPositionDialog() },
                identifier: "dialog.noPosition"
            )
        case .zone:
            SnChoiceDialog(
                title: Str.zoneAmbiguousPrompt.get(lang),
                bodyText: Str.zoneAmbiguousBody.get(lang),
                choices: [
                    DialogChoice(id: "dialog.zone.inside", label: Str.paidZone.get(lang), kind: .primary) {
                        store.controller?.confirmZone(paid: true)
                    },
                    DialogChoice(id: "dialog.zone.outside", label: Str.freeZone.get(lang), kind: .tinted) {
                        store.controller?.confirmZone(paid: false)
                    },
                ],
                lang: lang,
                onCancel: { store.controller?.dismissZoneDialog() },
                identifier: "dialog.zone"
            )
        case .clearPosition:
            SnConfirmDialog(
                title: Str.clearPosition.get(lang),
                bodyText: Str.clearPositionConfirm.get(lang),
                confirmLabel: Str.clearPosition.get(lang),
                lang: lang,
                destructive: true,
                onConfirm: { store.controller?.confirmClearPosition() },
                onCancel: { store.controller?.dismissClearPositionConfirm() },
                identifier: "dialog.clearPosition"
            )
        }
    }

    /// The nav sheet's raise rule. Collapsed (`navHeight`), the nav sheet only has room for the turn strip.
    /// When the trip shows something the traveller must act on (any urgent prompt such as `wrong_floor`,
    /// `reroute_offer` or `step_free_blocked`, or the arrival card), a collapsed sheet rises to `.medium`,
    /// which fits that content. It rises once per new reason, and the traveller can drag it back down.
    /// Returns that reason, or nil when the collapsed sheet is enough. Mirrors Android `navRaiseReason`.
    static func navRaiseReason(arrived: Bool, promptKind: String?) -> String? {
        if arrived { return "arrived" }
        guard let promptKind, !promptKind.isEmpty else { return nil }
        return promptKind
    }

    private func detents(for kind: SheetKind) -> Set<PresentationDetent> {
        switch kind {
        case .browse: return [.height(browseHeight), .medium]
        case .search: return [.large]
        case .results: return [.medium, .large]
        case .detail: return [.height(detailHeight), .medium, .large]
        case .preview: return [.medium, .large]
        case .navigating: return [.height(navHeight), .medium]
        }
    }

    private func defaultDetent(for kind: SheetKind) -> PresentationDetent {
        switch kind {
        case .browse: return .height(browseHeight)
        case .search: return .large
        case .results: return .medium
        case .detail: return .height(detailHeight)
        case .preview: return .medium
        case .navigating: return .height(navHeight)
        }
    }

    @ViewBuilder
    private func content(_ state: UiState) -> some View {
        let controller = store.controller
        let lang = state.lang
        let floorName = { (levelId: String?) -> String in
            state.station?.levels.first { $0.levelId == levelId }?.shortName ?? "—"
        }
        let activeLevelId: String? = {
            guard let floors = state.station?.floors else { return state.here?.levelId }
            let idx = store.mapHost.frames.activeFloor
            return floors.indices.contains(idx) ? floors[idx].canonicalLevelId : state.here?.levelId
        }()
        switch state.phase {
        case .browse:
            ScrollView {
                BrowseContent(
                    station: state.station,
                    here: state.here?.floorShortName,
                    categories: state.categories,
                    allCategories: state.allCategories,
                    mySpots: state.mySpots,
                    lang: lang,
                    onCategory: { controller?.openCategory($0) },
                    positionStatus: state.positionStatus,
                    zoneAmbiguous: state.here?.zoneAmbiguous ?? false,
                    suggestedLevelId: state.here?.suggestedLevelId,
                    floorName: floorName,
                    onZonePrompt: { controller?.openZoneDialog() },
                    onConfirmArrivedFloor: { controller?.confirmArrivedFloor($0) },
                    onOpenMySpots: { controller?.openMySpots() },
                    onOpenSavedSpot: { controller?.openSavedSpot(id: $0) }
                )
            }
        case .search(let query, let results, let purpose):
            SearchContent(
                query: query,
                results: results,
                purpose: purpose,
                lang: lang,
                floorName: floorName,
                canUseCurrentLocation: state.canUseCurrentLocation,
                hereFloor: state.here?.floorShortName,
                mySpots: state.mySpots,
                onQuery: { controller?.setQuery($0) },
                onSubmit: { controller?.submitSearch() },
                onPick: { controller?.selectPoi($0.poiId) },
                onPickSavedSpot: { controller?.openSavedSpot(id: $0) },
                onCurrentLocation: { controller?.selectCurrentLocationForEndpoint() },
                onPickOnMap: { controller?.beginMapPick() },
                onCancel: { controller?.back() }
            )
        case .results(let resultSet):
            ScrollView {
                ResultsContent(
                    resultSet: resultSet,
                    hasZones: state.hasZones,
                    hasPosition: state.canUseCurrentLocation,
                    floorName: floorName,
                    lang: lang,
                    onFilter: { controller?.setResultFilter($0, activeLevelId: activeLevelId) },
                    onPick: { controller?.selectPoi($0.poiId) },
                    onRoute: { controller?.directions(to: $0) },
                    onClose: { controller?.back() },
                    content: state.placeContent,
                    loadHero: { poiId in await store.heroPhoto(for: poiId) }
                )
            }
        case .mySpots:
            ScrollView {
                MySpotsContent(
                    spots: state.mySpots,
                    lang: lang,
                    onOpen: { controller?.openSavedSpot(id: $0) },
                    onRouteTo: { controller?.routeToSavedSpot(id: $0) },
                    onStartFrom: { controller?.startFromSavedSpot(id: $0) },
                    onRename: { id, name in controller?.renameMySpot(id: id, newName: name) },
                    onRemove: { controller?.removeMySpot(id: $0) },
                    onClose: { controller?.back() }
                )
            }
        case .detail(let poi):
            let savedSpot = state.mySpots.first { $0.poi?.poiId == poi.poiId }?.spot
            ScrollView {
                DetailContent(
                    poi: poi,
                    floorName: floorName(poi.levelId),
                    savedSpot: savedSpot,
                    lang: lang,
                    onClose: { controller?.back() },
                    onDirections: { controller?.directions(to: poi) },
                    onStartHere: { controller?.startFromHere(poi) },
                    onToggleSave: { controller?.toggleSavePoi(poi) },
                    onRenameSpot: { id, name in controller?.renameMySpot(id: id, newName: name) },
                    content: state.placeContent[poi.poiId],
                    photoKey: state.placeContent.heroKey(poi.poiId),
                    loadHero: { await store.heroPhoto(for: poi.poiId) }
                )
            }
        case .designated(let point):
            let savedSpot = state.mySpots.first { resolved in
                if let savedId = point.savedSpotId, resolved.spot.id == savedId { return true }
                return resolved.spot.poiId == nil &&
                    resolved.resolvedLevelId == point.levelId &&
                    hypot(resolved.eastM - point.x, resolved.northM - point.y) < 0.5
            }?.spot
            ScrollView {
                DesignatedContent(
                    floorName: point.floorShortName ?? { let name = floorName(point.levelId); return name == "—" ? nil : name }(),
                    savedSpot: savedSpot,
                    lang: lang,
                    onClose: { controller?.back() },
                    onDirections: { controller?.directionsToPoint() },
                    onStartHere: { controller?.startFromPoint() },
                    onToggleSave: { controller?.toggleSavePoint(point) },
                    onRenameSpot: { id, name in controller?.renameMySpot(id: id, newName: name) }
                )
            }
        case .preview(let preview):
            ScrollView {
                PreviewContent(
                    preview: preview,
                    floorName: floorName,
                    lang: lang,
                    onClose: { controller?.back() },
                    onEditEndpoint: { controller?.editEndpoint($0) },
                    onSwap: { controller?.swapEndpoints() },
                    onProfile: { controller?.setProfile($0) },
                    onPreferIndoor: { controller?.setPreferIndoor($0) },
                    onStart: { controller?.startNav() },
                    onPickWhereIAm: { controller?.openFixSheet() },
                    placeContent: state.placeContent,
                    loadHero: { await store.heroPhoto(for: $0) }
                )
            }
        case .pickOnMap:
            EmptyView()
        case .navigating(let navigation):
            let destPoi: Poi? = {
                if case .place(let poi) = navigation.destination { return poi }
                return nil
            }()
            let destPoint: PickedPoint? = {
                if case .picked(let point) = navigation.destination { return point }
                return nil
            }()
            let destSavedSpot: MySpot? = {
                if let poi = destPoi {
                    return state.mySpots.first { $0.poi?.poiId == poi.poiId }?.spot
                }
                if let point = destPoint {
                    return state.mySpots.first { resolved in
                        if let savedId = point.savedSpotId, resolved.spot.id == savedId { return true }
                        return resolved.spot.poiId == nil &&
                            resolved.resolvedLevelId == point.levelId &&
                            hypot(resolved.eastM - point.x, resolved.northM - point.y) < 0.5
                    }?.spot
                }
                return nil
            }()
            let destContent: ContentRecord? = destPoi.flatMap { state.placeContent[$0.poiId] }
            let destPhotoKey: String = destPoi.map { state.placeContent.heroKey($0.poiId) } ?? ""
            let onToggleSaveDest: (() -> Void)? = {
                if let poi = destPoi {
                    return { _ = controller?.toggleSavePoi(poi) }
                }
                if let point = destPoint {
                    return { _ = controller?.toggleSavePoint(point) }
                }
                return nil
            }()
            let onViewDetailsDest: (() -> Void)? = destPoi != nil ? { controller?.openArrivedDetails() } : nil
            ScrollView {
                NavHud(
                    navigation: navigation,
                    here: state.here,
                    floorName: floorName,
                    lang: lang,
                    onOverview: { controller?.setFollowing($0) },
                    onToggleOptions: {
                        let opening = !navigation.optionsOpen
                        controller?.toggleNavOptions()
                        if opening { detent = .medium }
                    },
                    onEnd: { controller?.endNav() },
                    onPeekFloor: { legIndex, levelId in controller?.peekRouteFloor(legIndex: legIndex, levelId: levelId) },
                    onAcceptReroute: { controller?.acceptReroute() },
                    onDismissReroute: { controller?.dismissReroute() },
                    onConfirmFloor: { controller?.confirmFloor($0) },
                    onConfirmArrivedFloor: { controller?.confirmArrivedFloor($0) },
                    onConfirmArrival: { controller?.confirmArrival() },
                    onFixPosition: { controller?.openFixSheet() },
                    onTakeStairsAlt: { controller?.setNavOptions(profile: .fastest) },
                    onProfile: { controller?.setNavOptions(profile: $0) },
                    onPreferIndoor: { controller?.setNavOptions(preferIndoor: $0) },
                    onTogglePlay: { controller?.setPlaying(!navigation.walk.playing) },
                    onPrevStep: { controller?.navStepPrev() },
                    onNextStep: { controller?.navStepNext() },
                    onBlockConnector: { controller?.blockCurrentConnector() },
                    voicePref: state.voicePref,
                    hapticsEnabled: state.hapticsEnabled,
                    prepareHaptics: state.prepareHaptics,
                    isHeadphones: controller?.isHeadphonesConnectedNow ?? false,
                    onVoicePref: { controller?.setVoicePref($0) },
                    onHapticsEnabled: { controller?.setHapticsEnabled($0) },
                    onPrepareHaptics: { controller?.setPrepareHaptics($0) },
                    positionStatus: state.positionStatus,
                    zoneAmbiguous: state.here?.zoneAmbiguous ?? false,
                    onZonePrompt: { controller?.openZoneDialog() },
                    savedSpot: destSavedSpot,
                    destinationContent: destContent,
                    destinationPhotoKey: destPhotoKey,
                    loadDestinationHero: {
                        guard let poi = destPoi else { return nil }
                        return await store.heroPhoto(for: poi.poiId)
                    },
                    placeContent: state.placeContent,
                    loadStepHero: { await store.heroPhoto(for: $0) },
                    onToggleSaveDestination: onToggleSaveDest,
                    onViewDetails: onViewDetailsDest,
                    showDemoControls: state.showDemoControls,
                    liveSensorsEnabled: state.liveSensorsEnabled,
                    onScrub: { controller?.scrubDemoProgress($0) }
                )
            }
        }
    }
}

/// Name in the reading language, with the other language under it (bilingual type).
private struct BilingualTitle: View {
    let name: L10n
    let lang: Lang
    var closeLabel: String?
    var onClose: (() -> Void)?
    var identifier = "sheet.title"

    var body: some View {
        HStack(alignment: .top) {
            VStack(alignment: .leading, spacing: 2) {
                Text(name.get(lang))
                    .font(SnText.title)
                    .foregroundStyle(SnColor.ink)
                    .lineLimit(2)
                    .environment(\.locale, lang.locale)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier(identifier)
                if lang == .ja {
                    if let other = name.other(lang) {
                        Text(other).font(SnText.callout).foregroundStyle(SnColor.ink3).lineLimit(1)
                    }
                } else if let signage = name.secondaryJa(lang) {
                    // What the sign in front of the visitor says, in Japanese glyphs.
                    Text(signage)
                        .font(SnText.callout)
                        .foregroundStyle(SnColor.ink3)
                        .lineLimit(1)
                        .environment(\.locale, japaneseSignageLocale)
                        .accessibilityIdentifier("\(identifier).signage-ja")
                }
            }
            Spacer(minLength: SnSpace.s2)
            if let onClose, let closeLabel {
                IconButton(systemName: "xmark", label: closeLabel, action: onClose)
                    .background(SnColor.fill, in: Circle())
                    .accessibilityIdentifier("sheet.close")
            }
        }
        .padding(.horizontal, SnSpace.s4)
        .padding(.top, SnSpace.s4)
    }
}

/// Reserved empty banner slot at the top of the home browse sheet for future
/// station announcements (zero height, renders nothing yet so there is no visual clutter).
private struct HomeBannerSlot: View {
    var body: some View {
        EmptyView()
    }
}

private struct BrowseContent: View {
    let station: PackageInfo?
    let here: String?
    let categories: [CategoryChip]
    let allCategories: [CategoryChip]
    let mySpots: [ResolvedMySpot]
    let lang: Lang
    let onCategory: (CategoryChip) -> Void
    var positionStatus: PositionStatus = .locked
    var zoneAmbiguous: Bool = false
    var suggestedLevelId: String? = nil
    var floorName: (String?) -> String = { _ in "—" }
    var onZonePrompt: () -> Void = {}
    var onConfirmArrivedFloor: (String) -> Void = { _ in }
    let onOpenMySpots: () -> Void
    let onOpenSavedSpot: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: SnSpace.s3) {
            HomeBannerSlot()
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: SnSpace.s2) {
                    Button(action: onOpenMySpots) {
                        HStack(spacing: 6) {
                            Image(systemName: mySpots.isEmpty ? "star" : "star.fill")
                                .font(.subheadline.weight(.semibold))
                                .foregroundStyle(mySpots.isEmpty ? SnColor.ink : SnColor.star)
                                .accessibilityHidden(true)
                            Text(MySpotStrings.mySpots.get(lang))
                                .font(SnText.callout)
                                .foregroundStyle(SnColor.ink)
                                .lineLimit(1)
                            if !mySpots.isEmpty {
                                Text("\(mySpots.count)")
                                    .font(SnText.sign)
                                    .foregroundStyle(SnColor.warn)
                                    .lineLimit(1)
                            }
                        }
                        .padding(.horizontal, 12)
                        .padding(.vertical, 8)
                        .frame(minHeight: 38)
                        .background(mySpots.isEmpty ? SnColor.fill : SnColor.starSoft, in: Capsule())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("browse.chip.mySpots")

                    ForEach(categories) { chip in
                        Button { onCategory(chip) } label: {
                            HStack(spacing: 6) {
                                StaNaviIcon(iconId: chip.iconId, size: 22)
                                Text(chip.label.get(lang))
                                    .font(SnText.callout)
                                    .foregroundStyle(SnColor.ink)
                                    .lineLimit(1)
                            }
                            .padding(.horizontal, 12)
                            .padding(.vertical, 8)
                            .frame(minHeight: 38)
                            .background(SnColor.fill, in: Capsule())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("browse.chip.\(chip.id)")
                    }
                }
                .padding(.horizontal, SnSpace.s4)
            }
            .padding(.top, SnSpace.s3)

            VStack(alignment: .leading, spacing: SnSpace.s2) {
                BilingualTitle(name: station?.name ?? Str.appName, lang: lang, identifier: "browse.title")
                HStack(spacing: SnSpace.s2) {
                    if let station { Tag(text: "\(station.floors.count) \(Str.floorCountUnit.get(lang))") }
                    if let here { Tag(text: "\(Str.youAreHere.get(lang)) · \(here)", background: SnColor.routeSoft, foreground: SnColor.route) }
                    if positionStatus == .ambiguous {
                        Tag(
                            text: (zoneAmbiguous ? Str.positionAmbiguous : Str.positionApproximate).get(lang),
                            background: SnColor.warnSoft,
                            foreground: SnColor.warn
                        )
                        .accessibilityIdentifier("browse.positionAmbiguous")
                    }
                }
                .padding(.horizontal, SnSpace.s4)
                if zoneAmbiguous {
                    SnButton(Str.zoneAmbiguousPrompt.get(lang), .tinted, small: true, action: onZonePrompt)
                        .padding(.horizontal, SnSpace.s4)
                        .accessibilityIdentifier("browse.zoneAmbiguous")
                }
                if let suggested = suggestedLevelId, !suggested.isBlank {
                    SnButton(Str.arrivedOnFloor(floorName(suggested)).get(lang), .tinted, small: true) {
                        onConfirmArrivedFloor(suggested)
                    }
                    .padding(.horizontal, SnSpace.s4)
                    .accessibilityIdentifier("browse.arrivedFloor")
                }
                Text(Str.prototypeNote.get(lang))
                    .font(SnText.caption)
                    .foregroundStyle(SnColor.ink3)
                    .padding(.horizontal, SnSpace.s4)
            }

            VStack(alignment: .leading, spacing: SnSpace.s2) {
                HStack {
                    Text(MySpotStrings.mySpots.get(lang))
                        .font(SnText.micro)
                        .foregroundStyle(SnColor.ink3)
                        .accessibilityAddTraits(.isHeader)
                    Spacer()
                    if !mySpots.isEmpty {
                        Button(action: onOpenMySpots) {
                            Text("\(mySpots.count)")
                                .font(SnText.caption.weight(.semibold))
                                .foregroundStyle(SnColor.brand)
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(.horizontal, SnSpace.s4)

                if mySpots.isEmpty {
                    Text(MySpotStrings.mySpotsEmpty.get(lang))
                        .font(SnText.caption)
                        .foregroundStyle(SnColor.ink3)
                        .padding(.horizontal, SnSpace.s4)
                } else {
                    let preview = Array(mySpots.prefix(3))
                    VStack(spacing: 0) {
                        ForEach(Array(preview.enumerated()), id: \.element.id) { index, resolved in
                            Button { onOpenSavedSpot(resolved.spot.id) } label: {
                                HStack(spacing: SnSpace.s3) {
                                    Image(systemName: "star.fill")
                                        .font(.subheadline)
                                        .foregroundStyle(SnColor.star)
                                        .accessibilityHidden(true)
                                    Text(resolved.spot.name)
                                        .font(SnText.body.weight(.medium))
                                        .foregroundStyle(SnColor.ink)
                                        .lineLimit(1)
                                    Spacer(minLength: SnSpace.s2)
                                    if let floor = resolved.floorShortName {
                                        Tag(text: floor, background: SnColor.ink, foreground: SnColor.onAccent)
                                    }
                                    Image(systemName: "chevron.right")
                                        .font(.caption.weight(.semibold))
                                        .foregroundStyle(SnColor.ink4)
                                        .accessibilityHidden(true)
                                }
                                .padding(.horizontal, SnSpace.s3)
                                .padding(.vertical, SnSpace.s2)
                                .frame(minHeight: SnSpace.hit)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier("browse.mySpot.\(resolved.spot.id)")
                            if index + 1 < preview.count {
                                Divider().padding(.leading, 20 + SnSpace.s3 * 2)
                            }
                        }
                    }
                    .background(SnColor.fill, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
                    .padding(.horizontal, SnSpace.s4)
                }
            }

            if !allCategories.isEmpty {
                VStack(alignment: .leading, spacing: SnSpace.s2) {
                    Text(Str.categoriesHeader.get(lang))
                        .font(SnText.micro)
                        .foregroundStyle(SnColor.ink3)
                        .padding(.horizontal, SnSpace.s4)
                        .accessibilityAddTraits(.isHeader)
                    VStack(spacing: 0) {
                        ForEach(Array(allCategories.enumerated()), id: \.element.id) { index, chip in
                            Button { onCategory(chip) } label: {
                                HStack(spacing: SnSpace.s3) {
                                    StaNaviIcon(iconId: chip.iconId, size: 26)
                                    Text(chip.label.get(lang))
                                        .font(SnText.body.weight(.medium))
                                        .foregroundStyle(SnColor.ink)
                                        .lineLimit(1)
                                    Spacer(minLength: SnSpace.s2)
                                    Text("\(chip.count)")
                                        .font(SnText.caption)
                                        .foregroundStyle(SnColor.ink3)
                                    Image(systemName: "chevron.right")
                                        .font(.caption.weight(.semibold))
                                        .foregroundStyle(SnColor.ink4)
                                        .accessibilityHidden(true)
                                }
                                .padding(.horizontal, SnSpace.s3)
                                .padding(.vertical, SnSpace.s2)
                                .frame(minHeight: SnSpace.hit)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier("browse.category.\(chip.id)")
                            if index + 1 < allCategories.count {
                                Divider().padding(.leading, 26 + SnSpace.s3 + SnSpace.s3)
                            }
                        }
                    }
                    .background(SnColor.fill, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
                    .padding(.horizontal, SnSpace.s4)
                }
            }
        }
        .padding(.bottom, SnSpace.s4)
    }
}

private struct ResultsContent: View {
    let resultSet: ResultSetState
    let hasZones: Bool
    var hasPosition: Bool = true
    let floorName: (String?) -> String
    let lang: Lang
    let onFilter: (ResultFilter) -> Void
    let onPick: (Poi) -> Void
    let onRoute: (Poi) -> Void
    let onClose: () -> Void
    var content = PlaceContent()
    var loadHero: (String) async -> CGImage? = { _ in nil }

    private var hero: Poi? { hasPosition ? Poi.hero(of: resultSet.results) : nil }

    /// The category icon of `poi`, or its sidecar photo when it has one.
    @ViewBuilder
    private func icon(_ poi: Poi, size: CGFloat) -> some View {
        let fallback = StaNaviIcon(iconId: poi.stanaviIcon, category: poi.category, size: size)
        if StoreSections.of(content[poi.poiId]).hero {
            SidecarThumbnail(photoKey: content.heroKey(poi.poiId), side: size + 12, load: { await loadHero(poi.poiId) }, fallback: AnyView(fallback))
        } else {
            fallback
        }
    }

    var body: some View {
        let filter = resultSet.filter
        VStack(alignment: .leading, spacing: SnSpace.s3) {
            HStack(alignment: .top, spacing: SnSpace.s2) {
                if let iconId = resultSet.iconId {
                    StaNaviIcon(iconId: iconId, size: 30)
                        .padding(.top, 2)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(resultSet.title.get(lang))
                        .font(SnText.title)
                        .foregroundStyle(SnColor.ink)
                        .lineLimit(2)
                        .accessibilityAddTraits(.isHeader)
                        .accessibilityIdentifier("results.title")
                    Text(Str.resultCount(resultSet.results.count, lang))
                        .font(SnText.caption)
                        .foregroundStyle(SnColor.ink3)
                }
                Spacer(minLength: SnSpace.s2)
                IconButton(systemName: "xmark", label: Str.close.get(lang), action: onClose)
                    .background(SnColor.fill, in: Circle())
                    .accessibilityIdentifier("sheet.close")
            }
            .padding(.horizontal, SnSpace.s4)
            .padding(.top, SnSpace.s4)

            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: SnSpace.s2) {
                    FilterChipButton(
                        title: Str.filterThisFloor.get(lang),
                        active: filter.thisFloor,
                        identifier: "results.filter.thisFloor"
                    ) {
                        var next = filter
                        next.thisFloor.toggle()
                        onFilter(next)
                    }
                    if resultSet.categoryId == "restroom" {
                        FilterChipButton(
                            title: Str.filterAccessible.get(lang),
                            active: filter.accessibleOnly,
                            identifier: "results.filter.accessible"
                        ) {
                            var next = filter
                            next.accessibleOnly.toggle()
                            onFilter(next)
                        }
                    }
                    if hasZones {
                        FilterChipButton(
                            title: Str.filterFree.get(lang),
                            active: filter.paid == .free,
                            identifier: "results.filter.free"
                        ) {
                            var next = filter
                            next.paid = filter.paid == .free ? .all : .free
                            onFilter(next)
                        }
                        FilterChipButton(
                            title: Str.filterPaid.get(lang),
                            active: filter.paid == .paid,
                            identifier: "results.filter.paid"
                        ) {
                            var next = filter
                            next.paid = filter.paid == .paid ? .all : .paid
                            onFilter(next)
                        }
                    }
                    // Service chips light up only for badges the station's sidecar actually carries.
                    ForEach(content.badges, id: \.self) { badge in
                        FilterChipButton(
                            title: badge.label.get(lang),
                            active: filter.badge == badge,
                            identifier: "results.filter.badge.\(badge.rawValue)"
                        ) {
                            var next = filter
                            next.badge = filter.badge == badge ? nil : badge
                            onFilter(next)
                        }
                    }
                }
                .padding(.horizontal, SnSpace.s4)
            }

            if resultSet.results.isEmpty {
                VStack(alignment: .leading, spacing: SnSpace.s2) {
                    Text(filter.isActive ? Str.noMatchFilters.get(lang) : Str.noResults.get(lang))
                        .font(SnText.headline)
                        .foregroundStyle(SnColor.ink)
                    if let other = resultSet.recovery?.otherZone, other.count > 0 {
                        let label = other.paid == "paid" ? Str.showInsideGates(other.count) : Str.showOutsideGates(other.count)
                        SnButton(label.get(lang), .soft, small: true, expand: false) {
                            var next = filter
                            next.paid = other.paid == "paid" ? .paid : .free
                            onFilter(next)
                        }
                        .accessibilityIdentifier("results.recovery.zone")
                    }
                    if let floors = resultSet.recovery?.otherFloors, floors.count > 0, filter.thisFloor {
                        SnButton(Str.showOtherFloors(floors.count).get(lang), .soft, small: true, expand: false) {
                            var next = filter
                            next.thisFloor = false
                            onFilter(next)
                        }
                        .accessibilityIdentifier("results.recovery.floors")
                    }
                    if filter.isActive {
                        SnButton(Str.resetFilters.get(lang), .soft, small: true, expand: false) {
                            onFilter(ResultFilter())
                        }
                        .accessibilityIdentifier("results.resetFilters")
                    } else {
                        Text(Str.noResultsHint.get(lang))
                            .font(SnText.callout)
                            .foregroundStyle(SnColor.ink3)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, SnSpace.s4)
                .padding(.vertical, SnSpace.s3)
                .accessibilityIdentifier("results.empty")
            } else {
                if let hero {
                    HeroCard(poi: hero, floor: floorName(hero.levelId), hasZones: hasZones, lang: lang, onPick: { onPick(hero) }, onRoute: { onRoute(hero) }, icon: AnyView(icon(hero, size: 34)), record: content[hero.poiId])
                        .padding(.horizontal, SnSpace.s4)
                }
                // The hero is not listed again below its card.
                let rows = hero == nil ? resultSet.results : Array(resultSet.results.dropFirst())
                VStack(spacing: 0) {
                    ForEach(Array(rows.enumerated()), id: \.element.id) { index, poi in
                        HStack(spacing: 0) {
                        Button { onPick(poi) } label: {
                            HStack(spacing: SnSpace.s3) {
                                icon(poi, size: 28)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(poi.name.get(lang))
                                        .font(SnText.body.weight(.medium))
                                        .foregroundStyle(SnColor.ink)
                                        .lineLimit(1)
                                        .environment(\.locale, lang.locale)
                                    let subtitle = ([categoryLabel(poi.category).get(lang)] + [poi.name.other(lang)].compactMap { $0 }).joined(separator: " · ")
                                    // Outside Japanese, the line ends with the Japanese sign: Japanese glyphs.
                                    Text(subtitle)
                                        .font(SnText.caption)
                                        .foregroundStyle(SnColor.ink3)
                                        .lineLimit(1)
                                        .environment(\.locale, lang == .ja ? lang.locale : japaneseSignageLocale)
                                    ContentLine(record: content[poi.poiId], lang: lang)
                                }
                                Spacer(minLength: SnSpace.s2)
                                if hasPosition, let minutes = poi.walkMinutes {
                                    Text(Str.walkMinutes(minutes).get(lang))
                                        .font(SnText.caption.weight(.semibold))
                                        .foregroundStyle(poi.isViaGate ? SnColor.ink3 : SnColor.ink)
                                }
                                Tag(text: floorName(poi.levelId), background: SnColor.ink, foreground: SnColor.onAccent)
                            }
                            .padding(.leading, SnSpace.s4)
                            .padding(.vertical, SnSpace.s2)
                            .frame(minHeight: SnSpace.hit)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityElement(children: .combine)
                        .accessibilityAddTraits(.isButton)
                        .accessibilityIdentifier("results.item.\(poi.poiId)")
                        GoPill(lang: lang) { onRoute(poi) }
                            .padding(.horizontal, SnSpace.s3)
                            .accessibilityIdentifier("results.route.\(poi.poiId)")
                        }
                        if index + 1 < rows.count {
                            Divider().padding(.leading, 28 + SnSpace.s3 + SnSpace.s4)
                        }
                    }
                }
            }
        }
        .padding(.bottom, SnSpace.s4)
    }
}

/// Full-width card for the nearest same-zone result: minutes, floor, and a Route button.
private struct HeroCard: View {
    let poi: Poi
    let floor: String
    let hasZones: Bool
    let lang: Lang
    let onPick: () -> Void
    let onRoute: () -> Void
    let icon: AnyView
    let record: ContentRecord?

    var body: some View {
        HStack(spacing: SnSpace.s3) {
            Button(action: onPick) {
                HStack(spacing: SnSpace.s3) {
                    icon
                    VStack(alignment: .leading, spacing: 2) {
                        Text(poi.name.get(lang))
                            .font(SnText.headline)
                            .foregroundStyle(SnColor.ink)
                            .lineLimit(1)
                        ContentLine(record: record, lang: lang)
                        Text([poi.walkMinutes.map { Str.walkMinutes($0).get(lang) }, floor, hasZones ? Str.sameSideOfGates.get(lang) : nil].compactMap { $0 }.joined(separator: " · "))
                            .font(SnText.caption)
                            .foregroundStyle(SnColor.ink3)
                            .lineLimit(1)
                    }
                    Spacer(minLength: SnSpace.s2)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("results.hero.\(poi.poiId)")
            SnButton(Str.route.get(lang), .primary, small: true, expand: false, action: onRoute)
                .accessibilityIdentifier("results.hero.route")
        }
        .padding(SnSpace.s3)
        .background(SnColor.routeSoft, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
    }
}

/// Trailing pill on a result row: straight to the route preview, skipping the detail sheet.
private struct GoPill: View {
    let lang: Lang
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(Str.go.get(lang))
                .font(SnText.caption.weight(.semibold))
                .foregroundStyle(SnColor.onAccent)
                .padding(.horizontal, 12)
                .frame(minHeight: 32)
                .background(SnColor.route, in: Capsule())
                .frame(minWidth: SnSpace.hit, minHeight: SnSpace.hit)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

private struct FilterChipButton: View {
    let title: String
    let active: Bool
    let identifier: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(SnText.caption)
                .foregroundStyle(active ? SnColor.onAccent : SnColor.ink)
                .padding(.horizontal, 12)
                .padding(.vertical, 7)
                .background(active ? SnColor.brand : SnColor.fill, in: Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(active ? .isSelected : [])
        .accessibilityIdentifier(identifier)
    }
}

private struct DetailContent: View {
    let poi: Poi
    let floorName: String
    let savedSpot: MySpot?
    let lang: Lang
    let onClose: () -> Void
    let onDirections: () -> Void
    let onStartHere: () -> Void
    let onToggleSave: () -> Void
    let onRenameSpot: (String, String) -> Void
    let content: ContentRecord?
    let photoKey: String
    let loadHero: () async -> CGImage?

    @State private var renaming = false
    @State private var renameDraft = ""

    var body: some View {
        let isSaved = savedSpot != nil
        let title: L10n = savedSpot.map { L10n($0.name, $0.name, zhHant: $0.name, zhHans: $0.name, ko: $0.name) } ?? poi.name
        VStack(alignment: .leading, spacing: SnSpace.s3) {
            BilingualTitle(name: title, lang: lang, closeLabel: Str.close.get(lang), onClose: onClose, identifier: "detail.title")
            if let savedSpot, savedSpot.name != poi.name.get(lang) {
                Text(poi.name.get(lang))
                    .font(SnText.caption)
                    .foregroundStyle(SnColor.ink3)
                    .lineLimit(1)
                    .padding(.horizontal, SnSpace.s4)
            }
            HStack(spacing: SnSpace.s2) {
                StaNaviIcon(iconId: poi.stanaviIcon, category: poi.category, size: 22)
                Tag(text: floorName, background: SnColor.ink, foreground: SnColor.onAccent)
                Tag(text: categoryLabel(poi.category).get(lang))
                if poi.stepFreeReachable {
                    Tag(text: "♿ " + Str.stepFreeAccess.get(lang), background: SnColor.stepfreeSoft, foreground: SnColor.stepfreeInk)
                }
            }
            .padding(.horizontal, SnSpace.s4)
            HStack(spacing: SnSpace.s2) {
                SnButton(Str.goHere.get(lang), .primary, action: onDirections)
                    .accessibilityIdentifier("detail.directions")
                SnButton(Str.startHere.get(lang), .soft, action: onStartHere)
                    .accessibilityIdentifier("detail.startHere")
                Button(action: onToggleSave) {
                    Image(systemName: isSaved ? "star.fill" : "star")
                        .font(.body.weight(.semibold))
                        .foregroundStyle(isSaved ? SnColor.star : SnColor.ink2)
                        .frame(width: SnSpace.hit, height: SnSpace.hit)
                        .background(isSaved ? SnColor.starSoft : SnColor.fill, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
                }
                .buttonStyle(.plain)
                .accessibilityLabel((isSaved ? MySpotStrings.saved : MySpotStrings.save).get(lang))
                .accessibilityIdentifier("detail.saveSpot")
            }
            .padding(.horizontal, SnSpace.s4)
            if let block = LockerBaysContent.block(for: poi) {
                LockerBaysSection(block: block, lang: lang)
            }
            if let savedSpot {
                SnButton(MySpotStrings.rename.get(lang), .soft, small: true, expand: false) {
                    renameDraft = sanitizeSpotName(savedSpot.name)
                    renaming = true
                }
                .padding(.horizontal, SnSpace.s4)
                .accessibilityIdentifier("detail.renameSpot")
            }
            if let content {
                PlaceContentSections(record: content, photoKey: photoKey, title: title.get(lang), lang: lang, loadHero: loadHero)
            }
        }
        .alert(MySpotStrings.rename.get(lang), isPresented: $renaming) {
            TextField(MySpotStrings.renamePlaceholder.get(lang), text: $renameDraft)
            Button(Str.cancel.get(lang), role: .cancel) {}
            Button(Str.done.get(lang)) {
                if let savedSpot, !renameDraft.isBlank {
                    onRenameSpot(savedSpot.id, renameDraft)
                }
            }
        }
        .onChange(of: renameDraft) { _, next in
            if next.count > maxSpotNameLen {
                renameDraft = String(next.prefix(maxSpotNameLen))
            }
        }
    }
}

/// Bays by size from the package. In debug builds each row also carries simulated availability, badged as demo data.
private struct LockerBaysSection: View {
    let block: LockerBaysBlock
    let lang: Lang

    var body: some View {
        VStack(alignment: .leading, spacing: SnSpace.s2) {
            HStack {
                Text(LockerBaysContent.title.get(lang))
                    .font(SnText.headline)
                    .foregroundStyle(SnColor.ink)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: SnSpace.s2)
                Text(LockerBaysContent.totalBays(block.total, lang: lang))
                    .font(SnText.caption)
                    .foregroundStyle(SnColor.ink3)
                    .lineLimit(1)
            }
            VStack(spacing: 0) {
                ForEach(Array(block.rows.enumerated()), id: \.element.size) { index, row in
                    if index > 0 {
                        Divider().overlay(SnColor.hairline)
                    }
                    HStack(spacing: SnSpace.s2) {
                        Tag(text: row.size.code, background: SnColor.ink, foreground: SnColor.onAccent)
                        Text(row.size.label.get(lang))
                            .font(SnText.callout)
                            .foregroundStyle(SnColor.ink)
                            .lineLimit(1)
                        Spacer(minLength: SnSpace.s2)
                        #if DEBUG
                        if let availability = row.demoAvailability {
                            DemoAvailabilityTag(availability: availability, lang: lang)
                        }
                        #endif
                        Text(LockerBaysContent.bays(row.bays, lang: lang))
                            .font(SnText.sign)
                            .foregroundStyle(SnColor.ink)
                    }
                    .padding(.horizontal, SnSpace.s3)
                    .padding(.vertical, SnSpace.s2)
                    // `.contain`, not `.combine`: keeps the inner `detail.lockerBays.demoData` badge queryable.
                    .accessibilityElement(children: .contain)
                    .accessibilityIdentifier("detail.lockerBays.\(row.size.code)")
                }
            }
            .background(SnColor.surfaceSunken, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
        }
        .padding(.horizontal, SnSpace.s4)
    }
}

#if DEBUG
/// Simulated availability: never without its "Demo data" badge.
private struct DemoAvailabilityTag: View {
    let availability: DemoAvailability
    let lang: Lang

    var body: some View {
        HStack(spacing: SnSpace.s1) {
            Tag(text: LockerBaysContent.demoData.get(lang), background: SnColor.warnSoft, foreground: SnColor.warn)
                .accessibilityIdentifier("detail.lockerBays.demoData")
            Tag(text: availability.label.get(lang), background: colors.0, foreground: colors.1)
        }
    }

    private var colors: (Color, Color) {
        switch availability {
        case .available: return (SnColor.stepfreeSoft, SnColor.stepfreeInk)
        case .few: return (SnColor.warnSoft, SnColor.warn)
        case .full: return (SnColor.dangerSoft, SnColor.dangerInk)
        }
    }
}
#endif

/// 指定した場所: a spot tapped on the floor, with the two ways a route can use it and Save to My Spots.
private struct DesignatedContent: View {
    let floorName: String?
    let savedSpot: MySpot?
    let lang: Lang
    let onClose: () -> Void
    let onDirections: () -> Void
    let onStartHere: () -> Void
    let onToggleSave: () -> Void
    let onRenameSpot: (String, String) -> Void

    @State private var renaming = false
    @State private var renameDraft = ""

    var body: some View {
        let isSaved = savedSpot != nil
        let title: L10n = savedSpot.map { L10n($0.name, $0.name, zhHant: $0.name, zhHans: $0.name, ko: $0.name) } ?? Str.selectedPoint
        VStack(alignment: .leading, spacing: SnSpace.s3) {
            BilingualTitle(name: title, lang: lang, closeLabel: Str.close.get(lang), onClose: onClose, identifier: "designated.title")
            HStack(spacing: SnSpace.s2) {
                if let floorName { Tag(text: floorName, background: SnColor.ink, foreground: SnColor.onAccent) }
                Text(Str.selectedPointHint.get(lang))
                    .font(SnText.caption)
                    .foregroundStyle(SnColor.ink3)
                    .lineLimit(2)
            }
            .padding(.horizontal, SnSpace.s4)
            HStack(spacing: SnSpace.s2) {
                SnButton(Str.directionsHere.get(lang), .primary, action: onDirections)
                    .accessibilityIdentifier("designated.directions")
                SnButton(Str.startHere.get(lang), .soft, action: onStartHere)
                    .accessibilityIdentifier("designated.startHere")
                Button(action: onToggleSave) {
                    Image(systemName: isSaved ? "star.fill" : "star")
                        .font(.body.weight(.semibold))
                        .foregroundStyle(isSaved ? SnColor.star : SnColor.ink2)
                        .frame(width: SnSpace.hit, height: SnSpace.hit)
                        .background(isSaved ? SnColor.starSoft : SnColor.fill, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
                }
                .buttonStyle(.plain)
                .accessibilityLabel((isSaved ? MySpotStrings.saved : MySpotStrings.save).get(lang))
                .accessibilityIdentifier("designated.saveSpot")
            }
            .padding(.horizontal, SnSpace.s4)
            if let savedSpot {
                SnButton(MySpotStrings.rename.get(lang), .soft, small: true, expand: false) {
                    renameDraft = sanitizeSpotName(savedSpot.name)
                    renaming = true
                }
                .padding(.horizontal, SnSpace.s4)
                .accessibilityIdentifier("designated.renameSpot")
            }
        }
        .alert(MySpotStrings.rename.get(lang), isPresented: $renaming) {
            TextField(MySpotStrings.renamePlaceholder.get(lang), text: $renameDraft)
            Button(Str.cancel.get(lang), role: .cancel) {}
            Button(Str.done.get(lang)) {
                if let savedSpot, !renameDraft.isBlank {
                    onRenameSpot(savedSpot.id, renameDraft)
                }
            }
        }
        .onChange(of: renameDraft) { _, next in
            if next.count > maxSpotNameLen {
                renameDraft = String(next.prefix(maxSpotNameLen))
            }
        }
    }
}

/// Device-local My Spots list for the active station: open, route to/from, rename (<= 40 chars), or remove.
private struct MySpotsContent: View {
    let spots: [ResolvedMySpot]
    let lang: Lang
    let onOpen: (String) -> Void
    let onRouteTo: (String) -> Void
    let onStartFrom: (String) -> Void
    let onRename: (String, String) -> Void
    let onRemove: (String) -> Void
    let onClose: () -> Void

    @State private var editingSpot: MySpot?
    @State private var renameDraft = ""

    var body: some View {
        VStack(alignment: .leading, spacing: SnSpace.s3) {
            HStack(alignment: .center, spacing: SnSpace.s2) {
                Image(systemName: "star.fill")
                    .font(.title3)
                    .foregroundStyle(SnColor.star)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(MySpotStrings.mySpots.get(lang))
                        .font(SnText.title)
                        .foregroundStyle(SnColor.ink)
                        .lineLimit(1)
                        .accessibilityAddTraits(.isHeader)
                    Text(Str.resultCount(spots.count, lang))
                        .font(SnText.caption)
                        .foregroundStyle(SnColor.ink3)
                }
                Spacer(minLength: SnSpace.s2)
                IconButton(systemName: "xmark", label: Str.close.get(lang), action: onClose)
                    .background(SnColor.fill, in: Circle())
                    .accessibilityIdentifier("mySpots.close")
            }
            .padding(.horizontal, SnSpace.s4)
            .padding(.top, SnSpace.s4)

            if spots.isEmpty {
                Text(MySpotStrings.mySpotsEmpty.get(lang))
                    .font(SnText.body)
                    .foregroundStyle(SnColor.ink3)
                    .padding(.horizontal, SnSpace.s4)
                    .padding(.vertical, SnSpace.s3)
                    .accessibilityIdentifier("mySpots.empty")
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(spots.enumerated()), id: \.element.id) { index, resolved in
                        let spot = resolved.spot
                        VStack(alignment: .leading, spacing: SnSpace.s2) {
                            Button { onOpen(spot.id) } label: {
                                HStack(spacing: SnSpace.s3) {
                                    Image(systemName: "star.fill")
                                        .font(.subheadline)
                                        .foregroundStyle(SnColor.star)
                                        .frame(width: 34, height: 34)
                                        .background(SnColor.starSoft, in: Circle())
                                        .accessibilityHidden(true)
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(spot.name)
                                            .font(SnText.body.weight(.medium))
                                            .foregroundStyle(SnColor.ink)
                                            .lineLimit(1)
                                        if let poi = resolved.poi, poi.name.get(lang) != spot.name {
                                            Text(poi.name.get(lang))
                                                .font(SnText.caption)
                                                .foregroundStyle(SnColor.ink3)
                                                .lineLimit(1)
                                        } else if resolved.poi == nil {
                                            Text(MySpotStrings.mapPoint.get(lang))
                                                .font(SnText.caption)
                                                .foregroundStyle(SnColor.ink3)
                                                .lineLimit(1)
                                        }
                                    }
                                    Spacer(minLength: SnSpace.s2)
                                    if let floor = resolved.floorShortName {
                                        Tag(text: floor, background: SnColor.ink, foreground: SnColor.onAccent)
                                    }
                                }
                                .frame(minHeight: SnSpace.hit)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier("mySpots.row.\(spot.id)")

                            HStack(spacing: SnSpace.s2) {
                                SnButton(Str.route.get(lang), .primary, small: true, expand: false) {
                                    onRouteTo(spot.id)
                                }
                                .accessibilityIdentifier("mySpots.route.\(spot.id)")
                                SnButton(Str.startHere.get(lang), .soft, small: true, expand: false) {
                                    onStartFrom(spot.id)
                                }
                                .accessibilityIdentifier("mySpots.startFrom.\(spot.id)")
                                Spacer(minLength: 0)
                                Button {
                                    renameDraft = sanitizeSpotName(spot.name)
                                    editingSpot = spot
                                } label: {
                                    Image(systemName: "pencil")
                                        .font(.subheadline.weight(.semibold))
                                        .foregroundStyle(SnColor.ink2)
                                        .frame(width: 36, height: 36)
                                        .background(SnColor.fill, in: Circle())
                                }
                                .buttonStyle(.plain)
                                .accessibilityLabel(MySpotStrings.rename.get(lang))
                                .accessibilityIdentifier("mySpots.rename.\(spot.id)")
                                Button {
                                    onRemove(spot.id)
                                } label: {
                                    Image(systemName: "trash")
                                        .font(.subheadline.weight(.semibold))
                                        .foregroundStyle(SnColor.danger)
                                        .frame(width: 36, height: 36)
                                        .background(SnColor.dangerSoft, in: Circle())
                                }
                                .buttonStyle(.plain)
                                .accessibilityLabel(MySpotStrings.remove.get(lang))
                                .accessibilityIdentifier("mySpots.remove.\(spot.id)")
                            }
                        }
                        .padding(.horizontal, SnSpace.s4)
                        .padding(.vertical, SnSpace.s2)
                        if index + 1 < spots.count {
                            Divider().padding(.leading, SnSpace.s4)
                        }
                    }
                }
            }
        }
        .padding(.bottom, SnSpace.s4)
        .alert(
            MySpotStrings.rename.get(lang),
            isPresented: Binding(
                get: { editingSpot != nil },
                set: { if !$0 { editingSpot = nil } }
            )
        ) {
            TextField(MySpotStrings.renamePlaceholder.get(lang), text: $renameDraft)
            Button(Str.cancel.get(lang), role: .cancel) { editingSpot = nil }
            Button(Str.done.get(lang)) {
                if let target = editingSpot, !renameDraft.isBlank {
                    onRename(target.id, renameDraft)
                }
                editingSpot = nil
            }
        }
        .onChange(of: renameDraft) { _, next in
            if next.count > maxSpotNameLen {
                renameDraft = String(next.prefix(maxSpotNameLen))
            }
        }
    }
}

private struct PreviewContent: View {
    let preview: RoutePreview
    let floorName: (String?) -> String
    let lang: Lang
    let onClose: () -> Void
    let onEditEndpoint: (RouteEndpointSlot) -> Void
    let onSwap: () -> Void
    let onProfile: (RouteProfile) -> Void
    let onPreferIndoor: (Bool) -> Void
    let onStart: () -> Void
    var onPickWhereIAm: () -> Void = {}
    var placeContent: PlaceContent = PlaceContent()
    var loadHero: (String) async -> CGImage? = { _ in nil }

    private var destinationPoiId: String? {
        if case .place(let poi) = preview.destination { return poi.poiId }
        return nil
    }

    var body: some View {
        VStack(alignment: .leading, spacing: SnSpace.s3) {
            HStack(alignment: .top, spacing: SnSpace.s2) {
                VStack(spacing: 0) {
                    EndpointRow(
                        dotColor: SnColor.route,
                        prefix: Str.from.get(lang),
                        value: preview.origin.label(lang, floorName: floorName),
                        primary: false,
                        identifier: "preview.from",
                        action: { onEditEndpoint(.origin) }
                    )
                    Divider()
                        .padding(.leading, SnSpace.s4 + SnSpace.s2)
                    EndpointRow(
                        dotColor: SnColor.brand,
                        prefix: Str.to.get(lang),
                        value: preview.destination.label(lang, floorName: floorName),
                        primary: true,
                        identifier: "preview.to",
                        action: { onEditEndpoint(.destination) }
                    )
                }
                .background(SnColor.fill, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier("preview.title")

                VStack(spacing: SnSpace.s2) {
                    IconButton(systemName: "xmark", label: Str.close.get(lang), action: onClose)
                        .background(SnColor.fill, in: Circle())
                        .accessibilityIdentifier("sheet.close")
                    IconButton(systemName: "arrow.up.arrow.down", label: Str.swapEndpoints.get(lang), action: onSwap)
                        .background(SnColor.fill, in: Circle())
                        .accessibilityIdentifier("preview.swap")
                }
            }
            .padding(.horizontal, SnSpace.s4)
            .padding(.top, SnSpace.s4)

            Segmented(
                options: RouteProfile.allCases,
                selected: preview.profile,
                onSelect: onProfile,
                identifier: { "preview.profile.\($0.rawValue)" }
            ) { profile, active in
                ProfileOption(
                    profile: profile,
                    plan: preview.sameEndpoints ? nil : preview.options[profile],
                    active: active,
                    lang: lang
                )
            }
            .padding(.horizontal, SnSpace.s4)
            .accessibilityElement(children: .contain)
            .accessibilityLabel(Str.profile.get(lang))

            Toggle(isOn: Binding(get: { preview.preferIndoor }, set: onPreferIndoor)) {
                Text(Str.preferIndoor.get(lang))
                    .font(SnText.callout)
                    .foregroundStyle(SnColor.ink)
            }
            .tint(SnColor.brand)
            .padding(.horizontal, SnSpace.s3)
            .padding(.vertical, SnSpace.s2)
            .background(SnColor.fill, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
            .padding(.horizontal, SnSpace.s4)
            .accessibilityIdentifier("preview.preferIndoor")

            if preview.needsOrigin {
                let slot: RouteEndpointSlot = preview.origin == .currentLocation ? .origin : .destination
                OriginNeededNotice(
                    slot: slot,
                    lang: lang,
                    onPickWhereIAm: onPickWhereIAm,
                    onChooseEndpoint: { onEditEndpoint(slot) }
                )
            } else if preview.sameEndpoints {
                SameEndpointsNotice(lang: lang)
            } else if let selected = preview.selected {
                if !selected.isRoute {
                    RefusalNotice(plan: selected, profile: preview.profile, lang: lang)
                } else {
                    Text(Format.routeSummary(selected, floorName: floorName, lang))
                        .font(SnText.sign)
                        .foregroundStyle(SnColor.ink)
                        .padding(.horizontal, SnSpace.s4)
                        .accessibilityIdentifier("preview.summary")
                    if selected.stepFree {
                        Tag(text: "♿ " + Str.noStairs.get(lang), background: SnColor.stepfreeSoft, foreground: SnColor.stepfreeInk)
                            .padding(.horizontal, SnSpace.s4)
                    }
                    if !selected.warnings.isEmpty {
                        RouteWarningTags(warnings: selected.warnings, lang: lang, identifier: "preview.warnings")
                            .padding(.horizontal, SnSpace.s4)
                    }
                    SnButton(Str.start.get(lang), .primary, action: onStart)
                        .padding(.horizontal, SnSpace.s4)
                        .accessibilityIdentifier("preview.start")
                    StepList(
                        plan: selected,
                        floorName: floorName,
                        lang: lang,
                        destinationPoiId: destinationPoiId,
                        placeContent: placeContent,
                        loadHero: loadHero
                    )
                }
            } else {
                NoRouteFoundNotice(lang: lang)
            }
        }
        .padding(.bottom, SnSpace.s4)
    }
}

private struct EndpointRow: View {
    let dotColor: Color
    let prefix: String
    let value: String
    let primary: Bool
    let identifier: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: SnSpace.s2) {
                Circle()
                    .fill(dotColor)
                    .frame(width: 8, height: 8)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 1) {
                    Text(prefix)
                        .font(SnText.micro)
                        .foregroundStyle(SnColor.ink3)
                        .lineLimit(1)
                    Text(value)
                        .font(primary ? SnText.headline : SnText.callout)
                        .foregroundStyle(SnColor.ink)
                        .lineLimit(2)
                        .minimumScaleFactor(0.8)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: SnSpace.s1)
                Image(systemName: "chevron.right")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(SnColor.ink3)
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, SnSpace.s3)
            .padding(.vertical, SnSpace.s2)
            .frame(minHeight: SnSpace.hit)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(primary ? [.isButton, .isHeader] : .isButton)
        .accessibilityIdentifier(identifier)
    }
}

/// No position fix for the end of the route that is "current location": pick where I am, or choose that end.
private struct OriginNeededNotice: View {
    let slot: RouteEndpointSlot
    let lang: Lang
    let onPickWhereIAm: () -> Void
    let onChooseEndpoint: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: SnSpace.s2) {
            Text((slot == .origin ? Str.originPrompt : Str.destinationPrompt).get(lang))
                .font(SnText.callout.weight(.semibold))
                .foregroundStyle(SnColor.warn)
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: SnSpace.s2) {
                SnButton(Str.pickWhereIAm.get(lang), .primary, small: true, action: onPickWhereIAm)
                SnButton((slot == .origin ? Str.chooseStart : Str.chooseDestination).get(lang), .soft, small: true, action: onChooseEndpoint)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(SnSpace.s3)
        .background(SnColor.warnSoft, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
        .padding(.horizontal, SnSpace.s4)
        .accessibilityIdentifier("preview.originNeeded")
    }
}

/// What a route cannot vouch for, as warning tags: side by side, or stacked when they do not fit.
/// VoiceOver reads them as one element.
private struct RouteWarningTags: View {
    let warnings: RouteWarnings
    let lang: Lang
    let identifier: String

    var body: some View {
        let texts = warnings.texts.map { $0.get(lang) }
        ViewThatFits(in: .horizontal) {
            HStack(spacing: SnSpace.s2) { tags(texts) }
            VStack(alignment: .leading, spacing: SnSpace.s1) { tags(texts) }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(texts.joined(separator: ", "))
        .accessibilityIdentifier(identifier)
    }

    @ViewBuilder
    private func tags(_ texts: [String]) -> some View {
        ForEach(texts, id: \.self) { text in
            Tag(text: text, background: SnColor.warnSoft, foreground: SnColor.warn)
        }
    }
}

private struct SameEndpointsNotice: View {
    let lang: Lang

    var body: some View {
        VStack(alignment: .leading, spacing: SnSpace.s1) {
            Text(Str.sameEndpointsTitle.get(lang)).font(SnText.headline).foregroundStyle(SnColor.ink)
            Text(Str.sameEndpointsBody.get(lang)).font(SnText.callout).foregroundStyle(SnColor.ink2)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(SnSpace.s3)
        .background(SnColor.fill, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
        .padding(.horizontal, SnSpace.s4)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("preview.sameEndpoints")
    }
}

private struct NoRouteFoundNotice: View {
    let lang: Lang

    var body: some View {
        VStack(alignment: .leading, spacing: SnSpace.s1) {
            Text(Str.noRouteFoundTitle.get(lang)).font(SnText.headline).foregroundStyle(SnColor.ink)
            Text(Str.noRouteFoundBody.get(lang)).font(SnText.callout).foregroundStyle(SnColor.ink2)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(SnSpace.s3)
        .background(SnColor.fill, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
        .padding(.horizontal, SnSpace.s4)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("preview.noRoute")
    }
}

private struct ProfileOption: View {
    let profile: RouteProfile
    let plan: RoutePlan?
    let active: Bool
    let lang: Lang

    var body: some View {
        let summary = plan.map { $0.isRoute ? "\(Format.minutes($0.durationS, lang)) · \(Format.metres($0.distanceM))" : "—" } ?? "—"
        VStack(alignment: .leading, spacing: 2) {
            Text(profile.label.get(lang))
                .font(SnText.caption)
                .foregroundStyle(profile == .stepFree ? SnColor.stepfreeInk : SnColor.ink2)
                .lineLimit(1)
                .minimumScaleFactor(0.75)
            Text(summary)
                .font(SnText.sign)
                .foregroundStyle(active ? SnColor.ink : SnColor.ink2)
                .lineLimit(1)
                .minimumScaleFactor(0.7)
        }
        .accessibilityElement(children: .combine)
    }
}

/// A refused request, said plainly — and never answered with a stepped route (ADR-05).
private struct RefusalNotice: View {
    let plan: RoutePlan
    let profile: RouteProfile
    let lang: Lang

    var body: some View {
        VStack(alignment: .leading, spacing: SnSpace.s1) {
            if plan.outcome == "step_free_blocked_by_outage" || profile == .stepFree {
                Text(Str.noRouteTitle.get(lang)).font(SnText.headline)
                Text(Str.noRouteBody.get(lang)).font(SnText.callout)
                Text(Str.noRouteHelp.get(lang)).font(SnText.caption).padding(.top, SnSpace.s1)
            } else {
                Text(Str.noRouteGeneric.get(lang)).font(SnText.callout)
            }
        }
        .foregroundStyle(SnColor.dangerInk)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(SnSpace.s3)
        .background(SnColor.dangerSoft, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
        .padding(.horizontal, SnSpace.s4)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("preview.refused")
    }
}

private struct StepList: View {
    let plan: RoutePlan
    let floorName: (String?) -> String
    let lang: Lang
    var destinationPoiId: String? = nil
    var placeContent: PlaceContent = PlaceContent()
    var loadHero: (String) async -> CGImage? = { _ in nil }

    var body: some View {
        let steps = plan.guidance?.steps ?? []
        VStack(alignment: .leading, spacing: 0) {
            Text(Str.stepList.get(lang))
                .font(SnText.micro)
                .foregroundStyle(SnColor.ink3)
                .padding(.horizontal, SnSpace.s4)
                .padding(.bottom, SnSpace.s1)
                .accessibilityAddTraits(.isHeader)
            ForEach(Array(steps.enumerated()), id: \.offset) { index, step in
                let thumbPoiId: String? = {
                    if let landmark = step.landmarkPoiId, !landmark.isBlank { return landmark }
                    if step.maneuver == "arrive" { return destinationPoiId }
                    return nil
                }()
                let showThumbPoiId: String? = {
                    guard let poiId = thumbPoiId, StoreSections.of(placeContent[poiId]).hero else { return nil }
                    return poiId
                }()
                WithSidecarHero(
                    photoKey: showThumbPoiId.map { placeContent.heroKey($0) },
                    load: {
                        guard let poiId = showThumbPoiId else { return nil }
                        return await loadHero(poiId)
                    }
                ) { thumbImage in
                    HStack(spacing: SnSpace.s2) {
                        Text(floorName(step.levelId))
                            .font(SnText.micro)
                            .foregroundStyle(SnColor.ink2)
                            .frame(minWidth: 34, alignment: .leading)
                        Text(step.instruction.get(lang))
                            .font(SnText.callout)
                            .foregroundStyle(SnColor.ink)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        if let thumbImage {
                            SidecarThumbImage(image: thumbImage, side: 36, identifier: "step.sidecar.thumb.\(index)")
                        }
                        if index > 0 && step.distanceM >= 1 {
                            Text(Format.metres(step.distanceM)).font(SnText.caption).foregroundStyle(SnColor.ink3)
                        }
                    }
                }
                .padding(.horizontal, SnSpace.s4)
                .padding(.vertical, 6)
                .accessibilityElement(children: .combine)
            }
        }
    }
}

/// The navigation HUD (`NavHeader` in `NavSheet.tsx`): compact 132 pt collapsed card
/// (ETA + metres + compact floor trip strip + 3 compact controls: Overview, Options, End)
/// with actionable prompt cards, mid-trip options, and step list in the expanded detent.
private struct NavHud: View {
    let navigation: Navigation
    let here: Estimate?
    let floorName: (String?) -> String
    let lang: Lang
    let onOverview: (Bool) -> Void
    let onToggleOptions: () -> Void
    let onEnd: () -> Void
    let onPeekFloor: (Int, String) -> Void
    let onAcceptReroute: () -> Void
    let onDismissReroute: () -> Void
    let onConfirmFloor: (String) -> Void
    let onConfirmArrivedFloor: (String) -> Void
    let onConfirmArrival: () -> Void
    let onFixPosition: () -> Void
    let onTakeStairsAlt: () -> Void
    let onProfile: (RouteProfile) -> Void
    let onPreferIndoor: (Bool) -> Void
    let onTogglePlay: () -> Void
    let onPrevStep: () -> Void
    let onNextStep: () -> Void
    let onBlockConnector: () -> Void
    let voicePref: VoicePreference
    let hapticsEnabled: Bool
    let prepareHaptics: Bool
    let isHeadphones: Bool
    let onVoicePref: (VoicePreference) -> Void
    let onHapticsEnabled: (Bool) -> Void
    let onPrepareHaptics: (Bool) -> Void
    var positionStatus: PositionStatus = .locked
    var zoneAmbiguous: Bool = false
    var onZonePrompt: () -> Void = {}
    var savedSpot: MySpot? = nil
    var destinationContent: ContentRecord? = nil
    var destinationPhotoKey: String = ""
    var loadDestinationHero: () async -> CGImage? = { nil }
    var placeContent: PlaceContent = PlaceContent()
    var loadStepHero: (String) async -> CGImage? = { _ in nil }
    var onToggleSaveDestination: (() -> Void)? = nil
    var onViewDetails: (() -> Void)? = nil
    var showDemoControls: Bool = false
    var liveSensorsEnabled: Bool = false
    var onScrub: (Double) -> Void = { _ in }

    private var destinationPoiId: String? {
        if case .place(let poi) = navigation.destination { return poi.poiId }
        return nil
    }

    var body: some View {
        let nav = navigation.nav
        let total = max(navigation.walk.totalM, 0.1)
        let progressM = nav?.progressM ?? navigation.walk.progressM
        let remainingM = nav?.hud.remainingM ?? navigation.progress?.remainingM ?? max(total - progressM, 0)
        let remainingS = nav?.hud.remainingS ?? navigation.progress?.remainingS ?? (remainingM / DemoWalk.walkMps)
        let arrived = navigation.arrived
        let fraction = arrived ? 1.0 : min(max(nav?.hud.progress ?? (progressM / total), 0), 1)
        let strip = nav?.hud.strip ?? []
        let stripAt = nav?.hud.stripAt ?? fraction
        let steps = navigation.plan.guidance?.steps ?? []
        let startIdx = min(max(nav?.stepIndex ?? 0, 0), steps.count)
        let canBlockConnector = nav?.transition?.assetId != nil
            || steps.dropFirst(startIdx).contains { ($0.assetId?.isBlank == false) }
        let arrivedFloorTarget: (levelId: String, shortName: String)? = {
            guard !arrived else { return nil }
            if let suggested = here?.suggestedLevelId, !suggested.isBlank {
                return (suggested, floorName(suggested))
            }
            if let transition = nav?.transition, !transition.to.levelId.isBlank {
                let short = transition.to.shortName.isBlank ? floorName(transition.to.levelId) : transition.to.shortName
                return (transition.to.levelId, short)
            }
            return nil
        }()

        VStack(alignment: .leading, spacing: SnSpace.s2) {
            if arrived {
                ArrivalCard(
                    destination: navigation.destination,
                    arrival: nav?.arrival,
                    floorName: floorName,
                    lang: lang,
                    savedSpot: savedSpot,
                    content: destinationContent,
                    photoKey: destinationPhotoKey,
                    loadHero: loadDestinationHero,
                    onToggleSave: onToggleSaveDestination,
                    onViewDetails: onViewDetails,
                    onDone: onEnd
                )
                .padding(.horizontal, SnSpace.s4)
            } else {
                HStack(alignment: .lastTextBaseline, spacing: 8) {
                    Text(Format.remaining(remainingS, lang))
                        .font(SnText.title.monospacedDigit())
                        .foregroundStyle(SnColor.ink)
                        .lineLimit(1)
                        .minimumScaleFactor(0.8)
                        .accessibilityIdentifier("nav.remaining")
                    Text("\(Format.metres(remainingM)) · \(Format.arrival(nowMs: Int64(Date().timeIntervalSince1970 * 1000), remainingS: remainingS, lang))")
                        .font(SnText.caption.monospacedDigit())
                        .foregroundStyle(SnColor.ink2)
                        .lineLimit(1)
                        .minimumScaleFactor(0.8)
                        .accessibilityIdentifier("nav.distance")
                    if positionStatus == .ambiguous {
                        Tag(
                            text: (zoneAmbiguous ? Str.positionAmbiguous : Str.positionApproximate).get(lang),
                            background: SnColor.warnSoft,
                            foreground: SnColor.warn
                        )
                        .accessibilityIdentifier("nav.hud.positionAmbiguous")
                    }
                }
                .padding(.horizontal, SnSpace.s4)

                if zoneAmbiguous {
                    SnButton(Str.zoneAmbiguousPrompt.get(lang), .tinted, small: true, action: onZonePrompt)
                        .padding(.horizontal, SnSpace.s4)
                        .accessibilityIdentifier("nav.hud.zoneAmbiguous")
                }
                if !navigation.warnings.isEmpty {
                    RouteWarningTags(warnings: navigation.warnings, lang: lang, identifier: "nav.hud.warnings")
                        .padding(.horizontal, SnSpace.s4)
                }

                let showProgressBar = liveSensorsEnabled || showDemoControls
                if !strip.isEmpty {
                    NavTripStrip(
                        segments: strip,
                        stripAt: stripAt,
                        lang: lang,
                        showProgressBar: showProgressBar,
                        onPeekFloor: onPeekFloor
                    )
                    .padding(.horizontal, SnSpace.s4)
                } else if showProgressBar {
                    ProgressView(value: fraction)
                        .tint(SnColor.route)
                        .padding(.horizontal, SnSpace.s4)
                        .accessibilityLabel(Str.routeProgress.get(lang))
                        .accessibilityIdentifier("nav.progress")
                }

                if showDemoControls {
                    let paused = navigation.nav?.phase.isPaused == true || !navigation.walk.playing
                    VStack(alignment: .leading, spacing: SnSpace.s1) {
                        Slider(
                            value: Binding(
                                get: { min(max(progressM, 0), total) },
                                set: { onScrub($0) }
                            ),
                            in: 0...total
                        )
                        .tint(SnColor.route)
                        .accessibilityLabel(Str.routeProgress.get(lang))
                        .accessibilityIdentifier("nav.demo.scrubber")

                        HStack(spacing: SnSpace.s2) {
                            SnButton(Str.prevStep.get(lang), .soft, small: true, action: onPrevStep)
                                .accessibilityIdentifier("nav.demo.prev")
                            SnButton((paused ? Str.resume : Str.pause).get(lang), .tinted, small: true, action: onTogglePlay)
                                .accessibilityIdentifier("nav.demo.playPause")
                            SnButton(Str.nextStep.get(lang), .soft, small: true, action: onNextStep)
                                .accessibilityIdentifier("nav.demo.next")
                        }
                    }
                    .padding(SnSpace.s2)
                    .background(SnColor.surfaceSunken, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
                    .padding(.horizontal, SnSpace.s4)
                    .accessibilityElement(children: .contain)
                    .accessibilityIdentifier("nav.demo.controls")
                }

                HStack(spacing: 0) {
                    let following = navigation.following
                    HStack(spacing: 8) {
                        Button { onOverview(!following) } label: {
                            Label(
                                following ? Str.overview.get(lang) : Str.headingUp.get(lang),
                                systemImage: following ? "map" : "location.north.line.fill"
                            )
                            .lineLimit(1)
                            .minimumScaleFactor(0.75)
                            .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(SnButtonStyle(kind: following ? .soft : .tinted, small: true))
                        .accessibilityIdentifier("nav.overview")

                        Button(action: onToggleOptions) {
                            Label(Str.options.get(lang), systemImage: "slider.horizontal.3")
                                .lineLimit(1)
                                .minimumScaleFactor(0.75)
                                .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(SnButtonStyle(kind: navigation.optionsOpen ? .tinted : .soft, small: true))
                        .accessibilityIdentifier("nav.options")
                    }

                    // 16 pt visual isolation + hairline divider so walking thumb taps never accidentally hit End.
                    Rectangle()
                        .fill(SnColor.hairline)
                        .frame(width: 1, height: 22)
                        .padding(.leading, 8)
                        .padding(.trailing, 7)
                        .accessibilityHidden(true)

                    Button(action: onEnd) {
                        Text(Str.end.get(lang))
                            .lineLimit(1)
                            .minimumScaleFactor(0.8)
                    }
                    .buttonStyle(SnButtonStyle(kind: .danger, small: true))
                    .accessibilityIdentifier("nav.end")
                }
                .padding(.horizontal, SnSpace.s4)
            }

            if let target = arrivedFloorTarget {
                SnButton(Str.arrivedOnFloor(target.shortName).get(lang), .tinted, small: true) {
                    onConfirmArrivedFloor(target.levelId)
                }
                .padding(.horizontal, SnSpace.s4)
                .accessibilityIdentifier("nav.arrivedOnFloor")
            }

            if let prompt = nav?.prompt {
                NavPromptCard(
                    prompt: prompt,
                    lang: lang,
                    blocked: nav?.phase.isBlocked == true,
                    onEnd: onEnd,
                    onAcceptReroute: onAcceptReroute,
                    onDismissReroute: onDismissReroute,
                    onConfirmFloor: onConfirmFloor,
                    onConfirmArrival: onConfirmArrival,
                    onFixPosition: onFixPosition,
                    onTakeStairsAlt: onTakeStairsAlt
                )
                .padding(.horizontal, SnSpace.s4)
                .padding(.top, SnSpace.s1)
            }

            if navigation.optionsOpen && !arrived {
                NavOptionsPanel(
                    navigation: navigation,
                    canBlockConnector: canBlockConnector,
                    voicePref: voicePref,
                    hapticsEnabled: hapticsEnabled,
                    prepareHaptics: prepareHaptics,
                    isHeadphones: isHeadphones,
                    lang: lang,
                    onProfile: onProfile,
                    onPreferIndoor: onPreferIndoor,
                    onTogglePlay: onTogglePlay,
                    onPrevStep: onPrevStep,
                    onNextStep: onNextStep,
                    onBlockConnector: onBlockConnector,
                    onFixPosition: onFixPosition,
                    onVoicePref: onVoicePref,
                    onHapticsEnabled: onHapticsEnabled,
                    onPrepareHaptics: onPrepareHaptics,
                    showDemoControls: showDemoControls
                )
                .padding(.horizontal, SnSpace.s4)
                .padding(.top, SnSpace.s1)
            }

            StepList(
                plan: navigation.plan,
                floorName: floorName,
                lang: lang,
                destinationPoiId: destinationPoiId,
                placeContent: placeContent,
                loadHero: loadStepHero
            )
            .padding(.top, SnSpace.s2)
        }
        .padding(.top, SnSpace.s3)
        .padding(.bottom, SnSpace.s4)
    }
}

private struct ArrivalCard: View {
    let destination: RouteEndpoint
    let arrival: NavArrival?
    let floorName: (String?) -> String
    let lang: Lang
    let savedSpot: MySpot?
    let content: ContentRecord?
    let photoKey: String
    let loadHero: () async -> CGImage?
    let onToggleSave: (() -> Void)?
    let onViewDetails: (() -> Void)?
    let onDone: () -> Void

    private var poi: Poi? {
        if case .place(let p) = destination { return p }
        return nil
    }

    private var title: String {
        if let spot = savedSpot { return spot.name }
        return destination.label(lang, floorName: floorName)
    }

    private var secondaryJa: String? {
        guard let ja = poi?.name.secondaryJa(lang), ja != title else { return nil }
        return ja
    }

    private var floorTag: String? {
        if let short = arrival?.level.shortName, !short.isBlank { return short }
        switch destination {
        case .place(let p):
            let name = floorName(p.levelId)
            return (!name.isBlank && name != "—") ? name : nil
        case .picked(let pt):
            if let short = pt.floorShortName, !short.isBlank { return short }
            let name = floorName(pt.levelId)
            return (!name.isBlank && name != "—") ? name : nil
        case .currentLocation:
            return nil
        }
    }

    var body: some View {
        let sections = StoreSections.of(content)
        let hasHours = sections.hours && !(content?.hours ?? "").isBlank
        let hasBadges = sections.badges
        let showSidecarMeta = content != nil && (hasHours || hasBadges)
        let isSaved = savedSpot != nil

        VStack(alignment: .leading, spacing: SnSpace.s3) {
            HStack(spacing: SnSpace.s2) {
                HStack(spacing: 5) {
                    Image(systemName: "checkmark.circle.fill")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(SnColor.ok)
                    Text(Str.arrived.get(lang))
                        .font(SnText.callout.weight(.bold))
                        .foregroundStyle(SnColor.ok)
                        .lineLimit(1)
                        .accessibilityIdentifier("nav.remaining")
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 4)
                .background(SnColor.ok.opacity(0.12), in: Capsule())

                if let floorTag {
                    Tag(text: floorTag, background: SnColor.ink, foreground: SnColor.onAccent)
                        .accessibilityIdentifier("nav.arrival.floor")
                }
            }

            WithSidecarHero(
                photoKey: (sections.hero && !photoKey.isBlank) ? photoKey : nil,
                load: loadHero
            ) { arrivalImage in
                HStack(alignment: .center, spacing: SnSpace.s3) {
                    if let arrivalImage {
                        SidecarThumbImage(image: arrivalImage, side: 56, identifier: "nav.arrival.hero")
                    }
                    VStack(alignment: .leading, spacing: 2) {
                        Text(title)
                            .font(SnText.title)
                            .foregroundStyle(SnColor.ink)
                            .lineLimit(2)
                            .accessibilityIdentifier("nav.arrival.title")
                        if let secondaryJa {
                            Text(secondaryJa)
                                .font(SnText.caption)
                                .foregroundStyle(SnColor.ink2)
                                .lineLimit(1)
                                .environment(\.locale, Locale(identifier: "ja"))
                                .accessibilityIdentifier("nav.arrival.secondaryJa")
                        }
                    }
                    Spacer(minLength: SnSpace.s1)
                    if let onToggleSave {
                        Button(action: onToggleSave) {
                            HStack(spacing: 5) {
                                Image(systemName: isSaved ? "star.fill" : "star")
                                    .font(.system(size: 14, weight: .semibold))
                                    .foregroundStyle(isSaved ? SnColor.star : SnColor.ink2)
                                Text((isSaved ? MySpotStrings.saved : MySpotStrings.save).get(lang))
                                    .font(SnText.caption.weight(.semibold))
                                    .foregroundStyle(isSaved ? SnColor.warn : SnColor.ink)
                                    .lineLimit(1)
                            }
                            .padding(.horizontal, 12)
                            .padding(.vertical, 8)
                            .background(isSaved ? SnColor.starSoft : SnColor.fill, in: Capsule())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("nav.arrival.save")
                    }
                }
            }

            if showSidecarMeta, let record = content {
                VStack(alignment: .leading, spacing: SnSpace.s2) {
                    if hasHours, let hours = record.hours {
                        HStack(spacing: SnSpace.s2) {
                            Text(PlaceContentStrings.hours.get(lang))
                                .font(SnText.caption.weight(.semibold))
                            Text(hours)
                                .font(SnText.caption)
                                .lineLimit(1)
                        }
                        .foregroundStyle(SnColor.ink2)
                        .accessibilityElement(children: .combine)
                        .accessibilityIdentifier("nav.arrival.hours")
                    }
                    if hasBadges {
                        ScrollView(.horizontal, showsIndicators: false) {
                            HStack(spacing: SnSpace.s1) {
                                ForEach(Array(record.contentBadges.prefix(3)), id: \.self) { badge in
                                    Tag(text: badge.label.get(lang), background: SnColor.brandSoft, foreground: SnColor.brandInk)
                                }
                            }
                        }
                        .accessibilityIdentifier("nav.arrival.badges")
                    }
                }
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier("nav.arrival.sidecar")
            }

            HStack(spacing: SnSpace.s2) {
                if poi != nil, let onViewDetails {
                    SnButton(Str.viewDetails.get(lang), .soft, small: true, action: onViewDetails)
                        .accessibilityIdentifier("nav.arrival.details")
                }
                SnButton(Str.done.get(lang), .primary, small: true, action: onDone)
                    .accessibilityIdentifier("nav.done")
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("nav.arrival.card")
    }
}

private struct NavTripStrip: View {
    let segments: [StripSegment]
    let stripAt: Double
    let lang: Lang
    var showProgressBar: Bool = true
    let onPeekFloor: (Int, String) -> Void

    var body: some View {
        let clamped = min(max(stripAt, 0), 1)
        VStack(alignment: .leading, spacing: 4) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 4) {
                    ForEach(Array(segments.enumerated()), id: \.offset) { index, seg in
                        Button { onPeekFloor(index, seg.levelId) } label: {
                            HStack(spacing: 3) {
                                Text(seg.shortName)
                                    .font(SnText.micro.monospacedDigit())
                                    .foregroundStyle(SnColor.ink)
                                if let connector = seg.connector, !connector.isBlank {
                                    Text("→")
                                        .font(SnText.micro)
                                        .foregroundStyle(SnColor.ink3)
                                }
                            }
                            .padding(.horizontal, 7)
                            .padding(.vertical, 3)
                            .background(SnColor.surfaceSunken, in: Capsule())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("nav.strip.\(index)")
                    }
                }
            }
            if showProgressBar {
                ProgressView(value: clamped)
                    .tint(SnColor.route)
                    .accessibilityLabel(Str.routeProgress.get(lang))
                    .accessibilityIdentifier("nav.progress")
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("nav.strip")
    }
}

private struct NavPromptCard: View {
    let prompt: NavPrompt
    let lang: Lang
    /// The core withdrew the route: the prompt offers staff help, another try and End.
    let blocked: Bool
    let onEnd: () -> Void
    let onAcceptReroute: () -> Void
    let onDismissReroute: () -> Void
    let onConfirmFloor: (String) -> Void
    let onConfirmArrival: () -> Void
    let onFixPosition: () -> Void
    let onTakeStairsAlt: () -> Void

    var body: some View {
        let isDanger = prompt.kind == "step_free_blocked" || prompt.kind == "no_route"
        let bg = isDanger ? SnColor.dangerSoft : SnColor.warnSoft
        let fg = isDanger ? SnColor.dangerInk : SnColor.warn

        VStack(alignment: .leading, spacing: SnSpace.s2) {
            switch prompt.kind {
            case "reroute_offer":
                let deltaMin = Int((abs(prompt.deltaS) / 60.0).rounded())
                let sign = prompt.deltaS >= 0 ? "+" : "-"
                let summary: String = {
                    if deltaMin > 0 {
                        return Str.rerouteOfferDelta(sign, deltaMin).get(lang)
                    }
                    return Str.rerouteOfferPlain.get(lang)
                }()
                Text(summary)
                    .font(SnText.callout)
                    .foregroundStyle(fg)
                if prompt.fareGateChange {
                    Tag(text: Str.fareGateChange.get(lang), background: SnColor.surface, foreground: fg)
                }
                HStack(spacing: SnSpace.s2) {
                    SnButton(Str.acceptReroute.get(lang), .primary, small: true, action: onAcceptReroute)
                        .accessibilityIdentifier("nav.prompt.acceptReroute")
                    SnButton(Str.keepRoute.get(lang), .soft, small: true, action: onDismissReroute)
                        .accessibilityIdentifier("nav.prompt.dismissReroute")
                }

            case "wrong_floor":
                let obs = prompt.observed
                let exp = prompt.expected
                let headline: String = {
                    let o = obs?.shortName ?? "—"
                    let e = exp?.shortName ?? "—"
                    return Str.wrongFloorHeadline(o, e).get(lang)
                }()
                Text(headline)
                    .font(SnText.callout)
                    .foregroundStyle(fg)
                HStack(spacing: SnSpace.s2) {
                    if let obs {
                        let label = Str.rerouteFromFloorLabel(obs.shortName).get(lang)
                        SnButton(label, .primary, small: true) { onConfirmFloor(obs.levelId) }
                            .accessibilityIdentifier("nav.prompt.confirmObserved")
                    }
                    if let exp {
                        let label = Str.switchToFloorLabel(exp.shortName).get(lang)
                        SnButton(label, .soft, small: true) { onConfirmFloor(exp.levelId) }
                            .accessibilityIdentifier("nav.prompt.confirmExpected")
                    }
                }

            case "elevator_wait_alternative":
                let title = Str.elevatorWaitPrompt(prompt.waitedS).get(lang)
                Text(title)
                    .font(SnText.callout)
                    .foregroundStyle(fg)
                SnButton(Str.takeStairsAlt.get(lang), .soft, small: true, action: onTakeStairsAlt)
                    .accessibilityIdentifier("nav.prompt.takeStairsAlt")

            case "step_free_blocked", "no_route":
                if prompt.kind == "step_free_blocked" {
                    Text(Str.noRouteTitle.get(lang))
                        .font(SnText.headline)
                        .foregroundStyle(fg)
                    Text(Str.noRouteBody.get(lang))
                        .font(SnText.caption)
                        .foregroundStyle(fg)
                } else {
                    Text(Str.noRouteTripTitle.get(lang))
                        .font(SnText.headline)
                        .foregroundStyle(fg)
                }
                Text(Str.noRouteHelp.get(lang))
                    .font(SnText.caption)
                    .foregroundStyle(fg)
                if blocked {
                    // ADR-05: never steps; staff help, another try, or end the trip.
                    HStack(spacing: SnSpace.s2) {
                        SnButton(Str.tryRouteAgain.get(lang), .primary, small: true, action: onAcceptReroute)
                            .accessibilityIdentifier("nav.prompt.retry")
                        SnButton(Str.end.get(lang), .soft, small: true, action: onEnd)
                            .accessibilityIdentifier("nav.prompt.blockedEnd")
                    }
                }

            case "fix_position":
                Text(Str.fixPosition.get(lang))
                    .font(SnText.callout)
                    .foregroundStyle(fg)
                SnButton(Str.fixPosition.get(lang), .primary, small: true, action: onFixPosition)
                    .accessibilityIdentifier("nav.prompt.fixPosition")

            case "confirm_arrival":
                Text(Str.arrived.get(lang))
                    .font(SnText.callout)
                    .foregroundStyle(fg)
                SnButton(Str.confirmArrival.get(lang), .primary, small: true, action: onConfirmArrival)
                    .accessibilityIdentifier("nav.prompt.confirmArrival")

            default:
                EmptyView()
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(SnSpace.s3)
        .background(bg, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("nav.prompt.\(prompt.kind)")
    }
}

private struct NavOptionsPanel: View {
    let navigation: Navigation
    let canBlockConnector: Bool
    let voicePref: VoicePreference
    let hapticsEnabled: Bool
    let prepareHaptics: Bool
    let isHeadphones: Bool
    let lang: Lang
    let onProfile: (RouteProfile) -> Void
    let onPreferIndoor: (Bool) -> Void
    let onTogglePlay: () -> Void
    let onPrevStep: () -> Void
    let onNextStep: () -> Void
    let onBlockConnector: () -> Void
    let onFixPosition: () -> Void
    let onVoicePref: (VoicePreference) -> Void
    let onHapticsEnabled: (Bool) -> Void
    let onPrepareHaptics: (Bool) -> Void
    var positionStatus: PositionStatus = .locked
    var zoneAmbiguous: Bool = false
    var onZonePrompt: () -> Void = {}
    var showDemoControls: Bool = false

    var body: some View {
        let paused = navigation.nav?.phase.isPaused == true || !navigation.walk.playing
        VStack(alignment: .leading, spacing: SnSpace.s2) {
            Segmented(
                options: RouteProfile.allCases,
                selected: navigation.profile,
                onSelect: onProfile,
                identifier: { "nav.profile.\($0.rawValue)" }
            ) { profile, active in
                Text(profile.label.get(lang))
                    .font(SnText.caption)
                    .foregroundStyle(active ? SnColor.ink : (profile == .stepFree ? SnColor.stepfreeInk : SnColor.ink2))
                    .lineLimit(1)
                    .minimumScaleFactor(0.75)
                    .frame(maxWidth: .infinity, alignment: .center)
            }
            .accessibilityLabel(Str.profile.get(lang))

            Toggle(isOn: Binding(get: { navigation.preferIndoor }, set: onPreferIndoor)) {
                Text(Str.preferIndoor.get(lang))
                    .font(SnText.callout)
                    .foregroundStyle(SnColor.ink)
            }
            .tint(SnColor.brand)
            .padding(.horizontal, SnSpace.s3)
            .padding(.vertical, 6)
            .background(SnColor.surface, in: RoundedRectangle(cornerRadius: SnRadius.sm, style: .continuous))
            .accessibilityIdentifier("nav.preferIndoor")

            VStack(alignment: .leading, spacing: 4) {
                Text(Str.voiceGuidance.get(lang))
                    .font(SnText.caption)
                    .foregroundStyle(SnColor.ink2)
                Segmented(
                    options: VoicePreference.allCases,
                    selected: voicePref,
                    onSelect: onVoicePref,
                    identifier: { "nav.voice.\($0.rawValue)" }
                ) { option, active in
                    Text(option.label.get(lang))
                        .font(SnText.caption)
                        .foregroundStyle(active ? SnColor.ink : SnColor.ink2)
                        .lineLimit(1)
                        .minimumScaleFactor(0.75)
                        .frame(maxWidth: .infinity, alignment: .center)
                }
                .accessibilityLabel(Str.voiceGuidance.get(lang))
                if voicePref == .auto {
                    Text((isHeadphones ? Str.headphonesAlerts : Str.speakerMuted).get(lang))
                        .font(SnText.micro)
                        .foregroundStyle(SnColor.ink3)
                        .accessibilityIdentifier("nav.voice.status")
                }
            }

            Toggle(isOn: Binding(get: { hapticsEnabled }, set: onHapticsEnabled)) {
                Text(Str.haptics.get(lang))
                    .font(SnText.callout)
                    .foregroundStyle(SnColor.ink)
            }
            .tint(SnColor.brand)
            .padding(.horizontal, SnSpace.s3)
            .padding(.vertical, 6)
            .background(SnColor.surface, in: RoundedRectangle(cornerRadius: SnRadius.sm, style: .continuous))
            .accessibilityIdentifier("nav.haptics")

            if hapticsEnabled {
                Toggle(isOn: Binding(get: { prepareHaptics }, set: onPrepareHaptics)) {
                    Text(Str.prepareHaptics.get(lang))
                        .font(SnText.callout)
                        .foregroundStyle(SnColor.ink)
                }
                .tint(SnColor.brand)
                .padding(.horizontal, SnSpace.s3)
                .padding(.vertical, 6)
                .background(SnColor.surface, in: RoundedRectangle(cornerRadius: SnRadius.sm, style: .continuous))
                .accessibilityIdentifier("nav.prepareHaptics")
            }

            if showDemoControls {
                HStack(spacing: SnSpace.s2) {
                    SnButton(Str.prevStep.get(lang), .soft, small: true, action: onPrevStep)
                        .accessibilityIdentifier("nav.step.prev")
                    SnButton((paused ? Str.resume : Str.pause).get(lang), .tinted, small: true, action: onTogglePlay)
                        .accessibilityIdentifier("nav.playPause")
                    SnButton(Str.nextStep.get(lang), .soft, small: true, action: onNextStep)
                        .accessibilityIdentifier("nav.step.next")
                }
            }

            SnButton(Str.fixMyLocation.get(lang), .soft, small: true, action: onFixPosition)
                .accessibilityIdentifier("nav.fixLocation")

            if canBlockConnector {
                SnButton(Str.blockCurrentConnector.get(lang), .danger, small: true, action: onBlockConnector)
                    .accessibilityIdentifier("nav.blockConnector")
            }
        }
        .padding(SnSpace.s3)
        .background(SnColor.surfaceSunken, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("nav.optionsPanel")
    }
}

/// Tier 0 Fix Sheet: effort-ordered quick picks (`position.quick_picks`), fare-zone confirmation
/// (`position.confirm_zone`), and fallback map-tap teleport (`position.pin`).
private struct FixLocationSheet: View {
    let quickPicks: [QuickPick]
    let hasZones: Bool
    let zoneAmbiguous: Bool
    let floorName: (String?) -> String
    let lang: Lang
    let onPick: (QuickPick) -> Void
    let onConfirmZone: (Bool) -> Void
    let onTapOnMap: () -> Void
    let onClose: () -> Void
    var onScanAnchor: (String) -> Bool = { _ in false }
    /// Offered only while there is a fix to clear; opens a confirmation first.
    let onClearPosition: (() -> Void)?

    @State private var signCode = ""
    @State private var signCodeError = false

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: SnSpace.s3) {
                    Text(Str.fixSheetHint.get(lang))
                        .font(SnText.callout)
                        .foregroundStyle(SnColor.ink2)
                        .padding(.horizontal, SnSpace.s4)

                    VStack(alignment: .leading, spacing: SnSpace.s1) {
                        Text(Str.signCodeLabel.get(lang))
                            .font(SnText.caption)
                            .foregroundStyle(SnColor.ink2)
                        HStack(spacing: SnSpace.s2) {
                            TextField(Str.signCodePlaceholder.get(lang), text: $signCode)
                                .textInputAutocapitalization(.characters)
                                .autocorrectionDisabled()
                                .submitLabel(.go)
                                .padding(.horizontal, SnSpace.s3)
                                .padding(.vertical, SnSpace.s2)
                                .background(SnColor.fill, in: RoundedRectangle(cornerRadius: SnRadius.sm, style: .continuous))
                                .overlay(
                                    RoundedRectangle(cornerRadius: SnRadius.sm, style: .continuous)
                                        .stroke(signCodeError ? SnColor.danger : SnColor.hairline, lineWidth: 1)
                                )
                                .onChange(of: signCode) { _, _ in
                                    if signCodeError { signCodeError = false }
                                }
                                .onSubmit { submitSignCode() }
                                .accessibilityIdentifier("fix.signCode.input")
                            SnButton(Str.signCodeSubmit.get(lang), .primary, small: true, expand: false) {
                                submitSignCode()
                            }
                            .disabled(signCode.isBlank)
                            .accessibilityIdentifier("fix.signCode.submit")
                        }
                        if signCodeError {
                            Text(Str.signCodeNotFound.get(lang))
                                .font(SnText.caption)
                                .foregroundStyle(SnColor.dangerInk)
                                .accessibilityIdentifier("fix.signCode.error")
                        }
                    }
                    .padding(.horizontal, SnSpace.s4)

                    if hasZones || zoneAmbiguous {
                        HStack(spacing: SnSpace.s2) {
                            SnButton(Str.paidZone.get(lang), zoneAmbiguous ? .primary : .soft, small: true) {
                                onConfirmZone(true)
                            }
                            .accessibilityIdentifier("fix.zone.paid")
                            SnButton(Str.freeZone.get(lang), zoneAmbiguous ? .tinted : .soft, small: true) {
                                onConfirmZone(false)
                            }
                            .accessibilityIdentifier("fix.zone.free")
                        }
                        .padding(.horizontal, SnSpace.s4)
                    }

                    if !quickPicks.isEmpty {
                        VStack(spacing: 0) {
                            ForEach(Array(quickPicks.enumerated()), id: \.element.id) { index, pick in
                                Button { onPick(pick) } label: {
                                    HStack(spacing: SnSpace.s3) {
                                        Image(systemName: pick.kind == "platform" ? "tram.fill" : "door.left.hand.open")
                                            .font(.body)
                                            .foregroundStyle(SnColor.brand)
                                            .frame(width: 24)
                                            .accessibilityHidden(true)
                                        VStack(alignment: .leading, spacing: 2) {
                                            Text(pick.label(lang))
                                                .font(SnText.body.weight(.medium))
                                                .foregroundStyle(SnColor.ink)
                                                .lineLimit(1)
                                            Text(categoryLabel(pick.kind).get(lang))
                                                .font(SnText.caption)
                                                .foregroundStyle(SnColor.ink3)
                                                .lineLimit(1)
                                        }
                                        Spacer(minLength: SnSpace.s2)
                                        Tag(text: floorName(pick.levelId), background: SnColor.ink, foreground: SnColor.onAccent)
                                    }
                                    .padding(.horizontal, SnSpace.s3)
                                    .padding(.vertical, SnSpace.s2)
                                    .frame(minHeight: SnSpace.hit)
                                    .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                                .accessibilityIdentifier("fix.pick.\(pick.id)")
                                if index + 1 < quickPicks.count {
                                    Divider().padding(.leading, 24 + SnSpace.s3 + SnSpace.s3)
                                }
                            }
                        }
                        .background(SnColor.fill, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
                        .padding(.horizontal, SnSpace.s4)
                    }

                    SnButton(Str.pickOnMap.get(lang), .tinted, action: onTapOnMap)
                        .padding(.horizontal, SnSpace.s4)
                        .accessibilityIdentifier("fix.tapOnMap")

                    if let onClearPosition {
                        SnButton(Str.clearPosition.get(lang), .soft, action: onClearPosition)
                            .padding(.horizontal, SnSpace.s4)
                            .accessibilityIdentifier("fix.clearPosition")
                    }
                }
                .padding(.top, SnSpace.s2)
                .padding(.bottom, SnSpace.s4)
            }
            .navigationTitle(Str.fixSheetTitle.get(lang))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(Str.close.get(lang), action: onClose)
                        .accessibilityIdentifier("fix.close")
                }
            }
        }
    }

    private func submitSignCode() {
        let trimmed = signCode.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        if onScanAnchor(trimmed) {
            signCode = ""
            signCodeError = false
        } else {
            signCodeError = true
        }
    }
}
