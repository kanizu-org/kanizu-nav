package dev.kanizu.nav.state

import dev.kanizu.nav.core.Lang
import java.util.Calendar
import kotlin.math.max
import kotlin.math.roundToInt

/** Numbers as the web prototype prints them (`domain/format.ts`, `NavSheet.tsx`). */
object Format {
    fun metres(m: Double): String = if (m < 1000) "${max(0, m.roundToInt())} m" else "%.1f km".format(m / 1000)

    /** Whole minutes, at least one; under a minute is "< 1 min". */
    fun minutes(s: Double, lang: Lang): String {
        if (s < 60) return if (lang == Lang.Ja) "1分未満" else "< 1 min"
        val m = max(1, (s / 60).roundToInt())
        return if (lang == Lang.Ja) "${m}分" else "$m min"
    }

    /** The HUD's lead line: "残り 3分" / "3 min". */
    fun remaining(s: Double, lang: Lang): String = when {
        s < 60 -> minutes(s, lang)
        lang == Lang.Ja -> "残り ${minutes(s, lang)}"
        else -> minutes(s, lang)
    }

    /** "12:34 着" / "arrive 12:34", `remainingS` from [nowMs]. */
    fun arrival(nowMs: Long, remainingS: Double, lang: Lang): String {
        val c = Calendar.getInstance().apply { timeInMillis = nowMs + (remainingS * 1000).toLong() }
        val hhmm = "%d:%02d".format(c.get(Calendar.HOUR_OF_DAY), c.get(Calendar.MINUTE))
        return if (lang == Lang.Ja) "$hhmm 着" else "arrive $hhmm"
    }
}
