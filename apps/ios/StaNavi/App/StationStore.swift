import CoreGraphics
import Foundation
import Observation
import os
import UIKit

/// Owns the native handles of the station on show — package, session, map —
/// and the `MapHost` that draws it. A package switch builds the new set off
/// the main thread (opening verifies the package, and the map decodes the
/// meshes), then swaps it in on the main thread and frees the old one there.
/// The latest pick wins: a set built for a superseded pick is freed unused.
@MainActor
@Observable
final class StationStore {
    let mapHost: MapHost
    let onboarding: OnboardingCoordinator
    /// Downsampled sidecar hero photos of the station on show; emptied on every station or sidecar swap.
    let heroPhotos = HeroPhotoCache()
    /// Pre-rendered haloed map label bitmaps; cleared on backgrounding and OS memory warnings.
    let labelBitmapCache = LabelBitmapCache()

    private(set) var controller: StationController?
    private(set) var catalog: [LabelInfo] = []
    private(set) var buildingLogos: [String: UIImage] = [:]
    private(set) var packages: [PackageEntry] = []
    private(set) var current: PackageEntry?
    private(set) var error: String?
    private(set) var loading = false

    let abiVersion = Int(Knz.abiVersion)
    @ObservationIgnored private var lang: Lang = Lang.parse(Locale.preferredLanguages.first)
    @ObservationIgnored private var reducedMotion = false
    @ObservationIgnored private var themeScheme = "light"
    @ObservationIgnored private var pendingAnchorUrl: String?
    @ObservationIgnored private var loaded: Loaded?
    private let loads = LatestLoad<Loaded>()
    private let guidanceHaptics = GuidanceHaptics()
    private let guidanceSpeaker = GuidanceSpeaker()
    private let sensorCollector = LiveSensorCollector()
    private let tripRecorder = TripRecorder()
    private let fieldTraceRecorder: FieldTraceRecorder
    private let mySpotsStore: MySpotStore
    private let log = Logger(subsystem: "dev.kanizu.nav", category: "store")

    /// One package's native set, before and after it is installed.
    private final class Loaded: Closeable {
        let entry: PackageEntry
        /// The file opened: the bundled fixture, or the immutable content-addressed copy in SideloadStore.
        let url: URL
        let contentHash: String?
        let stationKey: String?
        let package: Knz.Package
        let session: Knz.Session
        let sessionQueue: SessionQueue
        let map: Knz.Map
        let info: PackageInfo
        let pois: [Poi]
        let catalog: [LabelInfo]
        let buildingLogos: [String: UIImage]

        init(entry: PackageEntry, url: URL, contentHash: String?, stationKey: String?, package: Knz.Package, session: Knz.Session, sessionQueue: SessionQueue, map: Knz.Map, info: PackageInfo, pois: [Poi], catalog: [LabelInfo], buildingLogos: [String: UIImage]) {
            self.entry = entry
            self.url = url
            self.contentHash = contentHash
            self.stationKey = stationKey
            self.package = package
            self.session = session
            self.sessionQueue = sessionQueue
            self.map = map
            self.info = info
            self.pois = pois
            self.catalog = catalog
            self.buildingLogos = buildingLogos
        }

        /// Frees a set the host never took. Once installed, the host owns `map`.
        func close() {
            map.close()
            sessionQueue.close()
            package.close()
        }
    }

    init(
        onboardingPrefs: OnboardingPrefsStore = UserDefaultsOnboardingStore(),
        mySpotsStore: MySpotStore = MySpotStore(persistence: FileMySpotPersistence())
    ) {
        let host = MapHost()
        self.mapHost = host
        self.onboarding = OnboardingCoordinator(prefs: onboardingPrefs)
        self.mySpotsStore = mySpotsStore
        self.fieldTraceRecorder = FieldTraceRecorder(telemetryProvider: { [weak host] in
            if let snap = host?.currentThermalSnapshot() {
                return SystemTelemetrySnapshot(
                    thermalTier: snap.tier.rawValue,
                    lowPowerMode: snap.lowPowerMode,
                    availMemMb: FieldTraceRecorder.defaultAvailableMemoryMb()
                )
            }
            return FieldTraceRecorder.defaultSystemTelemetry()
        })
        mapHost.onError = { [weak self] error, failed in
            self?.error = error.localizedDescription
            // The map could not draw the package: verify every byte of it on its next open, if that map is still the one on show.
            if let loaded = self?.loaded, loaded.map === failed { VerifiedPackages.forget(loaded.url) }
        }
        mapHost.onViewportChanged = { [weak self] in self?.controller?.onViewportChanged() }
        mapHost.onPointerDownChanged = { [weak self] down in self?.guidanceHaptics.fingerDown = down }
        mapHost.onAzimuthDelta = { [weak self] dAz in self?.controller?.onGestureAzimuthDelta(Double(dAz)) }
        mapHost.onMemoryTrim = { [weak self] _ in
            self?.heroPhotos.clear()
            self?.labelBitmapCache.clear()
        }
        Task { @MainActor [weak self] in
            guard let self else { return }
            let entries = await Self.listPackages(removingStaleTemporaries: true)
            self.packages = entries
            if let first = entries.first { self.open(first) }
        }
    }

