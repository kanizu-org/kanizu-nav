package dev.kanizu.nav.state

import dev.kanizu.nav.BuildConfig
import dev.kanizu.nav.core.L10n
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.LockerBays
import dev.kanizu.nav.core.Poi

enum class LockerBaySize(val code: String, val label: L10n) {
    Small("S", L10n(ja = "小型", en = "Small", zhHant = "小型", zhHans = "小型", ko = "소형")),
    Medium("M", L10n(ja = "中型", en = "Medium", zhHant = "中型", zhHans = "中型", ko = "중형")),
    Large("L", L10n(ja = "大型", en = "Large", zhHant = "大型", zhHans = "大型", ko = "대형")),
}

/** Simulated availability. Debug builds only, and always shown under [LockerBaysContent.demoData]. */
enum class DemoAvailability(val label: L10n) {
    Available(L10n(ja = "空きあり", en = "Available", zhHant = "有空位", zhHans = "有空位", ko = "이용 가능")),
    Few(L10n(ja = "残りわずか", en = "Few left", zhHant = "所剩不多", zhHans = "所剩不多", ko = "잔여 적음")),
    Full(L10n(ja = "空きなし", en = "Full", zhHant = "已滿", zhHans = "已满", ko = "만실")),
}

/** One size the bank has: its bay count, and in debug builds a simulated availability. */
data class LockerBayRow(val size: LockerBaySize, val bays: Int, val demoAvailability: DemoAvailability?)

data class LockerBaysBlock(val rows: List<LockerBayRow>, val total: Int)

/**
 * The Place Detail locker block. Bay counts are package facts; the package carries no
 * availability, so a release build shows none. Labels live here rather than in
 * `i18n/strings.json`, five languages each.
 */
object LockerBaysContent {
    val title = L10n(ja = "ロッカー台数", en = "Locker bays", zhHant = "寄物櫃組數", zhHans = "寄存柜组数", ko = "물품보관함 수")
    val demoData = L10n(ja = "デモデータ", en = "Demo data", zhHant = "示範資料", zhHans = "演示数据", ko = "데모 데이터")

    fun bays(count: Int, lang: Lang): String = when (lang) {
        Lang.Ja -> "${count}台"
        Lang.En -> if (count == 1) "1 bay" else "$count bays"
        Lang.ZhHant -> "$count 組"
        Lang.ZhHans -> "$count 组"
        Lang.Ko -> "${count}대"
    }

    fun totalBays(count: Int, lang: Lang): String = when (lang) {
        Lang.Ja -> "合計 ${count}台"
        Lang.En -> if (count == 1) "1 bay in total" else "$count bays in total"
        Lang.ZhHant -> "共 $count 組"
        Lang.ZhHans -> "共 $count 组"
        Lang.Ko -> "총 ${count}대"
    }

    /** Null when the POI has no bays. Sizes without a bay are left out. */
    fun block(poi: Poi, isDebugBuild: Boolean = BuildConfig.DEBUG): LockerBaysBlock? {
        val bays: LockerBays = poi.lockerBays?.takeIf { it.total > 0 } ?: return null
        val rows = listOf(LockerBaySize.Small to bays.small, LockerBaySize.Medium to bays.medium, LockerBaySize.Large to bays.large)
            .filter { (_, count) -> count > 0 }
            // `BuildConfig.DEBUG` is a compile-time constant: R8 drops the generator from a release build.
            .map { (size, count) -> LockerBayRow(size, count, if (isDebugBuild && BuildConfig.DEBUG) demoAvailability(poi.poiId, size) else null) }
        return LockerBaysBlock(rows, bays.total)
    }

    /** Stable per POI and size (FNV-1a), so a demo shows the same state every time. */
    private fun demoAvailability(poiId: String, size: LockerBaySize): DemoAvailability {
        var hash = 0x811c9dc5.toInt()
        for (ch in "$poiId:${size.code}") {
            hash = (hash xor ch.code) * 0x01000193
        }
        return DemoAvailability.entries[Integer.remainderUnsigned(hash, DemoAvailability.entries.size)]
    }
}
