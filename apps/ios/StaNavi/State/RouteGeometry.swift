import Foundation

/// Geometry along a route's guidance polyline (station ENU metres).
enum RouteGeometry {
    /// Segments shorter than this on the ground (a lift shaft, a stair landing) have no direction of their own.
    private static let minRunM = 0.5

    /// The walking direction at `progressM`, in degrees clockwise from north:
    /// that of the segment under the traveller, or of the next one that runs
    /// across the ground when that segment only goes up or down. Nil for a
    /// route that never moves horizontally.
    static func headingDeg(_ guidance: Guidance, at progressM: Double) -> Double? {
        let points = guidance.points
        let cumulative = guidance.cumulativeM
        guard points.count >= 2, cumulative.count == points.count else { return nil }
        var i = segment(cumulative, at: progressM)
        while i < points.count - 1 {
            let (e0, n0) = planar(points[i].xyz)
            let (e1, n1) = planar(points[i + 1].xyz)
            if hypot(e1 - e0, n1 - n0) >= minRunM {
                let deg = atan2(e1 - e0, n1 - n0) * 180 / .pi
                return deg < 0 ? deg + 360 : deg
            }
            i += 1
        }
        return nil
    }

    private static func planar(_ xyz: [Double]) -> (Double, Double) {
        (xyz.count > 0 ? xyz[0] : 0, xyz.count > 1 ? xyz[1] : 0)
    }

    /// Index of the segment `[i, i + 1]` that contains `progressM`, clamped to the route.
    static func segment(_ cumulative: [Double], at progressM: Double) -> Int {
        guard cumulative.count >= 2 else { return 0 }
        var i = 0
        while i < cumulative.count - 2 && cumulative[i + 1] <= progressM { i += 1 }
        return i
    }

    /// Index of the guidance step the traveller is on: the first whose end lies ahead.
    static func step(_ guidance: Guidance, at progressM: Double) -> Int {
        let steps = guidance.steps
        guard !steps.isEmpty else { return 0 }
        return steps.firstIndex { $0.cumulativeM > progressM + 1e-6 } ?? steps.count - 1
    }
}
