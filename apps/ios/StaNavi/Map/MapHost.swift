import Observation
import QuartzCore
import UIKit
import os

/// What the overlay and the chrome read from the frame loop. Each property is
/// written only when it changes, so SwiftUI redraws no more than it must.
@MainActor
@Observable
final class FrameStore {
    /// The latest frame's labels and position, for the overlay.
    private(set) var frame: MapFrame?
    private(set) var activeFloor = 0
    private(set) var is3D = false
    private(set) var pipReady = false
    private(set) var pipActive = false
    /// Bottom inset covered by the persistent sheet, in points, for floating bottom-edge overlays.
    private(set) var bottomInsetPt: CGFloat = 0
    /// For the UI test (launch argument `-KNZDiagnostics YES`): what the surface has done so far.
    private(set) var diagnostics = "no frame yet"

    @ObservationIgnored private(set) var presented = 0
    @ObservationIgnored private(set) var skipped = 0
    @ObservationIgnored private(set) var lost = 0
    @ObservationIgnored var attachError: String?
    @ObservationIgnored private var lastDiagnostics: CFTimeInterval = 0

    func publish(_ next: MapFrame, at time: CFTimeInterval) {
        switch next.surfaceStatus {
        case .presented: presented += 1
        case .skipped: skipped += 1
        case .lost: lost += 1
        }
        if next != frame { frame = next }
        if next.activeFloor != activeFloor { activeFloor = next.activeFloor }
        if next.is3D != is3D { is3D = next.is3D }
        if next.pipReady != pipReady { pipReady = next.pipReady }
        if next.pipActive != pipActive { pipActive = next.pipActive }
        // The frame the map comes to rest on is reported too: the UI test reads where things settled.
        if time - lastDiagnostics > 0.5 || presented == 1 || next.pacing == .idle { refreshDiagnostics(time) }
    }

    func reset() {
        if frame != nil { frame = nil }
        if pipReady { pipReady = false }
        if pipActive { pipActive = false }
    }

    func setBottomInset(_ pt: CGFloat) {
        let clamped = max(0, pt)
        if abs(clamped - bottomInsetPt) > 0.5 {
            bottomInsetPt = clamped
        }
    }

    func refreshDiagnostics(_ time: CFTimeInterval = CACurrentMediaTime()) {
        lastDiagnostics = time
        let attach = attachError.map { "error \($0)" } ?? "ok"
        let dot = frame?.position.map { " dot=\(Int($0.x.rounded())),\(Int($0.y.rounded()))" } ?? ""
        let text = "presented=\(presented) skipped=\(skipped) lost=\(lost) labels=\(frame?.labels.count ?? 0) position=\(frame?.position != nil)\(dot) attach=\(attach)"
        if text != diagnostics { diagnostics = text }
    }
}

/// Binds a `Knz.Map` to a `CAMetalLayer` and drives its frames.
///
/// Everything happens on the main thread: attach when the view has a window
/// and a size, detach when it leaves the window (synchronous: the GPU is idle
/// before `didMoveToWindow` returns), suspend on willResignActive, and a
/// `CADisplayLink` that calls `knz_map_render_frame`, paced by what the frame
/// reports: every refresh while something animates, 30 fps while route
/// chevrons flow, paused when idle until `requestRender`. The same callback
/// moves the demo walk on (`frameClock`) just before it draws, so the
/// traveller and the camera following it step together, once a frame.
@MainActor
final class MapHost {
    let frames = FrameStore()
    /// The map cannot draw: an attach failed, or the meshes the library builds after one could not be.
    /// With the map that failed.
    var onError: (Error, Knz.Map) -> Void = { _, _ in }
    /// The map's size, the room the chrome and the sheet leave, or the controls over it changed after the first attach.
    var onViewportChanged: () -> Void = {}
    /// Whether any finger is currently touching the map surface (including stationary holds).
    var onPointerDownChanged: (Bool) -> Void = { _ in }
    /// Incremental azimuth delta (radians) from two-finger twist gestures.
    var onAzimuthDelta: (CGFloat) -> Void = { _ in }
    /// Called on the main actor after `map.trim_memory` (`"background"` or `"critical"`) so host caches can shed memory too.
    var onMemoryTrim: (String) -> Void = { _ in }
    /// The demo walk's clock: while set, called on every display-link frame before it is drawn, with
    /// the walk time to move on by (see `WalkPacer`), and the display link keeps running.
    var frameClock: ((Double) -> Void)? {
        didSet {
            walkPacer = WalkPacer()
            if frameClock != nil { requestRender() }
        }
    }

