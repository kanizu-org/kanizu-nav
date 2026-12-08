import CoreGraphics
import Foundation
import QuartzCore

/// Four-tier fixed-MSAA OS thermal ladder matching Rust `knz_scene::ThermalTier` and Gem #8.
/// Never toggles MSAA sample count at runtime.
enum ThermalTier: Int, Equatable, CaseIterable {
    case nominal = 0
    case fair = 1
    case serious = 2
    case critical = 3

    /// Gem #8 native backing-store scale cap on 3x phones (`2.0x` at Nominal).
    static let nativeScaleCap: CGFloat = 2.0

    init(processInfoState: ProcessInfo.ThermalState) {
        switch processInfoState {
        case .nominal: self = .nominal
        case .fair: self = .fair
        case .serious: self = .serious
        case .critical: self = .critical
        @unknown default: self = .nominal
        }
    }

    /// Maximum native render backing-store scale factor (`<= 2.0x`).
    var scaleCap: CGFloat {
        switch self {
        case .nominal: return Self.nativeScaleCap
        case .fair: return 1.75
        case .serious: return 1.5
        case .critical: return 1.25
        }
    }

    /// Caps the screen's `displayScale` to this tier's backing-store limit (always `<= 2.0x`).
    func cappedScale(for displayScale: CGFloat) -> CGFloat {
        min(max(displayScale, 1.0), scaleCap)
    }

    /// Tight `CADisplayLink.preferredFrameRateRange`:
    /// - `FULL`: uncapped up to `120 Hz` on ProMotion at `Nominal`; capped at `60 Hz` at `Fair`/`Serious`
    ///   and `30 Hz` at `Critical`.
    /// - `SLOW` / Cruise: `30 Hz` (`20-30 Hz` at `Critical`).
    func frameRateRange(for pacing: MapFrame.Pacing) -> CAFrameRateRange {
        switch pacing {
        case .full:
            switch self {
            case .nominal:
                return CAFrameRateRange(minimum: 30, maximum: 120, preferred: 120)
            case .fair, .serious:
                return CAFrameRateRange(minimum: 30, maximum: 60, preferred: 60)
            case .critical:
                return CAFrameRateRange(minimum: 20, maximum: 30, preferred: 30)
            }
        case .slow, .idle:
            if self == .critical {
                return CAFrameRateRange(minimum: 20, maximum: 30, preferred: 20)
            }
            return CAFrameRateRange(minimum: 20, maximum: 30, preferred: 30)
        }
    }
}
