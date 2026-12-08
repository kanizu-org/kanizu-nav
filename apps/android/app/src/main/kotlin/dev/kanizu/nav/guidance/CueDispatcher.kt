package dev.kanizu.nav.guidance

import dev.kanizu.nav.core.NavCue

enum class AnnouncePriority { POLITE, ASSERTIVE }

data class CueAction(
    val speak: Boolean,
    val text: String,
    val lang: String,
    val haptic: String?,
    val announce: AnnouncePriority? = null,
)

enum class VoicePreference { OFF, ALERTS, FULL, AUTO }

class CueDispatcher {
    private val seen = mutableSetOf<Long>()

    fun reset() { seen.clear() }

    fun dispatch(
        cues: List<NavCue>,
        progressM: Double,
        voicePref: VoicePreference,
        isHeadphones: Boolean,
        prepareTick: Boolean = false,
        screenReaderActive: Boolean = false,
    ): List<CueAction> {
        val effectiveMode = if (screenReaderActive && voicePref == VoicePreference.AUTO) {
            "full"
        } else {
            resolveVoiceMode(voicePref, isHeadphones)
        }
        val actions = mutableListOf<CueAction>()
        for (cue in cues) {
            if (!seen.add(cue.cueSeq)) continue
            if (cue.expiresAtM != null && progressM > cue.expiresAtM) continue

            val shouldSpeak = when (effectiveMode) {
                "mute" -> false
                "alerts" -> cue.voiceLevel == "alerts"
                "full" -> true
                else -> false
            }

            val hasContent = shouldSpeak && cue.spoken != null
            val speak = hasContent && !screenReaderActive
            val announce = if (hasContent && screenReaderActive) announcePriority(cue.kind) else null
            actions.add(CueAction(
                speak = speak,
                text = cue.spoken?.text ?: "",
                lang = cue.spoken?.lang ?: "ja",
                haptic = resolveEffectiveHaptic(cue, prepareTick),
                announce = announce,
            ))
        }
        return actions
    }

    companion object {
        private val ASSERTIVE_CUE_KINDS = setOf(
            "act",
            "off_route",
            "wrong_floor",
            "wrong_way",
            "wrong_stop",
            "arrived",
            "step_free_blocked",
        )

        fun announcePriority(cueKind: String): AnnouncePriority =
            if (cueKind in ASSERTIVE_CUE_KINDS) AnnouncePriority.ASSERTIVE else AnnouncePriority.POLITE

        fun resolveVoiceMode(
            pref: VoicePreference,
            isHeadphones: Boolean,
        ): String = when (pref) {
            VoicePreference.OFF -> "mute"
            VoicePreference.ALERTS -> "alerts"
            VoicePreference.FULL -> "full"
            VoicePreference.AUTO -> if (isHeadphones) "alerts" else "mute"
        }

        fun resolveEffectiveHaptic(cue: NavCue, prepareTick: Boolean): String? =
            if (cue.kind == "prepare") {
                if (prepareTick) cue.haptic ?: "tick" else null
            } else {
                cue.haptic
            }

        val BCP47_MAP = mapOf(
            "ja" to "ja-JP",
            "en" to "en-US",
            "zh-Hant" to "zh-TW",
            "zh-Hans" to "zh-CN",
            "ko" to "ko-KR",
        )

        fun voiceLocale(lang: String): java.util.Locale {
            val tag = BCP47_MAP[lang] ?: lang
            return java.util.Locale.forLanguageTag(tag)
        }
    }
}