    /// Picks up packages copied into Documents while the app was away.
    /// The user read the load failure; a station still on show carries on.
    func dismissError() {
        error = nil
    }

    func refreshPackages() {
        Task { @MainActor [weak self] in
            let entries = await Self.listPackages()
            self?.packages = entries
        }
    }

    private nonisolated static func listPackages(removingStaleTemporaries: Bool = false) async -> [PackageEntry] {
        await withCheckedContinuation { continuation in
            packageListing.async {
                if removingStaleTemporaries { Packages.removeStaleTemporaries() }
                continuation.resume(returning: Packages.list())
            }
        }
    }

    func setLang(_ next: Lang) {
        lang = next
        controller?.setLang(next)
    }

    /// Handles an incoming `https://` Universal Link or `knznav://`/`stanavi://` anchor URI.
    func handleIncomingAnchorUrl(_ url: String) {
        let trimmed = url.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        if let controller {
            controller.handleIncomingAnchorUrl(trimmed)
        } else {
            pendingAnchorUrl = trimmed
        }
    }

    /// Reduce Motion: the map snaps instead of easing and its chevrons stand still.
    func setReducedMotion(_ reduced: Bool) {
        reducedMotion = reduced
        _ = try? loaded?.map.call("map.set_reduced_motion", KnzJSON.encode(["reduced": reduced]))
        mapHost.requestRender()
    }

    /// Map colour scheme (`"light"` or `"dark"`): updates the 2D plan palette and 3D dark remap.
    func setTheme(_ scheme: String) {
        themeScheme = scheme
        _ = try? loaded?.map.call("map.set_theme", KnzJSON.encode(["scheme": scheme]))
        mapHost.requestRender()
    }

    /// Applies an offline `overlay.json` to the live session and saves it, only when it is for this
    /// station and provably newer than the stored overlay. Returns true once it is saved; false
    /// when it was rejected or, rarely, applied but not saved (it is offered again on next open).
    /// A trip in progress follows what the overlay did to its route, saved or not.
    @discardableResult
    func applyOfflineOverlay(_ overlayJSON: String) -> Bool {
        guard let active = loaded, let store = try? SideloadStore.defaultStore() else { return false }
        let accepted = store.acceptOverlayReporting(stationId: active.info.stationId, overlayJSON: overlayJSON, session: active.sessionQueue)
        guard accepted.outcome != .rejected else { return false }
        mapHost.requestRender()
        // The store has let go of its lock; the report is about the session it went to only.
        if loaded === active, let report = accepted.report {
            controller?.applyOverlayReport(report)
        }
        return accepted.outcome == .saved
    }

    func open(_ entry: PackageEntry) {
        loading = true
        let reduced = reducedMotion
        let scheme = themeScheme
        loads.start(
            build: { try Self.build(entry, reducedMotion: reduced, themeScheme: scheme) },
            install: { [weak self] next in self?.install(next) },
            failed: { [weak self] error in
                guard let self else { return }
                self.log.error("cannot open \(entry.title, privacy: .public): \(error.localizedDescription, privacy: .public)")
                self.loading = false
                self.error = error.localizedDescription
            }
        )
    }