    private(set) var map: Knz.Map?
    private weak var view: MetalMapView?
    private var displayLink: CADisplayLink?
    private var pacing: MapFrame.Pacing?
    private var lastTimestamp: CFTimeInterval = 0
    private var attached = false
    private var suspended = false
    /// A map shows the whole station the first time it is attached.
    private weak var framed: Knz.Map?
    /// Window y of the chrome's bottom edge and of the sheet's top edge.
    private var chromeBottom: CGFloat = 0
    private var sheetTop: CGFloat = .greatestFiniteMagnitude
    /// The controls floating over the map (the floor rail, the 2D/3D and re-centre buttons), by name, in window
    /// coordinates. They go to the map as obstacles, not padding: each covers part of an edge, not the whole of it.
    private var obstacles: [String: CGRect] = [:]
    /// The `map.set_obstacles` payload the map has, or nil before it has any.
    private var sentObstacles: String?
    /// The `map.set_pip` payload the map has, or nil before it has any.
    private var sentPip: String?
    /// Last `map.set_pip` reply JSON for deduplicated calls.
    private var lastPipReply: String?
    /// The sheet's top edge goes to the map once the sheet rests (see `SheetSettle`).
    private var sheetSettle = SheetSettle()
    private var sheetSettleWork: DispatchWorkItem?
    private var viewport: Knz.Viewport?
    /// The viewport last offered to the map, taken or refused: a new size is measured against it.
    private var offered: Knz.Viewport?
    /// A viewport the map refused (its swapchain could not be set up) is logged once until one is taken:
    /// the retry runs on every layout, and a sheet lays out every frame it moves.
    private var viewportErrorLogged = false
    private let labels = Knz.LabelBuffer(capacity: MapHost.maxLabels)
    private var walkPacer = WalkPacer()
    private var labelFader = LabelFader()
    private let log = Logger(subsystem: "dev.kanizu.nav", category: "map")
    private let observers = ObserverBag()
    private let thermalCooldownTimer = CooldownTimerBox()
    private var thermalGovernor: ThermalGovernor
    private let thermalSnapshot: ThermalSnapshotBox
    private(set) var thermalTier: ThermalTier
    private var sentThermalTier: ThermalTier?

    /// Room for every label a busy view shows; the library keeps the most important first.
    static let maxLabels = 96
    /// The most of the view's height the sheet may pad off; a taller sheet hides the rest of the map anyway.
    static let maxBottom: CGFloat = 0.7
    /// The least of the view's height left to frame into after padding.
    static let minFramed: CGFloat = 0.25

