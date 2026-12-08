import SwiftUI
import UIKit

/// The map's `CAMetalLayer`-backed view and its touch input, translated into
/// `knz_map_gesture` steps in points:
///
/// - one finger drags the map;
/// - two fingers pinch (zoom about their centroid), twist (rotate) and drag
///   together, all at once;
/// - two fingers sliding up or down side by side tilt the view (3D);
/// - a tap picks.
final class MetalMapView: UIView, UIGestureRecognizerDelegate {
    override class var layerClass: AnyClass { CAMetalLayer.self }

    var metalLayer: CAMetalLayer { layer as! CAMetalLayer }

    private let host: MapHost
    var onTap: (CGPoint) -> Void = { _ in }
    var onUserGesture: () -> Void = {}

    private enum TwoFinger { case undecided, transform, tilt }

    private(set) var touches = 0
    private var rawTouches = Set<UITouch>()
    private var lastReportedPointerDown = false
    var isPointerDown: Bool { !rawTouches.isEmpty || touches > 0 }
    private var last = CGPoint.zero
    private var mode = TwoFinger.undecided
    private var start = Pair.zero
    private var previous = Pair.zero

    /// The two touch points' centroid, spread and angle.
    private struct Pair {
        var centre: CGPoint
        var distance: CGFloat
        var angle: CGFloat

        static let zero = Pair(centre: .zero, distance: 1, angle: 0)

        init(centre: CGPoint, distance: CGFloat, angle: CGFloat) {
            self.centre = centre
            self.distance = distance
            self.angle = angle
        }

        init(_ a: CGPoint, _ b: CGPoint) {
            centre = CGPoint(x: (a.x + b.x) / 2, y: (a.y + b.y) / 2)
            distance = max(hypot(b.x - a.x, b.y - a.y), 1)
            angle = atan2(b.y - a.y, b.x - a.x)
        }
    }

    /// About 190 points of travel from the flattest 3D tilt to the steepest.
    private static let tiltPerPoint: CGFloat = 0.006

