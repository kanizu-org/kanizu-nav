import UIKit

@MainActor
final class GuidanceHaptics {
    private let impactLight = UIImpactFeedbackGenerator(style: .light)
    private let impactMedium = UIImpactFeedbackGenerator(style: .medium)
    private let notificationGenerator = UINotificationFeedbackGenerator()

    var enabled = true
    var fingerDown = false

    init() {
        impactLight.prepare()
        impactMedium.prepare()
        notificationGenerator.prepare()
    }

    func pulse(_ hapticKind: String?) {
        guard enabled, !fingerDown, let hapticKind else { return }
        switch hapticKind {
        case "tick":
            impactLight.impactOccurred()
        case "double":
            impactMedium.impactOccurred()
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.14) { [weak self] in
                MainActor.assumeIsolated {
                    guard let self, self.enabled, !self.fingerDown else { return }
                    self.impactMedium.impactOccurred()
                }
            }
        case "warning":
            notificationGenerator.notificationOccurred(.warning)
        case "success":
            notificationGenerator.notificationOccurred(.success)
        case "step_free_blocked":
            notificationGenerator.notificationOccurred(.error)
        default:
            break
        }
    }
}
