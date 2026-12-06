/// The demo walk: a traveller moving along the active route at a walking
/// pace, so guidance can be shown without real positioning. Pure state;
/// whoever owns the clock calls `advance`.
struct DemoWalk: Equatable {
    /// A relaxed walking pace through a station, metres per second.
    static let walkMps = 1.3
    static let minSpeed = 0.5
    static let maxSpeed = 8.0
    /// A frame that arrives late (the app was in the background) does not teleport the traveller.
    static let maxStepS = 0.25

    var progressM = 0.0
    var totalM = 0.0
    var playing = false
    var speed = 1.0

    /// At the end of the route. A zero-length route (the destination is where the traveller stands) starts there.
    var arrived: Bool { progressM >= totalM }

    /// Moves on by `dt` seconds when playing; stops at the destination.
    func advance(_ dt: Double) -> DemoWalk {
        if arrived {
            var stopped = self
            stopped.playing = false
            return stopped
        }
        guard playing, dt > 0, dt.isFinite else { return self }
        var next = self
        next.progressM = min(progressM + DemoWalk.walkMps * speed * min(dt, DemoWalk.maxStepS), totalM)
        next.playing = next.progressM < totalM
        return next
    }

    func withSpeed(_ speed: Double) -> DemoWalk {
        var next = self
        next.speed = DemoWalk.clampSpeed(speed)
        return next
    }

    static func clampSpeed(_ speed: Double) -> Double {
        guard speed.isFinite else { return 1 }
        return min(max(speed, minSpeed), maxSpeed)
    }
}
