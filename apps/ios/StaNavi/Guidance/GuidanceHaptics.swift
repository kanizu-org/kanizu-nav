import CoreHaptics
import UIKit

/// Pure event descriptor for a CoreHaptics pattern so rhythm timing and sharpness
/// can be unit-tested cleanly on simulators without haptic hardware.
struct HapticEventSpec: Equatable {
    enum Kind: Equatable {
        case transient
        case continuous(duration: TimeInterval)
    }

    let kind: Kind
    let relativeTime: TimeInterval
    let intensity: Float
    let sharpness: Float
}

/// Pure UIKit fallback step for simulators or hardware without CoreHaptics support.
enum HapticFallbackStep: Equatable {
    case impact(UIImpactFeedbackGenerator.FeedbackStyle, delay: TimeInterval)
    case notification(UINotificationFeedbackGenerator.FeedbackType, delay: TimeInterval)

    var delay: TimeInterval {
        switch self {
        case .impact(_, let delay), .notification(_, let delay):
            return delay
        }
    }
}

/// Pure synthesis plan pairing CoreHaptics events with a UIKit fallback rhythm.
struct HapticPatternSpec: Equatable {
    let events: [HapticEventSpec]
    let fallback: [HapticFallbackStep]
}

@MainActor
final class GuidanceHaptics {
    private let impactLight = UIImpactFeedbackGenerator(style: .light)
    private let impactMedium = UIImpactFeedbackGenerator(style: .medium)
    private let impactHeavy = UIImpactFeedbackGenerator(style: .heavy)
    private let notificationGenerator = UINotificationFeedbackGenerator()
    private let supportsCoreHaptics: Bool
    private var engine: CHHapticEngine?
    private var engineRunning = false
    private var pendingFallbackItems: [DispatchWorkItem] = []

    var enabled = true
    var fingerDown = false

    init(supportsCoreHaptics: Bool = CHHapticEngine.capabilitiesForHardware().supportsHaptics) {
        self.supportsCoreHaptics = supportsCoreHaptics
        prepare()
    }

    func prepare() {
        impactLight.prepare()
        impactMedium.prepare()
        impactHeavy.prepare()
        notificationGenerator.prepare()
    }

    func pulse(_ hapticKind: String?) {
        guard enabled, !fingerDown, let hapticKind, let spec = Self.patternSpec(for: hapticKind) else { return }
        cancelPendingFallback()
        if supportsCoreHaptics, playCoreHaptics(spec) {
            return
        }
        playFallback(spec.fallback)
    }

    /// Pure directional and alert haptic vocabulary (Apple Watch-inspired pocket rhythms).
    nonisolated static func patternSpec(for hapticKind: String) -> HapticPatternSpec? {
        switch hapticKind {
        case "tick":
            return HapticPatternSpec(
                events: [
                    HapticEventSpec(kind: .transient, relativeTime: 0.0, intensity: 0.55, sharpness: 0.70),
                ],
                fallback: [
                    .impact(.light, delay: 0.0),
                ]
            )
        case "double":
            return HapticPatternSpec(
                events: [
                    HapticEventSpec(kind: .transient, relativeTime: 0.0, intensity: 0.80, sharpness: 0.65),
                    HapticEventSpec(kind: .transient, relativeTime: 0.14, intensity: 0.80, sharpness: 0.65),
                ],
                fallback: [
                    .impact(.medium, delay: 0.0),
                    .impact(.medium, delay: 0.14),
                ]
            )
        case "turn_right":
            // Three crisp even taps (0.00 s, 0.12 s, 0.24 s).
            return HapticPatternSpec(
                events: [
                    HapticEventSpec(kind: .transient, relativeTime: 0.0, intensity: 0.85, sharpness: 0.85),
                    HapticEventSpec(kind: .transient, relativeTime: 0.12, intensity: 0.85, sharpness: 0.85),
                    HapticEventSpec(kind: .transient, relativeTime: 0.24, intensity: 0.85, sharpness: 0.85),
                ],
                fallback: [
                    .impact(.medium, delay: 0.0),
                    .impact(.medium, delay: 0.12),
                    .impact(.medium, delay: 0.24),
                ]
            )
        case "turn_left":
            // Two paired double-taps (0.00 s, 0.08 s, pause, 0.26 s, 0.34 s).
            return HapticPatternSpec(
                events: [
                    HapticEventSpec(kind: .transient, relativeTime: 0.0, intensity: 0.85, sharpness: 0.55),
                    HapticEventSpec(kind: .transient, relativeTime: 0.08, intensity: 0.85, sharpness: 0.55),
                    HapticEventSpec(kind: .transient, relativeTime: 0.26, intensity: 0.85, sharpness: 0.55),
                    HapticEventSpec(kind: .transient, relativeTime: 0.34, intensity: 0.85, sharpness: 0.55),
                ],
                fallback: [
                    .impact(.medium, delay: 0.0),
                    .impact(.medium, delay: 0.08),
                    .impact(.medium, delay: 0.26),
                    .impact(.medium, delay: 0.34),
                ]
            )
        case "off_route":
            // Distinct rough low-sharpness continuous buzz (~0.35 s).
            return HapticPatternSpec(
                events: [
                    HapticEventSpec(kind: .continuous(duration: 0.35), relativeTime: 0.0, intensity: 0.90, sharpness: 0.20),
                ],
                fallback: [
                    .impact(.heavy, delay: 0.0),
                    .impact(.heavy, delay: 0.12),
                    .impact(.heavy, delay: 0.24),
                ]
            )
        case "wrong_floor":
            // Descending two-pulse alert (heavy then medium).
            return HapticPatternSpec(
                events: [
                    HapticEventSpec(kind: .transient, relativeTime: 0.0, intensity: 1.0, sharpness: 0.35),
                    HapticEventSpec(kind: .transient, relativeTime: 0.16, intensity: 0.65, sharpness: 0.25),
                ],
                fallback: [
                    .impact(.heavy, delay: 0.0),
                    .impact(.medium, delay: 0.16),
                ]
            )
        case "arrival":
            // Celebratory rising double-chime (light -> strong).
            return HapticPatternSpec(
                events: [
                    HapticEventSpec(kind: .transient, relativeTime: 0.0, intensity: 0.50, sharpness: 0.75),
                    HapticEventSpec(kind: .transient, relativeTime: 0.11, intensity: 0.95, sharpness: 0.90),
                ],
                fallback: [
                    .notification(.success, delay: 0.0),
                ]
            )
        case "warning":
            return HapticPatternSpec(
                events: [
                    HapticEventSpec(kind: .transient, relativeTime: 0.0, intensity: 0.90, sharpness: 0.45),
                    HapticEventSpec(kind: .transient, relativeTime: 0.14, intensity: 0.75, sharpness: 0.45),
                    HapticEventSpec(kind: .transient, relativeTime: 0.28, intensity: 0.90, sharpness: 0.45),
                ],
                fallback: [
                    .notification(.warning, delay: 0.0),
                ]
            )
        case "success":
            return HapticPatternSpec(
                events: [
                    HapticEventSpec(kind: .transient, relativeTime: 0.0, intensity: 0.75, sharpness: 0.75),
                ],
                fallback: [
                    .notification(.success, delay: 0.0),
                ]
            )
        case "step_free_blocked":
            return HapticPatternSpec(
                events: [
                    HapticEventSpec(kind: .transient, relativeTime: 0.0, intensity: 1.0, sharpness: 0.30),
                    HapticEventSpec(kind: .transient, relativeTime: 0.16, intensity: 1.0, sharpness: 0.30),
                    HapticEventSpec(kind: .transient, relativeTime: 0.32, intensity: 0.85, sharpness: 0.30),
                ],
                fallback: [
                    .notification(.error, delay: 0.0),
                ]
            )
        default:
            return nil
        }
    }

