import Foundation
import XCTest
@testable import StaNavi

final class OnboardingAndAboutTests: XCTestCase {
    func testReleaseModeExcludesDeveloperGroupAndDebugIncludesIt() {
        for lang in Lang.allCases {
            let releaseConfig = AboutContent.menuSections(isDebugBuild: false, lang: lang)
            XCTAssertFalse(releaseConfig.showDeveloper, "release mode must exclude Developer group for \(lang)")
            XCTAssertFalse(releaseConfig.sections.contains(.developer), "release sections must not include Developer for \(lang)")
            XCTAssertTrue(releaseConfig.sections.contains(.about))
            XCTAssertTrue(AboutContent.unreviewedKeys(for: lang, isDebugBuild: false).isEmpty)

            let debugConfig = AboutContent.menuSections(isDebugBuild: true, lang: lang)
            XCTAssertTrue(debugConfig.showDeveloper, "debug mode must include Developer group for \(lang)")
            XCTAssertTrue(debugConfig.sections.contains(.developer), "debug sections must include Developer for \(lang)")
        }
    }

    func testStationSwitcherShipsInEveryBuildAboveAbout() {
        for lang in Lang.allCases {
            for isDebugBuild in [false, true] {
                let sections = AboutContent.menuSections(isDebugBuild: isDebugBuild, lang: lang).sections
                guard let stations = sections.firstIndex(of: .stations),
                      let about = sections.firstIndex(of: .about),
                      let language = sections.firstIndex(of: .language) else {
                    XCTFail("Stations, About and Language must all be present for \(lang) (debug=\(isDebugBuild))")
                    continue
                }
                XCTAssertLessThan(stations, about, "Stations must sit above About for \(lang)")
                XCTAssertEqual(stations, language + 1, "Stations must follow Language for \(lang)")
            }
        }
    }

    @MainActor
    func testTermsConsentAndTutorialCompletionPersistAcrossRecreation() {
        let suiteName = "dev.kanizu.nav.tests.onboarding.\(UUID().uuidString)"
        guard let defaults = UserDefaults(suiteName: suiteName) else {
            XCTFail("Failed to create isolated UserDefaults suite")
            return
        }
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let store1 = UserDefaultsOnboardingStore(defaults: defaults)
        let firstLaunch = OnboardingCoordinator(prefs: store1)
        XCTAssertFalse(firstLaunch.termsAccepted)
        XCTAssertFalse(firstLaunch.tutorialSeen)
        XCTAssertFalse(firstLaunch.tutorialOpen)
        XCTAssertTrue(firstLaunch.isActive)

        // Agreeing to terms persists consent and automatically opens the 4-card tutorial.
        firstLaunch.acceptTerms()
        XCTAssertTrue(firstLaunch.termsAccepted)
        XCTAssertFalse(firstLaunch.tutorialSeen)
        XCTAssertTrue(firstLaunch.tutorialOpen)
        XCTAssertTrue(defaults.bool(forKey: OnboardingPrefsKeys.termsAccepted))
        XCTAssertFalse(defaults.bool(forKey: OnboardingPrefsKeys.tutorialSeen))

        // Recreating the coordinator over the same UserDefaults resumes the unseen tutorial.
        let relaunchMid = OnboardingCoordinator(prefs: UserDefaultsOnboardingStore(defaults: defaults))
        XCTAssertTrue(relaunchMid.termsAccepted)
        XCTAssertFalse(relaunchMid.tutorialSeen)
        XCTAssertTrue(relaunchMid.tutorialOpen)

        // Completing tutorial persists completion and clears onboarding active state.
        relaunchMid.completeTutorial()
        XCTAssertTrue(relaunchMid.tutorialSeen)
        XCTAssertFalse(relaunchMid.tutorialOpen)
        XCTAssertFalse(relaunchMid.isActive)
        XCTAssertTrue(defaults.bool(forKey: OnboardingPrefsKeys.tutorialSeen))

        // Subsequent relaunch does not show either modal.
        let relaunchAfter = OnboardingCoordinator(prefs: UserDefaultsOnboardingStore(defaults: defaults))
        XCTAssertTrue(relaunchAfter.termsAccepted)
        XCTAssertTrue(relaunchAfter.tutorialSeen)
        XCTAssertFalse(relaunchAfter.tutorialOpen)
        XCTAssertFalse(relaunchAfter.isActive)

        // Re-opening from "How to Use" works on demand.
        relaunchAfter.openTutorial()
        XCTAssertTrue(relaunchAfter.tutorialOpen)
        relaunchAfter.completeTutorial()
        XCTAssertFalse(relaunchAfter.tutorialOpen)

        XCTAssertEqual(OnboardingPrefsKeys.termsAccepted, "kanizu_terms_accepted_v1")
        XCTAssertEqual(OnboardingPrefsKeys.tutorialSeen, "kanizu_tutorial_seen_v1")
    }

