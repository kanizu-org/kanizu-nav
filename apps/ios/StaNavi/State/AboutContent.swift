import Foundation

enum LegalDocumentKind: String, CaseIterable, Identifiable {
    case terms
    case privacy
    case contact

    var id: String { rawValue }
}

struct LegalDocument: Equatable {
    let kind: LegalDocumentKind
    let title: String
    let badge: String
    let body: String
}

struct TutorialCardData: Equatable, Identifiable {
    let id: Int
    let title: String
    let body: String
    let placeholderCaption: String
    let systemImage: String
}

struct LicenceEntry: Decodable, Equatable, Identifiable {
    let name: String
    let license: String
    let category: String
    let notice: String

    var id: String { name }

    enum CodingKeys: String, CodingKey {
        case name, license, category, notice
    }

    init(name: String, license: String, category: String = "", notice: String = "") {
        self.name = name
        self.license = license
        self.category = category
        self.notice = notice
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        name = try c.value(.name, or: "")
        license = try c.value(.license, or: "")
        category = try c.value(.category, or: "")
        notice = try c.value(.notice, or: "")
    }
}

private struct LicenceCatalog: Decodable {
    let schema: String
    let entries: [LicenceEntry]

    enum CodingKeys: String, CodingKey {
        case schema, entries
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        schema = try c.value(.schema, or: "")
        entries = try c.value(.entries, or: [])
    }
}

enum MenuSectionId: Equatable, Hashable {
    case language
    case stations
    case guidance
    case about
    case developer
}

struct MenuSectionsConfig: Equatable {
    let sections: [MenuSectionId]
    let showDeveloper: Bool
    let showMachineTranslationDisclosure: Bool
}

private final class AboutBundleToken {}

/// Pure, offline data resolver for About/Legal documents, onboarding tutorial cards,
/// bundled licence attributions, and debug-only Developer menu gating.
enum AboutContent {
    static var isCurrentBuildDebug: Bool {
        #if DEBUG
        return true
        #else
        return false
        #endif
    }

    static func menuSections(isDebugBuild: Bool = isCurrentBuildDebug, lang: Lang) -> MenuSectionsConfig {
        var sections: [MenuSectionId] = [.language, .stations, .guidance, .about]
        if isDebugBuild {
            sections.append(.developer)
        }
        return MenuSectionsConfig(
            sections: sections,
            showDeveloper: isDebugBuild,
            showMachineTranslationDisclosure: Str.hasMachineTranslations(lang)
        )
    }

    static func legalDocument(_ kind: LegalDocumentKind, lang: Lang) -> LegalDocument {
        let badge = Str.legalPlaceholderBadge.get(lang)
        switch kind {
        case .terms:
            return LegalDocument(
                kind: kind,
                title: Str.termsOfUse.get(lang),
                badge: badge,
                body: Str.termsPlaceholderBody.get(lang)
            )
        case .privacy:
            return LegalDocument(
                kind: kind,
                title: Str.privacyPolicy.get(lang),
                badge: badge,
                body: Str.privacyPlaceholderBody.get(lang)
            )
        case .contact:
            return LegalDocument(
                kind: kind,
                title: Str.contactFeedback.get(lang),
                badge: badge,
                body: Str.contactPlaceholderBody.get(lang)
            )
        }
    }

    static func tutorialCards(lang: Lang) -> [TutorialCardData] {
        let caption = Str.tutorialPlaceholderCaption.get(lang)
        return [
            TutorialCardData(
                id: 0,
                title: Str.tutorialCard1Title.get(lang),
                body: Str.tutorialCard1Body.get(lang),
                placeholderCaption: caption,
                systemImage: "square.3.layers.3d"
            ),
            TutorialCardData(
                id: 1,
                title: Str.tutorialCard2Title.get(lang),
                body: Str.tutorialCard2Body.get(lang),
                placeholderCaption: caption,
                systemImage: "figure.roll"
            ),
            TutorialCardData(
                id: 2,
                title: Str.tutorialCard3Title.get(lang),
                body: Str.tutorialCard3Body.get(lang),
                placeholderCaption: caption,
                systemImage: "arrow.triangle.turn.up.right.diamond"
            ),
            TutorialCardData(
                id: 3,
                title: Str.tutorialCard4Title.get(lang),
                body: Str.tutorialCard4Body.get(lang),
                placeholderCaption: caption,
                systemImage: "mappin.and.ellipse"
            ),
        ]
    }

    static func appVersionText(bundle: Bundle = .main) -> String {
        let shortVersion = bundle.infoDictionary?["CFBundleShortVersionString"] as? String ?? "0.1.0"
        let build = bundle.infoDictionary?["CFBundleVersion"] as? String ?? "1"
        return "\(shortVersion) (\(build))"
    }

    static func contentVersionText(station: PackageInfo?, lang: Lang) -> String {
        guard let station else {
            return Str.contentVersionUnloaded.get(lang)
        }
        let schema = station.schemaVersion.isBlank ? "1.0" : station.schemaVersion
        return Str.contentVersionFormat(schema, Int(station.generation)).get(lang)
    }

    static func unreviewedKeys(for lang: Lang, isDebugBuild: Bool = isCurrentBuildDebug) -> [String] {
        guard isDebugBuild else { return [] }
        return Str.unreviewedStringKeys
            .filter { $0.value.contains(lang) }
            .map { $0.key }
            .sorted()
    }

    static func loadLicences(bundle: Bundle = .main) -> [LicenceEntry] {
        let url = bundle.url(forResource: "licences", withExtension: "json")
            ?? Bundle(for: AboutBundleToken.self).url(forResource: "licences", withExtension: "json")
        guard let url,
              let data = try? Data(contentsOf: url),
              let catalog = try? JSONDecoder().decode(LicenceCatalog.self, from: data)
        else {
            return []
        }
        return catalog.entries
    }
}
