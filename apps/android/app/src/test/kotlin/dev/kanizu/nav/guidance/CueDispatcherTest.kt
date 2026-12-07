package dev.kanizu.nav.guidance

import dev.kanizu.nav.core.BannerText
import dev.kanizu.nav.core.NavCue
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class CueDispatcherTest {
    private fun makeCue(
        seq: Long,
        kind: String = "act",
        haptic: String? = "double",
        spoken: BannerText? = BannerText("Cue $seq", "ja"),
        voiceLevel: String = "alerts",
        expiresAtM: Double? = null,
    ) = NavCue(
        cueSeq = seq,
        kind = kind,
        haptic = haptic,
        spoken = spoken,
        voiceLevel = voiceLevel,
        expiresAtM = expiresAtM,
        timestampMs = System.currentTimeMillis(),
    )

    @Test
    fun dedup_by_cue_seq() {
        val d = CueDispatcher()
        val cue = makeCue(1)
        val r1 = d.dispatch(listOf(cue), 0.0, "full", VoicePreference.FULL, false)
        assertEquals(1, r1.size)
        val r2 = d.dispatch(listOf(cue), 0.0, "full", VoicePreference.FULL, false)
        assertEquals("duplicate cue_seq suppressed", 0, r2.size)
    }

    @Test
    fun expires_at_m_drops_stale() {
        val d = CueDispatcher()
        val cue = makeCue(10, expiresAtM = 50.0)
        val r = d.dispatch(listOf(cue), 60.0, "full", VoicePreference.FULL, false)
        assertEquals("expired cue dropped", 0, r.size)
    }

    @Test
    fun non_expired_cue_passes() {
        val d = CueDispatcher()
        val cue = makeCue(11, expiresAtM = 100.0)
        val r = d.dispatch(listOf(cue), 50.0, "full", VoicePreference.FULL, false)
        assertEquals(1, r.size)
        assertTrue(r[0].speak)
    }

    @Test
    fun mute_voice_produces_no_speech() {
        val d = CueDispatcher()
        val r = d.dispatch(listOf(makeCue(20)), 0.0, "mute", VoicePreference.OFF, false)
        assertEquals(1, r.size)
        assertFalse("muted should not speak", r[0].speak)
    }

    @Test
    fun full_level_cue_suppressed_in_alerts_mode() {
        val d = CueDispatcher()
        val cue = makeCue(30, voiceLevel = "full")
        val r = d.dispatch(listOf(cue), 0.0, "alerts", VoicePreference.ALERTS, false)
        assertEquals(1, r.size)
        assertFalse("full-level cue suppressed in alerts", r[0].speak)
    }

    @Test
    fun alert_cue_passes_in_alerts_mode() {
        val d = CueDispatcher()
        val cue = makeCue(31, voiceLevel = "alerts")
        val r = d.dispatch(listOf(cue), 0.0, "alerts", VoicePreference.ALERTS, false)
        assertEquals(1, r.size)
        assertTrue(r[0].speak)
    }

    @Test
    fun pref_off_overrides_rust_full() {
        val d = CueDispatcher()
        val r = d.dispatch(listOf(makeCue(40)), 0.0, "full", VoicePreference.OFF, false)
        assertEquals(1, r.size)
        assertFalse("pref=off overrides rust=full", r[0].speak)
    }

    @Test
    fun auto_speaker_mutes() {
        assertEquals("mute", CueDispatcher.resolveVoiceMode("mute", VoicePreference.AUTO, false))
    }

    @Test
    fun auto_headphones_alerts() {
        assertEquals("alerts", CueDispatcher.resolveVoiceMode("full", VoicePreference.AUTO, true))
    }

    @Test
    fun no_spoken_produces_no_speech() {
        val d = CueDispatcher()
        val cue = makeCue(50, spoken = null)
        val r = d.dispatch(listOf(cue), 0.0, "full", VoicePreference.FULL, false)
        assertEquals(1, r.size)
        assertFalse("no spoken text -> no speech", r[0].speak)
    }

    @Test
    fun reset_clears_seen() {
        val d = CueDispatcher()
        val cue = makeCue(60)
        d.dispatch(listOf(cue), 0.0, "full", VoicePreference.FULL, false)
        d.reset()
        val r = d.dispatch(listOf(cue), 0.0, "full", VoicePreference.FULL, false)
        assertEquals("after reset, same cue_seq fires again", 1, r.size)
        assertTrue(r[0].speak)
    }

    @Test
    fun step_free_blocked_passes_in_alerts() {
        val d = CueDispatcher()
        val cue = makeCue(70, kind = "step_free_blocked", haptic = "step_free_blocked", voiceLevel = "alerts")
        val r = d.dispatch(listOf(cue), 0.0, "alerts", VoicePreference.ALERTS, false)
        assertEquals(1, r.size)
        assertTrue(r[0].speak)
        assertEquals("step_free_blocked", r[0].haptic)
    }

    @Test
    fun bcp47_locale_mapping() {
        assertEquals(java.util.Locale.forLanguageTag("ja-JP"), CueDispatcher.voiceLocale("ja"))
        assertEquals(java.util.Locale.forLanguageTag("en-US"), CueDispatcher.voiceLocale("en"))
        assertEquals(java.util.Locale.forLanguageTag("zh-TW"), CueDispatcher.voiceLocale("zh-Hant"))
        assertEquals(java.util.Locale.forLanguageTag("zh-CN"), CueDispatcher.voiceLocale("zh-Hans"))
        assertEquals(java.util.Locale.forLanguageTag("ko-KR"), CueDispatcher.voiceLocale("ko"))
    }

    @Test
    fun prepare_tick_haptic_included() {
        val d = CueDispatcher()
        val cue = makeCue(80, kind = "prepare", haptic = "tick")
        val r = d.dispatch(listOf(cue), 0.0, "full", VoicePreference.FULL, false)
        assertEquals(1, r.size)
        assertEquals("tick", r[0].haptic)
    }
}