    func testQ8MachineTranslationDisclosureShownOnlyForUnreviewedLanguages() {
        for reviewed in [Lang.ja, Lang.en] {
            XCTAssertFalse(Str.hasMachineTranslations(reviewed), "Q8 disclosure must stay hidden for \(reviewed)")
            let config = AboutContent.menuSections(isDebugBuild: false, lang: reviewed)
            XCTAssertFalse(config.showMachineTranslationDisclosure)
            XCTAssertTrue(AboutContent.unreviewedKeys(for: reviewed, isDebugBuild: true).isEmpty)
        }

        for machine in [Lang.zhHant, Lang.zhHans, Lang.ko] {
            XCTAssertTrue(Str.hasMachineTranslations(machine), "Q8 disclosure must appear for \(machine)")
            let config = AboutContent.menuSections(isDebugBuild: false, lang: machine)
            XCTAssertTrue(config.showMachineTranslationDisclosure)
            #if DEBUG
            let debugKeys = AboutContent.unreviewedKeys(for: machine, isDebugBuild: true)
            XCTAssertFalse(debugKeys.isEmpty, "expected unreviewed keys in debug for \(machine)")
            #endif
        }
    }

    func testBundledLegalTutorialAndLicenceContentResolvesNonEmptyForAllFiveLanguages() throws {
        let licences = AboutContent.loadLicences()
        XCTAssertGreaterThanOrEqual(licences.count, 10, "expected bundled licences.json entries")
        for entry in licences {
            XCTAssertFalse(entry.name.isBlank, "licence name blank")
            XCTAssertFalse(entry.license.isBlank, "licence SPDX blank for \(entry.name)")
        }

        let sampleStation = try KnzJSON.decode(PackageInfo.self, packageInfoJSON)

        for lang in Lang.allCases {
            for kind in LegalDocumentKind.allCases {
                let doc = AboutContent.legalDocument(kind, lang: lang)
                XCTAssertFalse(doc.title.isBlank, "\(kind) title blank for \(lang)")
                XCTAssertFalse(doc.badge.isBlank, "\(kind) badge blank for \(lang)")
                XCTAssertFalse(doc.body.isBlank, "\(kind) body blank for \(lang)")
            }

            let cards = AboutContent.tutorialCards(lang: lang)
            XCTAssertEqual(cards.count, 4, "expected 4 tutorial cards for \(lang)")
            for card in cards {
                XCTAssertFalse(card.title.isBlank, "card \(card.id) title blank for \(lang)")
                XCTAssertFalse(card.body.isBlank, "card \(card.id) body blank for \(lang)")
                XCTAssertFalse(card.placeholderCaption.isBlank, "card \(card.id) caption blank for \(lang)")
            }

            let loadedVersion = AboutContent.contentVersionText(station: sampleStation, lang: lang)
            XCTAssertTrue(loadedVersion.contains("1.2"))
            XCTAssertTrue(loadedVersion.contains("1"))
            XCTAssertFalse(loadedVersion.contains("{"))

            let unloadedVersion = AboutContent.contentVersionText(station: nil, lang: lang)
            XCTAssertFalse(unloadedVersion.isBlank)
        }
    }
}
