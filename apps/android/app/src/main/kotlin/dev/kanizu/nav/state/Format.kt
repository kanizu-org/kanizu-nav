package dev.kanizu.nav.state

import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.RoutePlan
import dev.kanizu.nav.i18n.Str
import java.util.Calendar
import kotlin.math.max
import kotlin.math.roundToInt

/** Numbers as the web prototype prints them (`domain/format.ts`, `NavSheet.tsx`). */
object Format {
    fun metres(m: Double): String = if (m < 1000) "${max(0, m.roundToInt())} m" else "%.1f km".format(m / 1000)

    /** Whole minutes, at least one; under a minute is "< 1 min". */
    fun minutes(s: Double, lang: Lang): String {
        if (s < 60) return Str.lessThanMin.get(lang)
        val m = max(1, (s / 60).roundToInt())
        return Str.formatMinutes(m).get(lang)
    }

    /** The HUD's lead line: "残り 3分" / "3 min" / "剩餘 3 分鐘" / "剩余 3 分钟" / "남은 시간 3분". */
    fun remaining(s: Double, lang: Lang): String = when {
        s < 60 -> minutes(s, lang)
        else -> Str.formatRemaining(minutes(s, lang)).get(lang)
    }

    /** "12:34 着" / "arrive 12:34" / "12:34 抵達" / "12:34 到达" / "12:34 도착", `remainingS` from [nowMs]. */
    fun arrival(nowMs: Long, remainingS: Double, lang: Lang): String {
        val c = Calendar.getInstance().apply { timeInMillis = nowMs + (remainingS * 1000).toLong() }
        val hhmm = "%d:%02d".format(c.get(Calendar.HOUR_OF_DAY), c.get(Calendar.MINUTE))
        return Str.formatArrival(hhmm).get(lang)
    }

    /** Collapsed floor progression such as "1F → B2F", or null when no known floor names exist. */
    fun floorSpan(levelIds: List<String>, floorName: (String?) -> String): String? {
        val names = mutableListOf<String>()
        for (id in levelIds) {
            val short = floorName(id).trim()
            if (short.isEmpty() || short == "—") continue
            if (names.lastOrNull() != short) names += short
        }
        return if (names.isEmpty()) null else names.joinToString(" → ")
    }

    /** Gate passage note when a route crosses one or more ticket gates; null when zero. */
    fun gateNote(gates: Int, lang: Lang): String? = when {
        gates <= 0 -> null
        gates == 1 -> Str.formatGateOne.get(lang)
        else -> Str.formatGateMany(gates).get(lang)
    }

    /** Preview summary line: floors, walking time, distance, and optional gate note. */
    fun routeSummary(plan: RoutePlan, floorName: (String?) -> String, lang: Lang): String {
        val summary = plan.guidance?.summary
        val levelIds = summary?.levelIds?.takeIf { it.isNotEmpty() }
            ?: plan.guidance?.steps?.mapNotNull { it.levelId }.orEmpty()
        val durationS = summary?.durationS ?: plan.durationS
        val distanceM = summary?.distanceM ?: plan.distanceM
        val gates = summary?.gates ?: 0
        return listOfNotNull(
            floorSpan(levelIds, floorName),
            minutes(durationS, lang),
            metres(distanceM),
            gateNote(gates, lang),
        ).joinToString(" · ")
    }
}