    private func install(_ next: Loaded) {
        self.controller?.shutdownSensors()
        guidanceSpeaker.cancel()
        let old = loaded
        loaded = next
        // The old map is detached and freed by the host before anything else of the old set goes.
        mapHost.setMap(next.map)
        old?.sessionQueue.close()
        old?.package.close()
        // Deferred GC: only delete unreferenced bundle files AFTER the previous map/session/package is closed.
        let gcOldKey = old?.stationKey
        let gcNextKey = next.stationKey
        let gcNextHash = next.contentHash
        if gcOldKey != nil || gcNextKey != nil {
            packageListing.async {
                guard let store = try? SideloadStore.defaultStore() else { return }
                if let oldKey = gcOldKey {
                    let inUse: Set<String> = (oldKey == gcNextKey) ? (gcNextHash.map { [$0] } ?? []) : []
                    store.gc(stationKey: oldKey, inUseHashes: inUse)
                }
                if let nextKey = gcNextKey, nextKey != gcOldKey {
                    store.gc(stationKey: nextKey, inUseHashes: gcNextHash.map { [$0] } ?? [])
                }
            }
        }
        let sessionQueue = next.sessionQueue
        let controller = StationController(
            session: sessionQueue,
            requestRender: { [weak host = self.mapHost] in host?.requestRender() },
            onSpeak: { [weak speaker = self.guidanceSpeaker] text, lang in
                MainActor.assumeIsolated { speaker?.speak(text, lang: lang) }
            },
            onCancelSpeech: { [weak speaker = self.guidanceSpeaker] in
                MainActor.assumeIsolated { speaker?.cancel() }
            },
            onHaptic: { [weak haptics = self.guidanceHaptics] kind in
                MainActor.assumeIsolated { haptics?.pulse(kind) }
            },
            isHeadphonesConnected: {
                GuidanceSpeaker.isHeadphonesConnected()
            },
            isScreenReaderActive: { [weak speaker = self.guidanceSpeaker] in
                MainActor.assumeIsolated { speaker?.isVoiceOverRunning ?? false }
            },
            onAnnounce: { [weak speaker = self.guidanceSpeaker] text, lang, priority in
                MainActor.assumeIsolated { speaker?.announce(text, lang: lang, priority: priority) }
            },
            sessionQueue: sessionQueue,
            sensorCollector: sensorCollector,
            tripRecorder: tripRecorder,
            fieldTraceRecorder: fieldTraceRecorder,
            mySpotsStore: mySpotsStore
        )
        controller.map = next.map
        controller.load(info: next.info, pois: next.pois, lang: lang)
        heroPhotos.clear()
        if let sidecar = Sidecars.find(next.entry.title, in: Sidecars.searchDirs()) {
            controller.loadSidecar(path: sidecar.path, announce: false)
        }
        catalog = next.catalog
        buildingLogos = next.buildingLogos
        current = next.entry
        error = nil
        loading = false
        self.controller = controller
        if let pending = pendingAnchorUrl {
            pendingAnchorUrl = nil
            controller.handleIncomingAnchorUrl(pending)
        }
    }

    // MARK: Place content (sidecar)

    /// The hero photo of `poiId` from the sidecar: from the cache, else read from the session and
    /// decoded to a thumbnail off the main thread. Nil for a place without one.
    func heroPhoto(for poiId: String) async -> CGImage? {
        guard let controller else { return nil }
        let content = controller.state.placeContent
        guard StoreSections.of(content[poiId]).hero else { return nil }
        let key = content.heroKey(poiId)
        if let hit = heroPhotos.get(key) { return hit.image }
        let image: CGImage? = await withCheckedContinuation { continuation in
            heroDecoding.async {
                let data = controller.contentImage(poiId, of: content)
                continuation.resume(returning: data.flatMap { HeroPhotoDecoding.decode($0) })
            }
        }
        // A photo of a sidecar or station that is gone by now is not cached.
        guard let image, self.controller === controller, controller.state.placeContent.token == content.token else { return nil }
        heroPhotos.put(key, HeroPhotoCache.Photo(image: image))
        return image
    }

    /// Imports the sidecar the document picker returned for the station on show: copied into
    /// Application Support, loaded, and kept as that station's sidecar only once the core took it.
    func importSidecar(_ url: URL) {
        guard let controller, let entry = current else { return }
        Task { @MainActor [weak self] in
            let copy = await Self.copySidecar(url)
            guard let self, self.controller === controller else {
                if let copy { try? FileManager.default.removeItem(at: copy) }
                return
            }
            guard let copy else {
                controller.loadSidecarFailed()
                return
            }
            guard controller.loadSidecar(path: copy.path) else {
                try? FileManager.default.removeItem(at: copy)
                return
            }
            self.heroPhotos.clear()
            // The core keeps the file open: renaming it into place leaves that handle valid.
            if let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first {
                let target = Sidecars.imported(support, entry.title)
                if rename(copy.path, target.path) != 0 { try? FileManager.default.removeItem(at: copy) }
            }
        }
    }

    /// Removes the imported sidecar of the station on show and drops the loaded one.
    func clearSidecar() {
        guard let controller, let entry = current else { return }
        heroPhotos.clear()
        controller.clearSidecar()
        if let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first {
            try? FileManager.default.removeItem(at: Sidecars.imported(support, entry.title))
        }
    }

