import Foundation
import Observation

/// Persisted preference keys for first-run terms consent and onboarding tutorial.
enum OnboardingPrefsKeys {
    static let termsAccepted = "kanizu_terms_accepted_v1"
    static let tutorialSeen = "kanizu_tutorial_seen_v1"
}

/// Local persistence backing first-run consent and tutorial state across relaunches.
protocol OnboardingPrefsStore: AnyObject {
    func getTermsAccepted() -> Bool
    func setTermsAccepted(_ accepted: Bool)
    func getTutorialSeen() -> Bool
    func setTutorialSeen(_ seen: Bool)
}

/// UserDefaults-backed implementation for production and on-device runs.
final class UserDefaultsOnboardingStore: OnboardingPrefsStore {
    private let defaults: UserDefaults

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
    }

    func getTermsAccepted() -> Bool {
        defaults.bool(forKey: OnboardingPrefsKeys.termsAccepted)
    }

    func setTermsAccepted(_ accepted: Bool) {
        defaults.set(accepted, forKey: OnboardingPrefsKeys.termsAccepted)
    }

    func getTutorialSeen() -> Bool {
        defaults.bool(forKey: OnboardingPrefsKeys.tutorialSeen)
    }

    func setTutorialSeen(_ seen: Bool) {
        defaults.set(seen, forKey: OnboardingPrefsKeys.tutorialSeen)
    }
}

/// In-memory store for isolated unit tests and previews.
final class InMemoryOnboardingStore: OnboardingPrefsStore {
    private var termsAccepted: Bool
    private var tutorialSeen: Bool

    init(termsAccepted: Bool = false, tutorialSeen: Bool = false) {
        self.termsAccepted = termsAccepted
        self.tutorialSeen = tutorialSeen
    }

    func getTermsAccepted() -> Bool { termsAccepted }
    func setTermsAccepted(_ accepted: Bool) { termsAccepted = accepted }
    func getTutorialSeen() -> Bool { tutorialSeen }
    func setTutorialSeen(_ seen: Bool) { tutorialSeen = seen }
}

/// Coordinates first-run terms consent, one-time post-consent tutorial presentation,
/// and on-demand "How to Use" replay from the menu.
@MainActor
@Observable
final class OnboardingCoordinator {
    private let prefs: OnboardingPrefsStore

    private(set) var termsAccepted: Bool
    private(set) var tutorialSeen: Bool
    private(set) var tutorialOpen: Bool

    var isActive: Bool { !termsAccepted || tutorialOpen }

    init(prefs: OnboardingPrefsStore = UserDefaultsOnboardingStore()) {
        self.prefs = prefs
        let accepted = prefs.getTermsAccepted()
        let seen = prefs.getTutorialSeen()
        self.termsAccepted = accepted
        self.tutorialSeen = seen
        self.tutorialOpen = accepted && !seen
    }

    func acceptTerms() {
        prefs.setTermsAccepted(true)
        termsAccepted = true
        if !tutorialSeen {
            tutorialOpen = true
        }
    }

    func completeTutorial() {
        prefs.setTutorialSeen(true)
        tutorialSeen = true
        tutorialOpen = false
    }

    func openTutorial() {
        tutorialOpen = true
    }
}