    init() {
        let info = ProcessInfo.processInfo
        let initialGovernor = ThermalGovernor(
            initialState: ThermalTier(processInfoState: info.thermalState),
            isLowPowerModeEnabled: info.isLowPowerModeEnabled
        )
        self.thermalGovernor = initialGovernor
        self.thermalTier = initialGovernor.effectiveTier
        self.thermalSnapshot = ThermalSnapshotBox(
            tier: initialGovernor.effectiveTier,
            lowPowerMode: initialGovernor.isLowPowerModeEnabled
        )

        let center = NotificationCenter.default
        // Synchronous quiescing (`queue: nil`) on the posting main thread: displayLink pauses and
        // GPU work drains BEFORE these notifications return and iOS revokes Metal access.
        let handleLifecycle: @Sendable (Bool) -> Void = { [weak self] suspend in
            if Thread.isMainThread {
                MainActor.assumeIsolated {
                    guard let self else { return }
                    self.setSuspended(suspend)
                }
            } else {
                DispatchQueue.main.sync {
                    MainActor.assumeIsolated {
                        guard let self else { return }
                        self.setSuspended(suspend)
                    }
                }
            }
        }
        let handleMemoryTrim: @Sendable (String, Bool) -> Void = { [weak self] level, alsoSuspend in
            let apply: @Sendable () -> Void = { [weak self] in
                MainActor.assumeIsolated {
                    guard let self else { return }
                    if alsoSuspend {
                        self.setSuspended(true)
                    }
                    self.trimMemory(level)
                    self.onMemoryTrim(level)
                }
            }
            if Thread.isMainThread {
                apply()
            } else if alsoSuspend {
                DispatchQueue.main.sync(execute: apply)
            } else {
                DispatchQueue.main.async(execute: apply)
            }
        }
        observers.add(center.addObserver(forName: UIApplication.willResignActiveNotification, object: nil, queue: nil) { _ in
            handleLifecycle(true)
        })
        // Idempotent quiesce backstop + offscreen GPU target release on background entry.
        observers.add(center.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: nil) { _ in
            handleMemoryTrim("background", true)
        })
        // Critical OS memory pressure: release offscreen targets and evict non-active 3D floors.
        observers.add(center.addObserver(forName: UIApplication.didReceiveMemoryWarningNotification, object: nil, queue: nil) { _ in
            handleMemoryTrim("critical", false)
        })
        observers.add(center.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: nil) { _ in
            handleLifecycle(false)
        })
        // Closed-loop thermal governor: OS thermal state + Low Power Mode floor + 60 s hysteresis.
        let handleThermalInput: @Sendable () -> Void = { [weak self] in
            let apply: @Sendable () -> Void = { [weak self] in
                MainActor.assumeIsolated {
                    self?.refreshThermalGovernor()
                }
            }
            if Thread.isMainThread {
                apply()
            } else {
                DispatchQueue.main.async(execute: apply)
            }
        }
        observers.add(center.addObserver(forName: ProcessInfo.thermalStateDidChangeNotification, object: nil, queue: nil) { _ in
            handleThermalInput()
        })
        observers.add(center.addObserver(forName: Notification.Name.NSProcessInfoPowerStateDidChange, object: nil, queue: nil) { _ in
            handleThermalInput()
        })
    }

    /// Lock-free read of the governed thermal tier and Low Power Mode state for field traces.
    nonisolated func currentThermalSnapshot() -> (tier: ThermalTier, lowPowerMode: Bool) {
        thermalSnapshot.read()
    }

    /// Capped backing-store render scale for `displayScale` (`<= 2.0x` Gem #8 + thermal ladder).
    func cappedRenderScale(for displayScale: CGFloat) -> CGFloat {
        thermalTier.cappedScale(for: displayScale)
    }

    private func refreshThermalGovernor(now: TimeInterval = CACurrentMediaTime()) {
        let info = ProcessInfo.processInfo
        let next = thermalGovernor.update(
            thermalStateTier: ThermalTier(processInfoState: info.thermalState),
            isLowPowerModeEnabled: info.isLowPowerModeEnabled,
            now: now
        )
        applyGovernedThermalTier(next, now: now)
    }

    private func applyGovernedThermalTier(_ next: ThermalTier, now: TimeInterval) {
        thermalSnapshot.update(tier: next, lowPowerMode: thermalGovernor.isLowPowerModeEnabled)
        if !suspended, let remaining = thermalGovernor.remainingCooldown(now: now) {
            thermalCooldownTimer.schedule(after: remaining + 0.05) { [weak self] in
                MainActor.assumeIsolated {
                    guard let self, !self.suspended else { return }
                    let tickNow = CACurrentMediaTime()
                    let cooled = self.thermalGovernor.tick(now: tickNow)
                    self.applyGovernedThermalTier(cooled, now: tickNow)
                }
            }
        } else {
            thermalCooldownTimer.cancel()
        }
        if next != thermalTier {
            setThermalTier(next)
        }
    }

    /// Applies the 4-tier OS thermal ladder (`Nominal`..`Critical`), updating Rust `map.set_thermal_tier`,
    /// capped backing-store scale, and display-link frame rate range without toggling MSAA.
    func setThermalTier(_ next: ThermalTier) {
        let changed = next != thermalTier
        thermalTier = next
        thermalSnapshot.update(tier: next, lowPowerMode: thermalGovernor.isLowPowerModeEnabled)
        sendThermalTier()
        if changed && !suspended {
            if let view, view.window != nil {
                view.applyRenderScale(cappedRenderScale(for: view.traitCollection.displayScale))
            }
            updateViewport()
            if let link = displayLink, let currentPacing = pacing, !link.isPaused {
                link.preferredFrameRateRange = thermalTier.frameRateRange(for: currentPacing)
            }
            requestRender()
        }
    }

    private func sendThermalTier() {
        guard let map, sentThermalTier != thermalTier else { return }
        do {
            _ = try map.call("map.set_thermal_tier", "{\"tier\":\(thermalTier.rawValue)}")
            sentThermalTier = thermalTier
            requestRender()
        } catch {
            log.error("set_thermal_tier: \(error.localizedDescription, privacy: .public)")
        }
    }

    /// Replaces the map (on a package switch); the old one is detached and freed here.
    func setMap(_ next: Knz.Map?) {
        let old = map
        map = next
        attached = false
        // knz_map_free detaches first and waits for the GPU: the layer is free for the new map after this.
        old?.close()
        sentObstacles = nil
        sentPip = nil
        lastPipReply = nil
        sentThermalTier = nil
        if suspended { next?.setSuspended(true) }
        sendThermalTier()
        frames.reset()
        labelFader.reset()
        attachIfReady()
        requestRender()
    }

    /// Wakes the frame loop after anything that may change the picture.
    func requestRender() {
        guard !suspended, map != nil, view?.window != nil else { return }
        let link = displayLink ?? makeDisplayLink()
        if link.isPaused {
            lastTimestamp = 0
            link.isPaused = false
        }
    }

    func gesture(cx: CGFloat, cy: CGFloat, panDx: CGFloat, panDy: CGFloat, zoom: CGFloat, dAzimuth: CGFloat, dTilt: CGFloat) {
        map?.gesture(cx: Float(cx), cy: Float(cy), panDx: Float(panDx), panDy: Float(panDy), zoom: Float(zoom), dAzimuth: Float(dAzimuth), dTilt: Float(dTilt))
        if dAzimuth.isFinite && dAzimuth != 0 { onAzimuthDelta(dAzimuth) }
        requestRender()
    }

    func setPointerDown(_ down: Bool) {
        onPointerDownChanged(down)
    }

    /// Finalises a tilt gesture, snapping pitch < 8° cleanly back to exact 2D ortho.
    func endTiltGesture() {
        _ = try? map?.call("map.gesture_end", "")
        requestRender()
    }

    /// Where the floating chrome ends and the sheet begins, in window coordinates; framing fits what is
    /// between. The chrome counts at once; the sheet once it rests at a detent.
    func setInsets(chromeBottom: CGFloat? = nil, sheetTop: CGFloat? = nil) {
        if let chromeBottom { self.chromeBottom = chromeBottom }
        if let sheetTop {
            let now = CACurrentMediaTime()
            let scale = Double(view?.traitCollection.displayScale ?? 1)
            if let settled = sheetSettle.offer(Double(sheetTop), scale: scale, now: now) {
                self.sheetTop = CGFloat(settled)
            } else if let deadline = sheetSettle.deadline {
                scheduleSheetSettle(after: deadline - now)
            }
        }
        updateViewport()
    }

    /// One control floating over the map, in window coordinates, or nil once it is gone. Labels are not drawn
    /// under it, and framing keeps clear of it when it stands at an edge of the map's free area.
    func setObstacle(_ name: String, _ frame: CGRect?) {
        guard obstacles[name] != frame else { return }
        obstacles[name] = frame
        updateObstacles()
    }

    /// The obstacles as `map.set_obstacles` takes them: in the map view's points, with every edge on a whole
    /// pixel, so a spring settling by fractions of one changes nothing.
    private func obstaclesPayload() -> String? {
        guard let view, view.window != nil else { return nil }
        let origin = view.convert(view.bounds, to: nil).origin
        let scale = max(view.traitCollection.displayScale, 1)
        let pixel = { (value: CGFloat) in (value * scale).rounded() / scale }
        let rects = obstacles.keys.sorted().compactMap { obstacles[$0] }.filter { !$0.isEmpty && $0.minX.isFinite && $0.minY.isFinite }.prefix(8).map { frame in
            let (x0, y0) = (pixel(frame.minX - origin.x), pixel(frame.minY - origin.y))
            let (x1, y1) = (pixel(frame.maxX - origin.x), pixel(frame.maxY - origin.y))
            return "{\"x\":\(Double(x0)),\"y\":\(Double(y0)),\"w\":\(Double(x1 - x0)),\"h\":\(Double(y1 - y0))}"
        }
        return "{\"rects\":[\(rects.joined(separator: ","))]}"
    }

    private func updateObstacles() {
        guard let map, let payload = obstaclesPayload(), payload != sentObstacles else { return }
        do {
            _ = try map.call("map.set_obstacles", payload)
            sentObstacles = payload
            requestRender()
            if attached { onViewportChanged() }
        } catch {
            log.error("set_obstacles: \(error.localizedDescription, privacy: .public)")
        }
    }

    /// Configures or disables the GPU live cutaway PiP (`map.set_pip`), converting `windowRect`
    /// from window coordinates into map-view logical points.
    @discardableResult
    func setPip(
        windowRect: CGRect?,
        cornerRadiusPt: CGFloat = 14,
        expanded: Bool = false,
        transitionIndex: Int? = nil
    ) -> String? {
        guard let map else { return nil }
        let payload: String
        if let frame = windowRect,
           let view,
           view.window != nil,
           !frame.isEmpty,
           frame.minX.isFinite,
           frame.minY.isFinite {
            let origin = view.convert(view.bounds, to: nil).origin
            let scale = max(view.traitCollection.displayScale, 1)
            let snap = { (value: CGFloat) in (value * scale).rounded() / scale }
            let x0 = Double(snap(frame.minX - origin.x))
            let y0 = Double(snap(frame.minY - origin.y))
            let x1 = Double(snap(frame.maxX - origin.x))
            let y1 = Double(snap(frame.maxY - origin.y))
            let radius = Double((cornerRadiusPt * 10).rounded() / 10)
            let tr = transitionIndex.map { ",\"transition_index\":\($0)" } ?? ""
            payload = "{\"enabled\":true,\"rect_pt\":[\(x0),\(y0),\(x1),\(y1)],\"corner_radius_pt\":\(radius),\"expanded\":\(expanded ? "true" : "false")\(tr)}"
        } else {
            payload = "{\"enabled\":false}"
        }
        if payload == sentPip {
            return lastPipReply
        }
        do {
            let reply = try map.call("map.set_pip", payload)
            sentPip = payload
            lastPipReply = reply
            requestRender()
            return reply
        } catch {
            log.error("set_pip: \(error.localizedDescription, privacy: .public)")
            return nil
        }
    }

    private func scheduleSheetSettle(after delay: TimeInterval) {
        sheetSettleWork?.cancel()
        let work = DispatchWorkItem { [weak self] in
            MainActor.assumeIsolated { self?.settleSheet(force: false) }
        }
        sheetSettleWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + max(0, delay), execute: work)
    }

    /// Passes the sheet's resting edge on to the map, if it is due (or at once with `force`).
    private func settleSheet(force: Bool) {
        let now = CACurrentMediaTime()
        guard let settled = sheetSettle.take(now: now, force: force) else {
            // Woken a little early, or nothing waits: try again when it is due.
            if !force, let deadline = sheetSettle.deadline { scheduleSheetSettle(after: deadline - now) }
            return
        }
        sheetSettleWork?.cancel()
        sheetSettleWork = nil
        sheetTop = CGFloat(settled)
        updateViewport()
    }

    /// Releases offscreen GPU targets (`"background"`) or also evicts non-active 3D floor meshes
    /// (`"critical"`) via `map.trim_memory`. Best-effort; safe when no map is attached.
    func trimMemory(_ level: String) {
        guard let map, !map.isClosed else { return }
        _ = try? map.call("map.trim_memory", "{\"level\":\"\(level)\"}")
    }

    private func setSuspended(_ suspend: Bool) {
        if suspend {
            // Pause the display link BEFORE suspending Rust/Metal so no callback races
            // background quiescing; idempotent across willResignActive + didEnterBackground.
            displayLink?.isPaused = true
            thermalCooldownTimer.cancel()
            lastTimestamp = 0
            pacing = nil
            guard !suspended else { return }
            suspended = true
            map?.setSuspended(true)
        } else {
            guard suspended else { return }
            suspended = false
            refreshThermalGovernor()
            map?.setSuspended(false)
            if attached {
                updateViewport()
            } else {
                attachIfReady()
            }
            requestRender()
        }
    }

    // MARK: The view's lifecycle

    func viewDidMoveToWindow(_ view: MetalMapView) {
        if view.window == nil {
            // Another view may have taken the map over (SwiftUI can build the new one before dropping the old).
            guard self.view == nil || self.view === view else { return }
            // Before returning: the layer may go with the view.
            map?.detach()
            attached = false
            displayLink?.invalidate()
            displayLink = nil
        } else {
            // A new view taking over while the old one is still in the window: let go of the old layer first,
            // or the map keeps drawing into a layer nobody sees.
            if attached, let old = self.view, old !== view {
                map?.detach()
                attached = false
            }
            self.view = view
            attachIfReady()
            requestRender()
        }
    }

    func viewDidLayout(_ view: MetalMapView) {
        self.view = view
        // A new size (a rotation) is framed with the sheet where it is now, not where it last rested. Measured
        // against the viewport last offered, so a size the map keeps refusing does not skip the sheet's wait on
        // every layout.
        if let offered = offered ?? viewport, let next = currentViewport(), (next.widthPx, next.heightPx) != (offered.widthPx, offered.heightPx) {
            settleSheet(force: true)
        }
        if attached {
            updateViewport()
        } else {
            attachIfReady()
        }
        updateObstacles()
        requestRender()
    }

    private func currentViewport() -> Knz.Viewport? {
        guard let view, view.window != nil else { return nil }
        // Gem #8 + thermal ladder: cap native backing-store scale at <= 2.0x on 3x phones
        // while keeping logical points, touch picking, and label anchors 100% consistent.
        let scale = cappedRenderScale(for: view.traitCollection.displayScale)
        view.applyRenderScale(scale)
        let size = view.bounds.size
        guard size.width >= 1, size.height >= 1 else { return nil }
        let frame = view.convert(view.bounds, to: nil)
        // The sheet's real height (a route preview covers about half the view and more), but at most
        // `maxBottom` of the view, and never so much with the chrome that no map is left to frame into.
        let bottom = min(max(0, frame.maxY - sheetTop), size.height * MapHost.maxBottom)
        frames.setBottomInset(bottom)
        let top = min(max(0, chromeBottom - frame.minY), size.height / 2, size.height * (1 - MapHost.minFramed) - bottom)
        // The floor rail and the buttons under it are obstacles (`setObstacle`), not a strip down the right edge.
        return Knz.Viewport(
            widthPx: UInt32((size.width * scale).rounded()),
            heightPx: UInt32((size.height * scale).rounded()),
            scale: Float(scale),
            padTop: Float(max(0, top)),
            padRight: 0,
            padBottom: Float(bottom),
            padLeft: 0
        )
    }

    private func updateViewport() {
        guard !suspended, attached, let map, let next = currentViewport(), next != viewport else { return }
        offered = next
        do {
            try map.setViewport(next)
            viewport = next
            viewportErrorLogged = false
            requestRender()
            onViewportChanged()
        } catch {
            if !viewportErrorLogged {
                viewportErrorLogged = true
                log.error("set_viewport: \(error.localizedDescription, privacy: .public)")
            }
        }
    }

    private func attachIfReady() {
        guard !suspended, !attached, let map, let view, view.window != nil, let viewport = currentViewport() else { return }
        do {
            // Ensure Rust Map is unsuspended before attaching so Stage 0 uploads and
            // "knz-meshes" only ever run while foregrounded.
            map.setSuspended(false)
            try map.attach(layer: view.metalLayer, viewport: viewport)
            self.viewport = viewport
            offered = viewport
            attached = true
            viewportErrorLogged = false
            frames.attachError = nil
            // Before the station is framed: framing keeps clear of the controls.
            updateObstacles()
            sendThermalTier()
            if framed !== map {
                framed = map
                _ = try? map.call("map.frame_station", "")
            }
            log.info("attached \(viewport.widthPx)x\(viewport.heightPx) @\(viewport.scale)")
        } catch {
            frames.attachError = (error as? KnzError)?.code ?? error.localizedDescription
            frames.refreshDiagnostics()
            log.error("attach failed: \(error.localizedDescription, privacy: .public)")
            onError(error, map)
        }
    }

    // MARK: The frame loop

    private func makeDisplayLink() -> CADisplayLink {
        let link = CADisplayLink(target: DisplayLinkTarget(self), selector: #selector(DisplayLinkTarget.tick(_:)))
        link.isPaused = true
        link.add(to: .main, forMode: .common)
        displayLink = link
        pacing = nil
        return link
    }

    fileprivate func tick(_ link: CADisplayLink) {
        let now = link.targetTimestamp > 0 ? link.targetTimestamp : link.timestamp
        let elapsed = lastTimestamp == 0 ? 1.0 / 60 : max(now - lastTimestamp, 0)
        // The map never animates more than a tenth of a second in one frame; the walk keeps real time.
        let dt = min(elapsed, 0.1)
        lastTimestamp = now
        guard let map, !suspended else {
            link.isPaused = true
            lastTimestamp = 0
            return
        }
        if let frameClock {
            let walked = walkPacer.step(elapsedS: elapsed)
            if walked > 0 {
                Signposts.map.withIntervalSignpost("walk_tick") { frameClock(walked) }
            }
        }
        var frame: MapFrame
        do {
            frame = try map.renderFrame(dt: Float(dt), labels: labels)
        } catch {
            log.error("render_frame: \(error.localizedDescription, privacy: .public)")
            link.isPaused = true
            // The meshes the library builds after an attach could not be: the map draws nothing.
            if (error as? KnzError)?.code == "map_build_failed" { onError(error, map) }
            return
        }
        frame.labels = labelFader.update(frame.labels, dt: dt)
        frames.publish(frame, at: now)
        if frame.surfaceStatus == .lost {
            // The device or layer went away under the swapchain: recover and attach again,
            // preserving camera, floor, route, theme, and thermal tier.
            _ = try? map.call("map.recover", "")
            map.detach()
            attached = false
            attachIfReady()
            return
        }
        // A fade runs at the full rate; a walk keeps at least the slow one.
        let pacing: MapFrame.Pacing = labelFader.isFading ? .full : frame.pacing == .idle && frameClock != nil ? .slow : frame.pacing
        setPacing(pacing, on: link)
    }

    private func setPacing(_ next: MapFrame.Pacing, on link: CADisplayLink) {
        if next == .idle {
            // Nothing moves. The next requestRender starts the clock afresh.
            link.isPaused = true
            lastTimestamp = 0
            return
        }
        guard next != pacing else { return }
        pacing = next
        link.preferredFrameRateRange = thermalTier.frameRateRange(for: next)
    }
}

