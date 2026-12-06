/// Turns display-frame time into demo-walk time.
///
/// A walk on a clock of its own steps whenever that clock fires, out of step
/// with the frames, and after the main thread stalls it catches up in one
/// jump. Paced by the frames instead, it steps once a frame (at most about
/// 60 times a second), and time a stall cost is paid back over the next
/// frames at `1 + catchUp` times the clock's pace: the walk keeps real time,
/// up to `maxOwedS` behind, and the traveller never jumps.
struct WalkPacer: Equatable {
    /// The shortest step: on a 120 Hz screen the walk steps every other frame. Three quarters of a
    /// 60 Hz frame, so a frame half a millisecond early at 60 Hz still steps.
    static let minStepS = 0.75 / 60
    /// The longest frame paid for in full in one step.
    static let longestFrameS = 1.0 / 30
    static let catchUp = 0.5
    static let maxOwedS = 1.0

    /// Clock time the walk has not taken yet.
    private(set) var owedS = 0.0
    /// What the frames since the last step may pay out of it.
    private var allowanceS = 0.0

    /// The walk time to move on by in a frame `elapsedS` after the last one; zero skips the frame.
    mutating func step(elapsedS: Double) -> Double {
        guard elapsedS.isFinite, elapsedS > 0 else { return 0 }
        owedS = min(owedS + elapsedS, WalkPacer.maxOwedS)
        allowanceS += min(elapsedS, WalkPacer.longestFrameS) * (1 + WalkPacer.catchUp)
        guard owedS >= WalkPacer.minStepS else { return 0 }
        let pay = min(owedS, allowanceS)
        owedS -= pay
        allowanceS = 0
        return pay
    }
}
