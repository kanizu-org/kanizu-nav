import Foundation

/// Holds the sheet's top edge back while the sheet moves: the map frames
/// itself into the room the sheet leaves once the sheet rests, as the
/// Android shell does, not on every frame of a drag.
///
/// The sheet is the system's, with detents, and SwiftUI reports its frame on
/// every touch of a drag (60 to 120 times a second) but has no signal for it
/// coming to rest; a detent change that is not dragged (a new phase, the
/// keyboard, a rotation) reaches the layout as its final value. So a stream
/// of edges is passed on once no other has come for `delay`: a quarter of a
/// second is many times the gap between the reports of a moving finger, and
/// about when the system's detent spring ends, so the map starts moving as
/// the sheet stops. A finger held still that long mid-drag frames the map
/// once more. A lone edge more than `jump` away from the resting one after
/// `delay` of quiet is such a final value, not the start of a drag (a finger
/// starts with small steps), and goes at once: waiting would only delay the
/// framing, and frame a route preview in two steps. The first edge goes at
/// once too, so the first layout is framed with the sheet's room, and edges
/// are rounded to whole pixels, so a spring settling by fractions of a pixel
/// changes nothing.
struct SheetSettle: Equatable {
    static let delay: TimeInterval = 0.25
    /// Points: more than any one step of a drag at 60 Hz and more, less than any two detents apart.
    static let jump: Double = 40

    /// The edge last passed on, in points.
    private(set) var settled: Double?
    private var pending: Double?
    private var since: TimeInterval = 0
    /// When the last edge was offered.
    private var lastOffer: TimeInterval?

    /// When the pending edge is due, if one is waiting.
    var deadline: TimeInterval? { pending.map { _ in since + SheetSettle.delay } }

    /// Takes the edge `value` (points, at `scale` pixels a point) reported at `now`. Returns it, rounded,
    /// when it is to be passed on at once: the first edge, or a lone jump after a quiet spell. Otherwise it
    /// waits for `take`.
    mutating func offer(_ value: Double, scale: Double, now: TimeInterval) -> Double? {
        guard value.isFinite else { return nil }
        let rounded = scale > 0 ? (value * scale).rounded() / scale : value
        let quiet = lastOffer.map { now - $0 >= SheetSettle.delay } ?? true
        lastOffer = now
        guard let settled else {
            self.settled = rounded
            pending = nil
            return rounded
        }
        if rounded == settled {
            // Back where it rests: nothing to frame again.
            pending = nil
        } else if quiet && abs(rounded - settled) > SheetSettle.jump {
            // A detent set in code, reported once at its final value.
            self.settled = rounded
            pending = nil
            return rounded
        } else if rounded != pending {
            pending = rounded
            since = now
        }
        return nil
    }

    /// The waiting edge, once no other has come for `delay` by `now`, or at once with `force` (the view
    /// itself changed size, as on a rotation, and must be framed with the sheet as it is now).
    mutating func take(now: TimeInterval, force: Bool = false) -> Double? {
        guard let value = pending, force || now >= since + SheetSettle.delay else { return nil }
        settled = value
        pending = nil
        return value
    }
}
