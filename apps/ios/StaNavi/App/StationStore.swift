import Foundation
import Observation
import os

/// Owns the native handles of the station on show — package, session, map —
/// and the `MapHost` that draws it. A package switch builds the new set off
/// the main thread (opening verifies the package, and the map decodes the
/// meshes), then swaps it in on the main thread and frees the old one there.
/// The latest pick wins: a set built for a superseded pick is freed unused.
@MainActor
@Observable
final class StationStore {
    let mapHost = MapHost()
    let onboarding: OnboardingCoordinator

    private(set) var controller: StationController?
    private(set) var catalog: [LabelInfo] = []
    private(set) var packages: [PackageEntry] = []
    private(set) var current: PackageEntry?
    private(set) var error: String?
    private(set) var loading = false

    let abiVersion = Int(Knz.abiVersion)
    @ObservationIgnored private var lang: Lang = Lang.parse(Locale.preferredLanguages.first)
    @ObservationIgnored private var reducedMotion = false
    @ObservationIgnored private var themeScheme = "light"
    @ObservationIgnored private var loaded: Loaded?
    private let loads = LatestLoad<Loaded>()
    private let guidanceHaptics = GuidanceHaptics()
    private let guidanceSpeaker = GuidanceSpeaker()
    private let sensorCollector = LiveSensorCollector()
    private let tripRecorder = TripRecorder()
    private let mySpotsStore: MySpotStore
    private let log = Logger(subsystem: "dev.kanizu.nav", category: "store")

    /// One package's native set, before and after it is installed.
    private final class Loaded: Closeable {
        let entry: PackageEntry
        /// The file opened: the bundled fixture, or the private copy of a package in Documents.
        let url: URL
        let package: Knz.Package
        let session: Knz.Session
        let sessionQueue: SessionQueue
        let map: Knz.Map
        let info: PackageInfo
        let pois: [Poi]
        let catalog: [LabelInfo]

        init(entry: PackageEntry, url: URL, package: Knz.Package, session: Knz.Session, sessionQueue: SessionQueue, map: Knz.Map, info: PackageInfo, pois: [Poi], catalog: [LabelInfo]) {
            self.entry = entry
            self.url = url
            self.package = package
            self.session = session
            self.sessionQueue = sessionQueue
            self.map = map
            self.info = info
            self.pois = pois
            self.catalog = catalog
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
        self.onboarding = OnboardingCoordinator(prefs: onboardingPrefs)
        self.mySpotsStore = mySpotsStore
        mapHost.onError = { [weak self] error, failed in
            self?.error = error.localizedDescription
            // The map could not draw the package: verify every byte of it on its next open, if that map is still the one on show.
            if let loaded = self?.loaded, loaded.map === failed { VerifiedPackages.forget(loaded.url) }
        }
        mapHost.onViewportChanged = { [weak self] in self?.controller?.onViewportChanged() }
        mapHost.onPointerDownChanged = { [weak self] down in self?.guidanceHaptics.fingerDown = down }
        mapHost.onAzimuthDelta = { [weak self] dAz in self?.controller?.onGestureAzimuthDelta(Double(dAz)) }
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
            sessionQueue: sessionQueue,
            sensorCollector: sensorCollector,
            tripRecorder: tripRecorder,
            mySpotsStore: mySpotsStore
        )
        controller.map = next.map
        controller.load(info: next.info, pois: next.pois, lang: lang)
        catalog = next.catalog
        current = next.entry
        error = nil
        loading = false
        self.controller = controller
    }

    private nonisolated static func build(_ entry: PackageEntry, reducedMotion: Bool, themeScheme: String) throws -> Loaded {
        // Documents is shared with Finder and Files: open a private copy that nothing else writes to.
        let url = try entry.bundled ? entry.url : Packages.openableCopy(of: entry.url)
        // Every byte the first time a file is opened, the index on later opens of the same file;
        // the file is remembered only once its map was built too.
        return try VerifiedPackages.open(url, { try Knz.Package(path: url.path, verify: $0) }, then: { (package: Knz.Package) throws -> Loaded in
            var session: Knz.Session?
            var map: Knz.Map?
            do {
                let s = try Knz.Session(package)
                session = s
                let m = try Knz.Map(package: package, session: s)
                map = m
                let info = try KnzJSON.decode(PackageInfo.self, package.describe("info"))
                let pois = try KnzJSON.decode([Poi].self, package.describe("pois"))
                let catalog = try KnzJSON.decode(LabelCatalog.self, m.call("map.labels_catalog", "")).labels
                if reducedMotion { _ = try m.call("map.set_reduced_motion", #"{"reduced":true}"#) }
                if themeScheme != "light" { _ = try m.call("map.set_theme", KnzJSON.encode(["scheme": themeScheme])) }
                let sessionQueue = SessionQueue(session: s)
                return Loaded(entry: entry, url: url, package: package, session: s, sessionQueue: sessionQueue, map: m, info: info, pois: pois, catalog: catalog)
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