    nonisolated static func buildCHPattern(from spec: HapticPatternSpec) throws -> CHHapticPattern {
        let events: [CHHapticEvent] = spec.events.map { event in
            let params = [
                CHHapticEventParameter(parameterID: .hapticIntensity, value: event.intensity),
                CHHapticEventParameter(parameterID: .hapticSharpness, value: event.sharpness),
            ]
            switch event.kind {
            case .transient:
                return CHHapticEvent(
                    eventType: .hapticTransient,
                    parameters: params,
                    relativeTime: event.relativeTime
                )
            case .continuous(let duration):
                return CHHapticEvent(
                    eventType: .hapticContinuous,
                    parameters: params,
                    relativeTime: event.relativeTime,
                    duration: duration
                )
            }
        }
        return try CHHapticPattern(events: events, parameters: [])
    }

    private func startEngineIfNeeded() {
        guard supportsCoreHaptics, enabled, !fingerDown else { return }
        if engine == nil {
            guard let created = try? CHHapticEngine() else { return }
            created.isAutoShutdownEnabled = true
            created.stoppedHandler = { [weak self] _ in
                Task { @MainActor in
                    self?.engineRunning = false
                }
            }
            created.resetHandler = { [weak self] in
                Task { @MainActor in
                    guard let self else { return }
                    self.engineRunning = false
                    self.engine = nil
                }
            }
            engine = created
        }
        guard !engineRunning, let engine else { return }
        do {
            try engine.start()
            engineRunning = true
        } catch {
            engineRunning = false
        }
    }

    private func playCoreHaptics(_ spec: HapticPatternSpec) -> Bool {
        startEngineIfNeeded()
        guard let engine, engineRunning else { return false }
        let pattern: CHHapticPattern
        do {
            pattern = try Self.buildCHPattern(from: spec)
        } catch {
            return false
        }
        do {
            let player = try engine.makePlayer(with: pattern)
            try player.start(atTime: CHHapticTimeImmediate)
            return true
        } catch {
            // Retry once in case `stoppedHandler` raced ahead of its MainActor update.
            do {
                try engine.start()
                engineRunning = true
                let retryPlayer = try engine.makePlayer(with: pattern)
                try retryPlayer.start(atTime: CHHapticTimeImmediate)
                return true
            } catch {
                engineRunning = false
                return false
            }
        }
    }

    private func cancelPendingFallback() {
        for item in pendingFallbackItems {
            item.cancel()
        }
        pendingFallbackItems.removeAll()
    }

    private func playFallback(_ steps: [HapticFallbackStep]) {
        cancelPendingFallback()
        for step in steps {
            if step.delay <= 0 {
                triggerFallbackStep(step)
            } else {
                weak var workItem: DispatchWorkItem?
                let item = DispatchWorkItem { [weak self] in
                    MainActor.assumeIsolated {
                        guard let self else { return }
                        if let current = workItem {
                            self.pendingFallbackItems.removeAll { $0 === current }
                        }
                        guard self.enabled, !self.fingerDown else { return }
                        self.triggerFallbackStep(step)
                    }
                }
                workItem = item
                pendingFallbackItems.append(item)
                DispatchQueue.main.asyncAfter(deadline: .now() + step.delay, execute: item)
            }
        }
    }

    private func triggerFallbackStep(_ step: HapticFallbackStep) {
        switch step {
        case .impact(let style, _):
            switch style {
            case .light:
                impactLight.impactOccurred()
            case .heavy:
                impactHeavy.impactOccurred()
            default:
                impactMedium.impactOccurred()
            }
        case .notification(let type, _):
            notificationGenerator.notificationOccurred(type)
        }
    }
}
