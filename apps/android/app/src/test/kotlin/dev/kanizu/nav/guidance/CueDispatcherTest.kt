package dev.kanizu.nav.guidance

import android.media.AudioDeviceInfo
import android.speech.tts.TextToSpeech
import dev.kanizu.nav.core.BannerText
import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.NavCue
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.state.FakeSession
import dev.kanizu.nav.state.GuidancePrefsStore
import dev.kanizu.nav.state.PACKAGE_INFO_JSON
import dev.kanizu.nav.state.POIS_JSON
import dev.kanizu.nav.state.RouteProfile
import dev.kanizu.nav.state.StationController
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.Locale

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
        val r1 = d.dispatch(listOf(cue), 0.0, VoicePreference.FULL, false)
        assertEquals(1, r1.size)
        val r2 = d.dispatch(listOf(cue), 0.0, VoicePreference.FULL, false)
        assertEquals("duplicate cue_seq suppressed", 0, r2.size)
    }

    @Test
    fun expires_at_m_drops_stale() {
        val d = CueDispatcher()
        val cue = makeCue(10, expiresAtM = 50.0)
        val r = d.dispatch(listOf(cue), 60.0, VoicePreference.FULL, false)
        assertEquals("expired cue dropped", 0, r.size)
    }

    @Test
    fun non_expired_cue_passes() {
        val d = CueDispatcher()
        val cue = makeCue(11, expiresAtM = 100.0)
        val r = d.dispatch(listOf(cue), 50.0, VoicePreference.FULL, false)
        assertEquals(1, r.size)
        assertTrue(r[0].speak)
    }

    @Test
    fun mute_voice_produces_no_speech() {
        val d = CueDispatcher()
        val r = d.dispatch(listOf(makeCue(20)), 0.0, VoicePreference.OFF, false)
        assertEquals(1, r.size)
        assertFalse("muted should not speak", r[0].speak)
    }

    @Test
    fun full_level_cue_suppressed_in_alerts_mode() {
        val d = CueDispatcher()
        val cue = makeCue(30, voiceLevel = "full")
        val r = d.dispatch(listOf(cue), 0.0, VoicePreference.ALERTS, false)
        assertEquals(1, r.size)
        assertFalse("full-level cue suppressed in alerts", r[0].speak)
    }

    @Test
    fun alert_cue_passes_in_alerts_mode() {
        val d = CueDispatcher()
        val cue = makeCue(31, voiceLevel = "alerts")
        val r = d.dispatch(listOf(cue), 0.0, VoicePreference.ALERTS, false)
        assertEquals(1, r.size)
        assertTrue(r[0].speak)
    }

    @Test
    fun auto_speaker_mutes() {
        assertEquals("mute", CueDispatcher.resolveVoiceMode(VoicePreference.AUTO, false))
    }

    @Test
    fun auto_headphones_alerts() {
        assertEquals("alerts", CueDispatcher.resolveVoiceMode(VoicePreference.AUTO, true))
    }

    @Test
    fun no_spoken_produces_no_speech() {
        val d = CueDispatcher()
        val cue = makeCue(50, spoken = null)
        val r = d.dispatch(listOf(cue), 0.0, VoicePreference.FULL, false)
        assertEquals(1, r.size)
        assertFalse("no spoken text -> no speech", r[0].speak)
    }

    @Test
    fun reset_clears_seen() {
        val d = CueDispatcher()
        val cue = makeCue(60)
        d.dispatch(listOf(cue), 0.0, VoicePreference.FULL, false)
        d.reset()
        val r = d.dispatch(listOf(cue), 0.0, VoicePreference.FULL, false)
        assertEquals("after reset, same cue_seq fires again", 1, r.size)
        assertTrue(r[0].speak)
    }

    @Test
    fun step_free_blocked_passes_in_alerts() {
        val d = CueDispatcher()
        val cue = makeCue(70, kind = "step_free_blocked", haptic = "step_free_blocked", voiceLevel = "alerts")
        val r = d.dispatch(listOf(cue), 0.0, VoicePreference.ALERTS, false)
        assertEquals(1, r.size)
        assertTrue(r[0].speak)
        assertEquals("step_free_blocked", r[0].haptic)
    }

    @Test
    fun bcp47_locale_mapping() {
        assertEquals(Locale.forLanguageTag("ja-JP"), CueDispatcher.voiceLocale("ja"))
        assertEquals(Locale.forLanguageTag("en-US"), CueDispatcher.voiceLocale("en"))
        assertEquals(Locale.forLanguageTag("zh-TW"), CueDispatcher.voiceLocale("zh-Hant"))
        assertEquals(Locale.forLanguageTag("zh-CN"), CueDispatcher.voiceLocale("zh-Hans"))
        assertEquals(Locale.forLanguageTag("ko-KR"), CueDispatcher.voiceLocale("ko"))
    }

    // ── B7: Prepare vs RouteUpdated / Imminent haptic contract ──────────

    @Test
    fun prepare_haptic_off_by_default_and_ticks_when_enabled() {
        // Real Rust knz-nav emits Prepare with haptic = null.
        val prepareCue = makeCue(80, kind = "prepare", haptic = null, voiceLevel = "full")

        val off = CueDispatcher().dispatch(listOf(prepareCue), 0.0, VoicePreference.FULL, false, prepareTick = false)
        assertEquals(1, off.size)
        assertNull("Prepare should not tick when prepareTick=false", off[0].haptic)

        val on = CueDispatcher().dispatch(listOf(prepareCue), 0.0, VoicePreference.FULL, false, prepareTick = true)
        assertEquals(1, on.size)
        assertEquals("Prepare should emit light tick when prepareTick=true", "tick", on[0].haptic)
    }

    @Test
    fun route_updated_always_keeps_tick_even_when_prepare_tick_disabled() {
        val routeUpdated = makeCue(81, kind = "route_updated", haptic = "tick", voiceLevel = "alerts")
        val r = CueDispatcher().dispatch(listOf(routeUpdated), 0.0, VoicePreference.ALERTS, false, prepareTick = false)
        assertEquals(1, r.size)
        assertEquals("RouteUpdated tick must NEVER be suppressed by prepareTick=false", "tick", r[0].haptic)
    }

    @Test
    fun imminent_keeps_tick_when_prepare_tick_disabled() {
        val imminent = makeCue(82, kind = "imminent", haptic = "tick", voiceLevel = "full")
        val r = CueDispatcher().dispatch(listOf(imminent), 0.0, VoicePreference.FULL, false, prepareTick = false)
        assertEquals(1, r.size)
        assertEquals("tick", r[0].haptic)
    }

    // ── B5: Headphone device classification (no BLE_SPEAKER, HEARING_AID yes) ──

    @Test
    fun headphone_device_classification_excludes_ble_speaker_and_includes_hearing_aid() {
        assertFalse("BLE speaker is a public speaker, not headphones", GuidanceSpeaker.isHeadphoneDeviceType(AudioDeviceInfo.TYPE_BLE_SPEAKER, bleHeadsetType = 26))
        assertTrue("Hearing aid is personal audio", GuidanceSpeaker.isHeadphoneDeviceType(AudioDeviceInfo.TYPE_HEARING_AID))
        assertTrue(GuidanceSpeaker.isHeadphoneDeviceType(AudioDeviceInfo.TYPE_WIRED_HEADPHONES))
        assertTrue(GuidanceSpeaker.isHeadphoneDeviceType(AudioDeviceInfo.TYPE_BLUETOOTH_A2DP))
        assertFalse("BLE headset gated off when API < 31", GuidanceSpeaker.isHeadphoneDeviceType(26, bleHeadsetType = -1))
        assertTrue("BLE headset enabled when API >= 31", GuidanceSpeaker.isHeadphoneDeviceType(26, bleHeadsetType = 26))
    }

    // ── B6: Graceful cross-language TTS fallback chain ──────────────────

    @Test
    fun zh_hant_falls_back_from_tw_to_hk_then_zh() {
        val hk = GuidanceSpeaker.resolveAvailableLocale("zh-Hant") { loc ->
            if (loc.toLanguageTag() == "zh-HK") TextToSpeech.LANG_AVAILABLE else TextToSpeech.LANG_NOT_SUPPORTED
        }
        assertEquals("zh-HK", hk?.toLanguageTag())

        val genericZh = GuidanceSpeaker.resolveAvailableLocale("zh-Hant") { loc ->
            if (loc.language == "zh" && loc.country.isEmpty()) TextToSpeech.LANG_AVAILABLE else TextToSpeech.LANG_NOT_SUPPORTED
        }
        assertEquals("zh", genericZh?.toLanguageTag())

        val missing = GuidanceSpeaker.resolveAvailableLocale("zh-Hant") { TextToSpeech.LANG_NOT_SUPPORTED }
        assertNull("Missing language should skip gracefully", missing)
    }

    @Test
    fun zh_hans_falls_back_from_cn_to_zh() {
        val genericZh = GuidanceSpeaker.resolveAvailableLocale("zh-Hans") { loc ->
            if (loc.language == "zh" && loc.country.isEmpty()) TextToSpeech.LANG_AVAILABLE else TextToSpeech.LANG_NOT_SUPPORTED
        }
        assertEquals("zh", genericZh?.toLanguageTag())
    }

    // ── B2: StationController wired guidance, persistence, cancel & outage haptic ──

    @Test
    fun controller_wires_cues_persistence_cancel_and_step_free_blocked_haptic() {
        val session = FakeSession()
        val spoken = mutableListOf<Pair<String, String>>()
        val haptics = mutableListOf<String>()
        var cancels = 0
        var headphones = true

        val memoryPrefs = object : GuidancePrefsStore {
            var voice = VoicePreference.AUTO
            var hapticsOn = true
            var prepareOn = false
            override fun getVoicePref() = voice
            override fun setVoicePref(pref: VoicePreference) { voice = pref }
            override fun getHapticsEnabled() = hapticsOn
            override fun setHapticsEnabled(enabled: Boolean) { hapticsOn = enabled }
            override fun getPrepareHaptics() = prepareOn
            override fun setPrepareHaptics(enabled: Boolean) { prepareOn = enabled }
        }

        val controller = StationController(
            session = session,
            prefs = memoryPrefs,
            onSpeak = { text, lang -> spoken += text to lang },
            onCancelSpeech = { cancels++ },
            onHaptic = { haptics += it },
            isHeadphonesConnected = { headphones },
        )
        val info = KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON)
        val pois = KnzJson.decodeFromString<List<Poi>>(POIS_JSON)
        controller.load(info, pois, Lang.En)
        assertEquals("load resets guidance", 1, cancels)

        // Persistence setters
        controller.setVoicePref(VoicePreference.FULL)
        controller.setPrepareHaptics(true)
        assertEquals(VoicePreference.FULL, memoryPrefs.voice)
        assertTrue(memoryPrefs.prepareOn)

        // Emit Prepare (haptic=null) + RouteUpdated (haptic=tick) during startNav
        session.navStateOverrideJson = """
            {"seq":1,"fence":{"package_generation":1,"overlay_revision":0},"mode":"live",
             "phase":{"kind":"guiding","maneuver":1,"stage":"prepare"},"confidence":"high",
             "banner":{"glyph":"turn_right","countdown_m":20,"approximate":false,"primary":{"text":"Turn right","lang":"en"},"tone":"route","anchors":[]},
             "hud":{"remaining_m":50.0,"remaining_s":40.0,"progress":0.2,"floor_changes_left":0,"strip":[],"strip_at":0.2},
             "cues":[
               {"cue_seq":10,"kind":"prepare","spoken":{"text":"Prepare turn","lang":"en"},"voice_level":"full","timestamp_ms":1000},
               {"cue_seq":11,"kind":"route_updated","haptic":"tick","spoken":{"text":"Route updated","lang":"en"},"voice_level":"alerts","timestamp_ms":1001}
             ],
             "step_index":1,"step_count":4,"progress_m":10.0,"locale":"en","voice":"full"}
        """.trimIndent()

        val cafe = controller.state.value.pois.first { it.poiId == "poi-cafe" }
        controller.directions(cafe)
        controller.startNav()

        assertEquals(listOf("Prepare turn" to "en", "Route updated" to "en"), spoken)
        assertEquals(listOf("tick", "tick"), haptics)

        // Pause cancels speech
        val cancelsBeforePause = cancels
        controller.setPlaying(false)
        assertTrue("pausing cancels active speech", cancels > cancelsBeforePause)

        // Switching voicePref to OFF cancels speech
        val cancelsBeforeOff = cancels
        controller.setVoicePref(VoicePreference.OFF)
        assertTrue("voicePref=OFF cancels speech", cancels > cancelsBeforeOff)

        // StepFree outage refusal triggers distinct step_free_blocked haptic
        session.stepFreeRefused = true
        haptics.clear()
        controller.setNavOptions(profile = RouteProfile.StepFree)
        assertTrue("step_free_blocked haptic fired on outage refusal", haptics.contains("step_free_blocked"))

        // Ending navigation resets dispatcher & cancels speech
        val cancelsBeforeEnd = cancels
        controller.endNav()
        assertTrue("endNav cancels speech", cancels > cancelsBeforeEnd)
    }

    @Test
    fun screen_reader_mode_emits_exactly_one_announcement_per_cue_and_zero_tts() {
        val d = CueDispatcher()
        val urgentKinds = listOf("act", "off_route", "wrong_floor", "wrong_way", "wrong_stop", "arrived")
        val politeKinds = listOf("prepare", "imminent", "route_updated")
        var seq = 500L
        val cues = urgentKinds.map { kind ->
            makeCue(seq++, kind = kind, voiceLevel = "alerts")
        } + politeKinds.map { kind ->
            makeCue(seq++, kind = kind, voiceLevel = "full")
        }

        val actions = d.dispatch(
            cues = cues,
            progressM = 0.0,
            voicePref = VoicePreference.AUTO,
            isHeadphones = false,
            screenReaderActive = true,
        )

        assertEquals(cues.size, actions.size)
        assertEquals("0 TTS calls under screen reader", 0, actions.count { it.speak })
        assertEquals("1 announcement per cue under screen reader", cues.size, actions.count { it.announce != null })
        for (i in urgentKinds.indices) {
            assertEquals(AnnouncePriority.ASSERTIVE, actions[i].announce)
        }
        for (i in politeKinds.indices) {
            assertEquals(AnnouncePriority.POLITE, actions[urgentKinds.size + i].announce)
        }

        // Duplicate dispatch produces 0 additional announcements.
        val dup = d.dispatch(cues, 0.0, VoicePreference.AUTO, isHeadphones = false, screenReaderActive = true)
        assertTrue(dup.isEmpty())

        // Explicit mute (OFF) produces 0 TTS and 0 announcements.
        val muted = CueDispatcher().dispatch(
            listOf(makeCue(600L, kind = "act")),
            0.0,
            VoicePreference.OFF,
            isHeadphones = false,
            screenReaderActive = true,
        )
        assertEquals(1, muted.size)
        assertFalse(muted[0].speak)
        assertEquals(null, muted[0].announce)
    }
}
