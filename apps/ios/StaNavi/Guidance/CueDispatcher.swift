import Foundation

enum AnnouncePriority: Equatable {
    case polite
    case assertive
}

struct CueAction: Equatable {
    let speak: Bool
    let text: String
    let lang: String
    let haptic: String?
    let announce: AnnouncePriority?

    init(
        speak: Bool,
        text: String,
        lang: String,
        haptic: String?,
        announce: AnnouncePriority? = nil
    ) {
        self.speak = speak
        self.text = text
        self.lang = lang
        self.haptic = haptic
        self.announce = announce
    }
}

enum VoicePreference: String, CaseIterable, Hashable {
    case auto, off, alerts, full

    var label: L10n {
        switch self {
        case .auto: return Str.voiceAuto
        case .off: return Str.voiceOff
        case .alerts: return Str.voiceAlerts
        case .full: return Str.voiceFull
        }
    }
}

final class CueDispatcher {
    private var seen = Set<Int64>()

    private static let assertiveCueKinds: Set<String> = [
        "act",
        "off_route",
        "wrong_floor",
        "wrong_way",
        "wrong_stop",
        "arrived",
        "step_free_blocked",
    ]

    static func announcePriority(for kind: String) -> AnnouncePriority {
        assertiveCueKinds.contains(kind) ? .assertive : .polite
    }

    func reset() {
        seen.removeAll()
    }

    func dispatch(
        cues: [NavCue],
        progressM: Double,
        voicePref: VoicePreference,
        isHeadphones: Bool,
        prepareTick: Bool = false,
        screenReaderActive: Bool = false
    ) -> [CueAction] {
        let effectiveMode: String
        if screenReaderActive && voicePref == .auto {
            effectiveMode = "full"
        } else {
            effectiveMode = Self.resolveVoiceMode(pref: voicePref, isHeadphones: isHeadphones)
        }
        var actions: [CueAction] = []

        for cue in cues {
            guard seen.insert(cue.cueSeq).inserted else { continue }
            if let exp = cue.expiresAtM, progressM > exp { continue }

            let shouldSpeak: Bool
            switch effectiveMode {
            case "mute": shouldSpeak = false
            case "alerts": shouldSpeak = cue.voiceLevel == "alerts"
            case "full": shouldSpeak = true
            default: shouldSpeak = false
            }

            let hasContent = shouldSpeak && cue.spoken != nil
            let speak = hasContent && !screenReaderActive
            let announce: AnnouncePriority? = (hasContent && screenReaderActive) ? Self.announcePriority(for: cue.kind) : nil
            actions.append(CueAction(
                speak: speak,
                text: cue.spoken?.text ?? "",
                lang: cue.spoken?.lang ?? "ja",
                haptic: Self.resolveEffectiveHaptic(cue, prepareTick: prepareTick),
                announce: announce
            ))
        }

        return actions
    }

    static func resolveVoiceMode(pref: VoicePreference, isHeadphones: Bool) -> String {
        switch pref {
        case .off: return "mute"
        case .alerts: return "alerts"
        case .full: return "full"
        case .auto: return isHeadphones ? "alerts" : "mute"
        }
    }

    static func resolveEffectiveHaptic(_ cue: NavCue, prepareTick: Bool) -> String? {
        if cue.kind == "prepare" {
            return prepareTick ? (cue.haptic ?? "tick") : nil
        }
        return cue.haptic
    }

    static let bcp47Map: [String: String] = [
        "ja": "ja-JP",
        "en": "en-US",
        "zh-Hant": "zh-TW",
        "zh-Hans": "zh-CN",
        "ko": "ko-KR",
    ]

    static func voiceLocale(_ lang: String) -> String {
        bcp47Map[lang] ?? lang
    }
}
