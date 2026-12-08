import CoreGraphics
import Foundation
import QuartzCore

/// Four-tier fixed-MSAA OS thermal ladder matching Rust `knz_scene::ThermalTier` and Gem #8.
/// Never toggles MSAA sample count at runtime.
enum ThermalTier: Int, Equatable, Comparable, CaseIterable, Sendable {
    case nominal = 0
    case fair = 1
    case serious = 2
    case critical = 3

    /// Gem #8 native backing-store scale cap on 3x phones (`2.0x` at Nominal).
    static let nativeScaleCap: CGFloat = 2.0

    static func < (lhs: ThermalTier, rhs: ThermalTier) -> Bool {
        lhs.rawValue < rhs.rawValue
    }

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

    /// Tight `CADisplayLink.preferredFrameRateRange` (Doc #7 Gem 3.4):
    /// - `FULL` (gestures/animations): capped at `60 Hz` for `Nominal`/`Fair` (never `120 Hz`
    ///   for 3D map navigation), `30 Hz` for `Serious`, and `20 Hz` (`15..30`) for `Critical`.
    /// - `SLOW` / Cruise: `30 Hz` at `Nominal`, `20 Hz` at `Fair`, and `15 Hz` (`15..20`) at
    ///   `Serious`/`Critical`.
    func frameRateRange(for pacing: MapFrame.Pacing) -> CAFrameRateRange {
        switch pacing {
        case .full:
            switch self {
            case .nominal, .fair:
                return CAFrameRateRange(minimum: 30, maximum: 60, preferred: 60)
            case .serious:
                return CAFrameRateRange(minimum: 20, maximum: 30, preferred: 30)
            case .critical:
                return CAFrameRateRange(minimum: 15, maximum: 30, preferred: 20)
            }
        case .slow, .idle:
            switch self {
            case .nominal:
                return CAFrameRateRange(minimum: 15, maximum: 30, preferred: 30)
            case .fair:
                return CAFrameRateRange(minimum: 15, maximum: 30, preferred: 20)
            case .serious, .critical:
                return CAFrameRateRange(minimum: 15, maximum: 20, preferred: 15)
            }
        }
    }
}

/// Pure, clock-injectable closed-loop thermal governor combining OS `ProcessInfo.ThermalState`
/// with `isLowPowerModeEnabled` (`>= .serious` floor) and 60 s upshift hysteresis.
///
/// - **Worsening (`rawTier > effectiveTier`):** transitions immediately and cancels any cooling timer.
/// - **Cooling (`rawTier < effectiveTier`):** holds `effectiveTier` until `rawTier` stays strictly
///   below `effectiveTier` continuously for at least `upshiftCooldown` seconds (default `60.0`).
///   If heat spikes back to `>= effectiveTier` before cooldown completes, the timer resets.
struct ThermalGovernor: Equatable, Sendable {
    static let defaultUpshiftCooldown: TimeInterval = 60.0

    let upshiftCooldown: TimeInterval
    private(set) var thermalStateTier: ThermalTier
    private(set) var isLowPowerModeEnabled: Bool
    private(set) var rawTier: ThermalTier
    private(set) var effectiveTier: ThermalTier
    private(set) var coolingSince: TimeInterval?

    init(
        initialState: ThermalTier = .nominal,
        isLowPowerModeEnabled: Bool = false,
        upshiftCooldown: TimeInterval = ThermalGovernor.defaultUpshiftCooldown
    ) {
        self.upshiftCooldown = max(0, upshiftCooldown)
        self.thermalStateTier = initialState
        self.isLowPowerModeEnabled = isLowPowerModeEnabled
        let initialRaw = Self.computeRawTier(
            thermalStateTier: initialState,
            isLowPowerModeEnabled: isLowPowerModeEnabled
        )
        self.rawTier = initialRaw
        self.effectiveTier = initialRaw
        self.coolingSince = nil
    }

    @discardableResult
    mutating func update(
        thermalStateTier: ThermalTier? = nil,
        isLowPowerModeEnabled: Bool? = nil,
        now: TimeInterval
    ) -> ThermalTier {
        if let thermalStateTier {
            self.thermalStateTier = thermalStateTier
        }
        if let isLowPowerModeEnabled {
            self.isLowPowerModeEnabled = isLowPowerModeEnabled
        }
        return recompute(now: now)
    }

    /// Re-evaluates pending cooling hysteresis at `now` without altering current inputs.
    @discardableResult
    mutating func tick(now: TimeInterval) -> ThermalTier {
        recompute(now: now)
    }

    /// Seconds remaining before a pending cooling upshift takes effect, or `nil` when not cooling.
    func remainingCooldown(now: TimeInterval) -> TimeInterval? {
        guard rawTier < effectiveTier else { return nil }
        guard let since = coolingSince else { return upshiftCooldown }
        return max(0, upshiftCooldown - (now - since))
    }

    private mutating func recompute(now: TimeInterval) -> ThermalTier {
        let nextRaw = Self.computeRawTier(
            thermalStateTier: thermalStateTier,
            isLowPowerModeEnabled: isLowPowerModeEnabled
        )
        rawTier = nextRaw

        if nextRaw > effectiveTier {
            effectiveTier = nextRaw
            coolingSince = nil
        } else if nextRaw == effectiveTier {
            coolingSince = nil
        } else {
            if upshiftCooldown <= 0 {
                effectiveTier = nextRaw
                coolingSince = nil
            } else if let since = coolingSince {
                if now - since >= upshiftCooldown {
                    effectiveTier = nextRaw
                    coolingSince = nil
                }
            } else {
                coolingSince = now
            }
        }
        return effectiveTier
    }

    private static func computeRawTier(
        thermalStateTier: ThermalTier,
        isLowPowerModeEnabled: Bool
    ) -> ThermalTier {
        let powerFloor: ThermalTier = isLowPowerModeEnabled ? .serious : .nominal
        return max(thermalStateTier, powerFloor)
    }
}