    /// A private, protected copy of a picked file in `Application Support/sidecars`, refused past `Sidecars.maxBytes`.
    private nonisolated static func copySidecar(_ source: URL) async -> URL? {
        await withCheckedContinuation { continuation in
            packageListing.async {
                let scoped = source.startAccessingSecurityScopedResource()
                defer { if scoped { source.stopAccessingSecurityScopedResource() } }
                let fileManager = FileManager.default
                guard let size = ((try? fileManager.attributesOfItem(atPath: source.path))?[.size] as? NSNumber)?.int64Value,
                      size > 0, size <= Sidecars.maxBytes,
                      let support = try? fileManager.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true) else {
                    continuation.resume(returning: nil)
                    return
                }
                let dir = support.appendingPathComponent(Sidecars.dirName, isDirectory: true)
                // Named like the installs' temporaries, so a copy a kill interrupted is swept at launch.
                let tmp = dir.appendingPathComponent(".sidecar.\(UUID().uuidString).tmp")
                do {
                    try fileManager.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.protectionKey: Packages.protection])
                    try fileManager.copyItem(at: source, to: tmp)
                    try fileManager.setAttributes([.protectionKey: Packages.protection], ofItemAtPath: tmp.path)
                    continuation.resume(returning: tmp)
                } catch {
                    try? fileManager.removeItem(at: tmp)
                    continuation.resume(returning: nil)
                }
            }
        }
    }

    private nonisolated static func build(_ entry: PackageEntry, reducedMotion: Bool, themeScheme: String) throws -> Loaded {
        let store = try? SideloadStore.defaultStore()
        if entry.bundled || store == nil {
            let url = try entry.bundled ? entry.url : Packages.openableCopy(of: entry.url)
            return try openVerified(entry: entry, url: url, contentHash: nil, stationKey: nil, store: store, reducedMotion: reducedMotion, themeScheme: themeScheme)
        }
        let sideload = store!
        let key = entry.url.lastPathComponent
        do {
            _ = try sideload.install(stationKey: key, source: entry.url)
        } catch {
            // If an earlier healthy bundle is already installed, keep it and let openWithRollback open it.
            if sideload.readPointer(for: key) == nil { throw error }
        }
        let opened = try sideload.openWithRollback(stationKey: key) { url in
            let hash = url.deletingPathExtension().lastPathComponent
            return try openVerified(entry: entry, url: url, contentHash: hash, stationKey: key, store: sideload, reducedMotion: reducedMotion, themeScheme: themeScheme)
        }
        return opened.value
    }

    private nonisolated static func openVerified(
        entry: PackageEntry,
        url: URL,
        contentHash: String?,
        stationKey: String?,
        store: SideloadStore?,
        reducedMotion: Bool,
        themeScheme: String
    ) throws -> Loaded {
        // Every byte the first time a file is opened, the index on later opens of the same file;
        // the file is remembered only once its map was built too.
        return try VerifiedPackages.open(url, { try Knz.Package(path: url.path, verify: $0) }, then: { (package: Knz.Package) throws -> Loaded in
            var session: Knz.Session?
            var map: Knz.Map?
            do {
                let s = try Knz.Session(package)
                session = s
                // Overlap wgpu::Instance initialization off the main thread with package setup.
                _ = try? s.call("session.prewarm_gpu", "")
                let m = try Knz.Map(package: package, session: s)
                map = m
                let info = try KnzJSON.decode(PackageInfo.self, package.describe("info"))
                // Restore the last accepted offline overlay.json, then offer any newer sideloaded one.
                store?.openOverlay(stationId: info.stationId, entryTitle: entry.title, searchDirs: Sidecars.searchDirs(), session: s)
                let pois = try KnzJSON.decode([Poi].self, package.describe("pois"))
                let catalogReply = try KnzJSON.decode(LabelCatalog.self, m.call("map.labels_catalog", ""))
                let catalog = catalogReply.labels
                let buildingLogos = BuildingLogoCache().loadAll(generation: catalogReply.packageGeneration, catalog: catalog) { labelId in
                    try? m.call("map.label_logo", KnzJSON.encode(["label_id": labelId]))
                }
                if reducedMotion { _ = try m.call("map.set_reduced_motion", #"{"reduced":true}"#) }
                if themeScheme != "light" { _ = try m.call("map.set_theme", KnzJSON.encode(["scheme": themeScheme])) }
                let sessionQueue = SessionQueue(session: s)
                return Loaded(entry: entry, url: url, contentHash: contentHash, stationKey: stationKey, package: package, session: s, sessionQueue: sessionQueue, map: m, info: info, pois: pois, catalog: catalog, buildingLogos: buildingLogos)
            } catch {
                map?.close()
                session?.close()
                package.close()
                throw error
            }
        })
    }
}

/// One package listing at a time: each may reinstall the bundled fixtures.
private let packageListing = DispatchQueue(label: "dev.kanizu.nav.packages", qos: .userInitiated)

/// Sidecar hero photos decode here, one at a time, off the main thread.
private let heroDecoding = DispatchQueue(label: "dev.kanizu.nav.hero-photos", qos: .userInitiated)