    init(host: MapHost) {
        self.host = host
        super.init(frame: .zero)
        isOpaque = true
        backgroundColor = UIColor(SnColor.paper)
        metalLayer.isOpaque = true

        let pan = UIPanGestureRecognizer(target: self, action: #selector(handlePan(_:)))
        pan.maximumNumberOfTouches = 2
        pan.cancelsTouchesInView = false
        pan.delegate = self
        addGestureRecognizer(pan)
        let tap = UITapGestureRecognizer(target: self, action: #selector(handleTap(_:)))
        tap.cancelsTouchesInView = false
        addGestureRecognizer(tap)

        isAccessibilityElement = true
        accessibilityIdentifier = "map"
        accessibilityTraits = [.allowsDirectInteraction]
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    /// Applies the Gem #8 + thermal ladder capped backing-store scale (`<= 2.0x` on 3x phones)
    /// while keeping UIKit logical points, touch picking, and label anchors 100% consistent.
    func applyRenderScale(_ scale: CGFloat) {
        let clamped = min(max(scale, 1.0), ThermalTier.nativeScaleCap)
        if contentScaleFactor != clamped {
            contentScaleFactor = clamped
        }
        if metalLayer.contentsScale != clamped {
            metalLayer.contentsScale = clamped
        }
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if let window {
            applyRenderScale(host.cappedRenderScale(for: window.traitCollection.displayScale))
        } else {
            rawTouches.removeAll()
            touches = 0
            mode = .undecided
            updatePointerDown()
        }
        host.viewDidMoveToWindow(self)
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        rawTouches.formUnion(touches)
        updatePointerDown()
        super.touchesBegan(touches, with: event)
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        rawTouches.subtract(touches)
        updatePointerDown()
        super.touchesEnded(touches, with: event)
    }

    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) {
        rawTouches.subtract(touches)
        updatePointerDown()
        super.touchesCancelled(touches, with: event)
    }

    private func updatePointerDown() {
        let down = isPointerDown
        guard down != lastReportedPointerDown else { return }
        lastReportedPointerDown = down
        host.setPointerDown(down)
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        host.viewDidLayout(self)
    }

    @objc private func handleTap(_ recognizer: UITapGestureRecognizer) {
        guard recognizer.state == .ended else { return }
        onTap(recognizer.location(in: self))
    }

    @objc private func handlePan(_ recognizer: UIPanGestureRecognizer) {
        let count = min(recognizer.numberOfTouches, 2)
        switch recognizer.state {
        case .began:
            onUserGesture()
            begin(recognizer, count)
        case .changed:
            if mode == .tilt && count < 2 {
                host.endTiltGesture()
                mode = .undecided
            }
            if count != touches {
                // A finger landed or lifted: carry on from where the fingers are now.
                begin(recognizer, count)
            } else if count == 1 {
                drag(recognizer.location(ofTouch: 0, in: self))
            } else if count == 2 {
                twoFinger(Pair(recognizer.location(ofTouch: 0, in: self), recognizer.location(ofTouch: 1, in: self)))
            }
        default:
            if mode == .tilt {
                host.endTiltGesture()
            }
            mode = .undecided
            touches = 0
        }
        updatePointerDown()
    }

    private func begin(_ recognizer: UIPanGestureRecognizer, _ count: Int) {
        touches = count
        if count == 1 {
            last = recognizer.location(ofTouch: 0, in: self)
        } else if count == 2 {
            previous = Pair(recognizer.location(ofTouch: 0, in: self), recognizer.location(ofTouch: 1, in: self))
            start = previous
            mode = .undecided
        }
    }

    private func drag(_ point: CGPoint) {
        host.gesture(cx: point.x, cy: point.y, panDx: point.x - last.x, panDy: point.y - last.y, zoom: 1, dAzimuth: 0, dTilt: 0)
        last = point
    }

    private func twoFinger(_ now: Pair) {
        if mode == .undecided {
            let dx = now.centre.x - start.centre.x
            let dy = now.centre.y - start.centre.y
            let pinched = abs(log(now.distance / start.distance)) > 0.08
            let twisted = abs(Self.wrap(now.angle - start.angle)) > 0.12
            // Side by side: the fingers are further apart across than down.
            let sideBySide = abs(sin(now.angle)) < abs(cos(now.angle))
            if abs(dy) > 10, abs(dy) > 2 * abs(dx), !pinched, !twisted, sideBySide {
                mode = .tilt
            } else if pinched || twisted || hypot(dx, dy) > 10 {
                mode = .transform
            }
        }
        switch mode {
        case .transform:
            host.gesture(
                cx: now.centre.x, cy: now.centre.y,
                panDx: now.centre.x - previous.centre.x, panDy: now.centre.y - previous.centre.y,
                zoom: min(max(now.distance / previous.distance, 0.5), 2),
                // Fingers turning clockwise on screen turn the map with them.
                dAzimuth: Self.wrap(now.angle - previous.angle),
                dTilt: 0
            )
        case .tilt:
            // Sliding up tips the view towards the horizon.
            host.gesture(cx: now.centre.x, cy: now.centre.y, panDx: 0, panDy: 0, zoom: 1, dAzimuth: 0, dTilt: -(now.centre.y - previous.centre.y) * Self.tiltPerPoint)
        case .undecided:
            break
        }
        previous = now
    }

    private static func wrap(_ angle: CGFloat) -> CGFloat {
        var a = angle
        while a > .pi { a -= 2 * .pi }
        while a < -.pi { a += 2 * .pi }
        return a
    }

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool {
        false
    }
}

/// The map in SwiftUI. The callbacks are read at event time: a package switch replaces the controller.
struct MapViewRepresentable: UIViewRepresentable {
    let host: MapHost
    let label: String
    let onTap: (CGPoint) -> Void
    let onUserGesture: () -> Void

    func makeUIView(context: Context) -> MetalMapView {
        let view = MetalMapView(host: host)
        update(view)
        return view
    }

    func updateUIView(_ view: MetalMapView, context: Context) {
        update(view)
    }

    private func update(_ view: MetalMapView) {
        view.onTap = onTap
        view.onUserGesture = onUserGesture
        view.accessibilityLabel = label
    }
}
