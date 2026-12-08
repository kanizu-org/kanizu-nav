import Accessibility
import AVFoundation
import SwiftUI
import UIKit

@MainActor
final class GuidanceSpeaker: NSObject, AVSpeechSynthesizerDelegate {
    private let synthesizer = AVSpeechSynthesizer()
    private var audioSessionConfigured = false
    private var activeUtterance: AVSpeechUtterance?
    private var activeUtteranceId: ObjectIdentifier?

    override init() {
        super.init()
        synthesizer.delegate = self
    }

    var isVoiceOverRunning: Bool {
        UIAccessibility.isVoiceOverRunning
    }

    func speak(_ text: String, lang: String) {
        if isVoiceOverRunning {
            announce(text, lang: lang, priority: .assertive)
            return
        }
        guard let voice = Self.resolveVoice(for: lang) else { return }

        configureAudioSession()
        let utterance = AVSpeechUtterance(string: text)
        utterance.voice = voice
        utterance.rate = AVSpeechUtteranceDefaultSpeechRate

        let nextId = ObjectIdentifier(utterance)
        activeUtterance = utterance
        activeUtteranceId = nextId

        if synthesizer.isSpeaking {
            synthesizer.stopSpeaking(at: .immediate)
        }
        synthesizer.speak(utterance)
    }

    /// Posts a VoiceOver accessibility announcement with priority instead of AVSpeechSynthesizer TTS.
    func announce(_ text: String, lang: String, priority: AnnouncePriority) {
        guard !text.isEmpty else { return }
        var attributed = AttributedString(text)
        if priority == .assertive {
            attributed.accessibilitySpeechAnnouncementPriority = .high
        } else {
            attributed.accessibilitySpeechAnnouncementPriority = .default
        }
        AccessibilityNotification.Announcement(attributed).post()
    }

    func cancel() {
        activeUtterance = nil
        activeUtteranceId = nil
        if synthesizer.isSpeaking {
            synthesizer.stopSpeaking(at: .immediate)
        }
        deactivateAudioSession()
    }

    nonisolated static func isHeadphonesConnected() -> Bool {
        let route = AVAudioSession.sharedInstance().currentRoute
        return route.outputs.contains { output in
            output.portType == .headphones ||
            output.portType == .bluetoothA2DP ||
            output.portType == .bluetoothLE ||
            output.portType == .bluetoothHFP ||
            output.portType == .usbAudio
        }
    }

    /// Ordered BCP-47 exact-lookup candidates for cross-language TTS fallback.
    nonisolated static func voiceFallbackCandidates(for lang: String) -> [String] {
        let primary = CueDispatcher.voiceLocale(lang)
        switch lang {
        case "zh-Hant":
            return [primary, "zh-HK", "zh-Hant"]
        case "zh-Hans":
            return [primary, "zh-SG", "zh-Hans"]
        case "en":
            return [primary, "en-GB"]
        case "ja":
            return [primary]
        case "ko":
            return [primary]
        default:
            return primary == lang ? [primary] : [primary, lang]
        }
    }

    /// Ordered lowercase language prefixes matched against installed `AVSpeechSynthesisVoice`s.
    nonisolated static func voiceFallbackPrefixes(for lang: String) -> [String] {
        switch lang {
        case "zh-Hant":
            return ["zh-hant", "zh-tw", "zh-hk", "zh"]
        case "zh-Hans":
            return ["zh-hans", "zh-cn", "zh-sg", "zh"]
        case "ja":
            return ["ja"]
        case "ko":
            return ["ko"]
        case "en":
            return ["en"]
        default:
            let base = lang.lowercased().split(separator: "-").first.map(String.init) ?? lang.lowercased()
            return base.isEmpty ? [] : [base]
        }
    }

    nonisolated static func resolveVoice(for lang: Lang) -> AVSpeechSynthesisVoice? {
        resolveVoice(for: lang.bcp47)
    }

    nonisolated static func resolveVoice(
        for lang: String,
        availableVoices: [AVSpeechSynthesisVoice] = AVSpeechSynthesisVoice.speechVoices(),
        exactLookup: (String) -> AVSpeechSynthesisVoice? = { AVSpeechSynthesisVoice(language: $0) }
    ) -> AVSpeechSynthesisVoice? {
        for tag in voiceFallbackCandidates(for: lang) {
            if let voice = exactLookup(tag) {
                return voice
            }
        }
        let prefixes = voiceFallbackPrefixes(for: lang)
        for prefix in prefixes {
            if let matched = availableVoices.first(where: { voice in
                let normalized = voice.language.lowercased()
                return normalized == prefix || normalized.hasPrefix(prefix + "-")
            }) {
                return matched
            }
        }
        return nil
    }

    private func configureAudioSession() {
        guard !audioSessionConfigured else { return }
        do {
            try AVAudioSession.sharedInstance().setCategory(
                .playback,
                mode: .voicePrompt,
                options: [.duckOthers, .interruptSpokenAudioAndMixWithOthers]
            )
            try AVAudioSession.sharedInstance().setActive(true)
            audioSessionConfigured = true
        } catch {
            // Audio session setup failed — TTS will be silent
        }
    }

    private func deactivateAudioSession() {
        guard audioSessionConfigured else { return }
        do {
            try AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        } catch {
            // Not critical
        }
        audioSessionConfigured = false
    }

    private func handleUtteranceEnded(_ finishedId: ObjectIdentifier) {
        guard activeUtteranceId == finishedId else { return }
        activeUtterance = nil
        activeUtteranceId = nil
        if !synthesizer.isSpeaking {
            deactivateAudioSession()
        }
    }

    // MARK: - AVSpeechSynthesizerDelegate

    nonisolated func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didFinish utterance: AVSpeechUtterance) {
        let finishedId = ObjectIdentifier(utterance)
        Task { @MainActor [weak self] in
            self?.handleUtteranceEnded(finishedId)
        }
    }

    nonisolated func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didCancel utterance: AVSpeechUtterance) {
        let cancelledId = ObjectIdentifier(utterance)
        Task { @MainActor [weak self] in
            self?.handleUtteranceEnded(cancelledId)
        }
    }
}
