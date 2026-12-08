package dev.kanizu.nav.guidance

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.os.Build
import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
import android.view.accessibility.AccessibilityManager
import java.util.Locale

class GuidanceSpeaker(context: Context) {
    private val appContext = context.applicationContext
    private var tts: TextToSpeech? = null
    @Volatile private var ready = false
    private val audioManager = appContext.getSystemService(Context.AUDIO_SERVICE) as AudioManager
    private val focusLock = Any()
    private val navAudioAttributes: AudioAttributes = AudioAttributes.Builder()
        .setUsage(AudioAttributes.USAGE_ASSISTANCE_NAVIGATION_GUIDANCE)
        .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
        .build()
    private var focusRequest: AudioFocusRequest? = null
    private var utteranceSeq = 0L
    private var activeUtteranceId: String? = null

    init {
        tts = TextToSpeech(appContext) { status ->
            ready = status == TextToSpeech.SUCCESS
            if (ready) {
                tts?.setAudioAttributes(navAudioAttributes)
            }
        }
        tts?.setAudioAttributes(navAudioAttributes)
        tts?.setOnUtteranceProgressListener(object : UtteranceProgressListener() {
            override fun onStart(utteranceId: String?) {}
            override fun onDone(utteranceId: String?) {
                releaseAudioFocusIfCurrent(utteranceId)
            }
            @Deprecated("Deprecated in Java")
            override fun onError(utteranceId: String?) {
                releaseAudioFocusIfCurrent(utteranceId)
            }
            override fun onError(utteranceId: String?, errorCode: Int) {
                releaseAudioFocusIfCurrent(utteranceId)
            }
            override fun onStop(utteranceId: String?, interrupted: Boolean) {
                releaseAudioFocusIfCurrent(utteranceId)
            }
        })
    }

    fun speak(text: String, lang: String) {
        if (!ready) return
        if (isScreenReaderActive(appContext)) return
        val engine = tts ?: return
        val locale = resolveAvailableLocale(lang) { candidate ->
            engine.isLanguageAvailable(candidate)
        } ?: return

        val id: String
        synchronized(focusLock) {
            id = "cue_${++utteranceSeq}"
            activeUtteranceId = id
            if (focusRequest == null) {
                requestAudioFocusLocked()
            }
        }
        engine.language = locale
        val result = engine.speak(text, TextToSpeech.QUEUE_FLUSH, null, id)
        if (result != TextToSpeech.SUCCESS) {
            releaseAudioFocusIfCurrent(id)
        }
    }

    fun cancel() {
        synchronized(focusLock) {
            activeUtteranceId = null
            releaseAudioFocusLocked()
        }
        tts?.stop()
    }

    fun shutdown() {
        cancel()
        tts?.shutdown()
        tts = null
        ready = false
    }

    private fun requestAudioFocusLocked() {
        val request = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK)
            .setAudioAttributes(navAudioAttributes)
            .build()
        focusRequest = request
        audioManager.requestAudioFocus(request)
    }

    private fun releaseAudioFocusIfCurrent(utteranceId: String?) {
        synchronized(focusLock) {
            if (utteranceId == null || utteranceId != activeUtteranceId) return
            activeUtteranceId = null
            releaseAudioFocusLocked()
        }
    }

    private fun releaseAudioFocusLocked() {
        focusRequest?.let { audioManager.abandonAudioFocusRequest(it) }
        focusRequest = null
    }

    companion object {
        fun isHeadphonesConnected(context: Context): Boolean {
            val am = context.getSystemService(Context.AUDIO_SERVICE) as AudioManager
            val devices = am.getDevices(AudioManager.GET_DEVICES_OUTPUTS)
            val bleHeadsetType = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                AudioDeviceInfo.TYPE_BLE_HEADSET
            } else {
                -1
            }
            return devices.any { d -> isHeadphoneDeviceType(d.type, bleHeadsetType) }
        }

        internal fun isHeadphoneDeviceType(type: Int, bleHeadsetType: Int = -1): Boolean =
            when (type) {
                AudioDeviceInfo.TYPE_WIRED_HEADPHONES,
                AudioDeviceInfo.TYPE_WIRED_HEADSET,
                AudioDeviceInfo.TYPE_BLUETOOTH_A2DP,
                AudioDeviceInfo.TYPE_BLUETOOTH_SCO,
                AudioDeviceInfo.TYPE_USB_HEADSET,
                AudioDeviceInfo.TYPE_HEARING_AID -> true
                else -> bleHeadsetType >= 0 && type == bleHeadsetType
            }

        fun isScreenReaderActive(context: Context): Boolean {
            val am = context.getSystemService(Context.ACCESSIBILITY_SERVICE) as? AccessibilityManager ?: return false
            return am.isEnabled && am.isTouchExplorationEnabled
        }

        internal fun localeFallbackChain(lang: String): List<Locale> {
            val primary = CueDispatcher.voiceLocale(lang)
            val candidates = when (lang) {
                "zh-Hant" -> listOf(
                    primary,
                    Locale.forLanguageTag("zh-HK"),
                    Locale.TRADITIONAL_CHINESE,
                    Locale.forLanguageTag("zh"),
                )
                "zh-Hans" -> listOf(
                    primary,
                    Locale.SIMPLIFIED_CHINESE,
                    Locale.forLanguageTag("zh"),
                )
                "ja" -> listOf(primary, Locale.JAPANESE)
                "ko" -> listOf(primary, Locale.KOREAN)
                "en" -> listOf(primary, Locale.UK, Locale.ENGLISH)
                else -> listOf(primary, Locale.forLanguageTag(primary.language))
            }
            val unique = LinkedHashMap<String, Locale>()
            for (loc in candidates) {
                val key = loc.toLanguageTag()
                if (key.isNotBlank() && key != "und") {
                    unique.putIfAbsent(key, loc)
                }
            }
            return unique.values.toList()
        }

        internal fun resolveAvailableLocale(
            lang: String,
            availability: (Locale) -> Int,
        ): Locale? {
            for (candidate in localeFallbackChain(lang)) {
                if (availability(candidate) >= TextToSpeech.LANG_AVAILABLE) {
                    return candidate
                }
            }
            return null
        }
    }
}