/// Removes `NotificationCenter` observer tokens automatically on teardown (nonisolated `deinit`).
private final class ObserverBag {
    private var tokens: [NSObjectProtocol] = []

    func add(_ token: NSObjectProtocol) {
        tokens.append(token)
    }

    deinit {
        let center = NotificationCenter.default
        for token in tokens {
            center.removeObserver(token)
        }
    }
}

/// Manages a one-shot `DispatchSourceTimer` for thermal upshift cooldown and cancels it on teardown.
private final class CooldownTimerBox {
    private var timer: DispatchSourceTimer?

    func schedule(after delay: TimeInterval, handler: @escaping @Sendable () -> Void) {
        cancel()
        let t = DispatchSource.makeTimerSource(queue: .main)
        t.schedule(deadline: .now() + max(0.0, delay))
        t.setEventHandler(handler: handler)
        timer = t
        t.resume()
    }

    func cancel() {
        timer?.cancel()
        timer = nil
    }

    deinit {
        cancel()
    }
}

/// Thread-safe snapshot box so non-main-actor telemetry readers (e.g. `FieldTraceRecorder`)
/// can read `MapHost`'s governed thermal tier and Low Power Mode state without hopping actors.
private final class ThermalSnapshotBox: @unchecked Sendable {
    private let lock = NSLock()
    private var tier: ThermalTier
    private var lowPowerMode: Bool

    init(tier: ThermalTier, lowPowerMode: Bool) {
        self.tier = tier
        self.lowPowerMode = lowPowerMode
    }

    func update(tier: ThermalTier, lowPowerMode: Bool) {
        lock.lock()
        self.tier = tier
        self.lowPowerMode = lowPowerMode
        lock.unlock()
    }

    func read() -> (tier: ThermalTier, lowPowerMode: Bool) {
        lock.lock()
        defer { lock.unlock() }
        return (tier, lowPowerMode)
    }
}

/// CADisplayLink retains its target; this keeps the host out of that cycle.
private final class DisplayLinkTarget: NSObject {
    weak var host: MapHost?

    init(_ host: MapHost) {
        self.host = host
    }

    @objc func tick(_ link: CADisplayLink) {
        MainActor.assumeIsolated {
            guard let host else {
                link.invalidate()
                return
            }
            host.tick(link)
        }
    }
}
