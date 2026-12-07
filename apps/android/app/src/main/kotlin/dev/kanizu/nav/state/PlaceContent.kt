package dev.kanizu.nav.state

import dev.kanizu.nav.core.L10n
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import java.io.File
import java.net.URI
import java.util.concurrent.atomic.AtomicLong

/**
 * Rich place content from a sideloaded sidecar `.zip` (`stores.json` + `images/…`).
 *
 * The core reads the archive and joins every record to the open package by exact `poi_id`
 * (`content.load_sidecar` / `content.summary`); this file only types what it returns and
 * decides which sections a place gets. Fields without data are absent, and nothing here
 * invents a placeholder.
 */

/** One `content.summary` record: text already resolved for the requested language. */
@Serializable
data class ContentRecord(
    @SerialName("poi_id") val poiId: String,
    val summary: String? = null,
    val description: String? = null,
    val hours: String? = null,
    @SerialName("hero_image") val heroImage: String? = null,
    val phone: String? = null,
    val url: String? = null,
    val badges: List<String> = emptyList(),
) {
    /** The badges the app knows, in display order. */
    val contentBadges: List<ContentBadge> get() = ContentBadge.entries.filter { it.wire in badges }

    /** What a `tel:` link dials (digits and `+`), or null when [phone] has no digit. */
    val dialablePhone: String? get() = dialable(phone)

    /** [url] when it parses as `https:` with a host, else null (`"https://"` is not a link). */
    val safeUrl: String? get() = safeHttpsUrl(url)

    companion object {
        fun dialable(phone: String?): String? = phone?.filter { it.isDigit() || it == '+' }?.takeIf { dial -> dial.any { it.isDigit() } }

        fun safeHttpsUrl(url: String?): String? = url?.trim()?.let { raw ->
            runCatching { URI(raw) }.getOrNull()?.takeIf { it.scheme.equals("https", ignoreCase = true) && !it.host.isNullOrEmpty() }?.let { raw }
        }
    }
}

@Serializable
data class ContentSummary(
    val loaded: Boolean = false,
    val matched: Int = 0,
    val unmatched: Int = 0,
    @SerialName("rejected_images") val rejectedImages: Int = 0,
    val records: List<ContentRecord> = emptyList(),
)

/** Service badges the core recognises, in display order (`knz_core::content::BADGES`). */
enum class ContentBadge(val wire: String, val label: L10n) {
    Wifi("wifi", L10n(ja = "Wi-Fi", en = "Wi-Fi", zhHant = "Wi-Fi", zhHans = "Wi-Fi", ko = "Wi-Fi")),
    IcCard("ic_card", L10n(ja = "交通系IC", en = "Transit IC", zhHant = "交通IC卡", zhHans = "交通IC卡", ko = "교통 IC카드")),
    Cashless("cashless", L10n(ja = "キャッシュレス", en = "Cashless", zhHant = "無現金支付", zhHans = "无现金支付", ko = "캐시리스")),
    TaxFree("tax_free", L10n(ja = "免税", en = "Tax-free", zhHant = "免稅", zhHans = "免税", ko = "면세")),
    Takeout("takeout", L10n(ja = "テイクアウト", en = "Takeout", zhHant = "外帶", zhHans = "外带", ko = "테이크아웃")),
    Seating("seating", L10n(ja = "席あり", en = "Seating", zhHant = "有座位", zhHans = "有座位", ko = "좌석 있음")),
    Power("power", L10n(ja = "電源あり", en = "Power outlets", zhHant = "有插座", zhHans = "有插座", ko = "콘센트")),
    Wheelchair("wheelchair", L10n(ja = "車いす可", en = "Wheelchair access", zhHant = "輪椅可通行", zhHans = "轮椅可通行", ko = "휠체어 이용 가능")),
    Stroller("stroller", L10n(ja = "ベビーカー可", en = "Stroller friendly", zhHant = "嬰兒車可通行", zhHans = "婴儿车可通行", ko = "유모차 이용 가능")),
}

/** Copy for the sidecar import, self-contained so the shared string table stays untouched. */
object PlaceContentStrings {
    val section = L10n(ja = "店舗情報", en = "Place content", zhHant = "店鋪資訊", zhHans = "店铺信息", ko = "매장 정보")
    val load = L10n(ja = "店舗情報 (.zip) を読み込む", en = "Load place content (.zip)", zhHant = "載入店鋪資訊 (.zip)", zhHans = "加载店铺信息 (.zip)", ko = "매장 정보(.zip) 불러오기")
    val failed = L10n(ja = "店舗情報を読み込めませんでした", en = "Could not load place content", zhHant = "無法載入店鋪資訊", zhHans = "无法加载店铺信息", ko = "매장 정보를 불러올 수 없습니다")
    val clear = L10n(ja = "店舗情報を外す", en = "Remove place content", zhHant = "移除店鋪資訊", zhHans = "移除店铺信息", ko = "매장 정보 제거")
    val hours = L10n(ja = "営業時間", en = "Hours", zhHant = "營業時間", zhHans = "营业时间", ko = "영업시간")
    val call = L10n(ja = "電話", en = "Call", zhHant = "電話", zhHans = "电话", ko = "전화")
    val website = L10n(ja = "ウェブサイト", en = "Website", zhHant = "網站", zhHans = "网站", ko = "웹사이트")

    /** "1 place with rich content" / "N places with rich content". */
    fun loaded(count: Int) = L10n(
        ja = "${count}件の店舗情報を読み込みました",
        en = if (count == 1) "1 place with rich content" else "$count places with rich content",
        zhHant = "$count 個地點已載入店鋪資訊",
        zhHans = "$count 个地点已加载店铺信息",
        ko = "${count}곳의 매장 정보를 불러왔습니다",
    )
}

/**
 * The sidecar joined to the station on show, by `poi_id`. [token] is new for every load,
 * clear and station: the key hero photos are cached under, so none outlives its sidecar.
 */
data class PlaceContent(
    val records: Map<String, ContentRecord> = emptyMap(),
    val token: Long = nextToken(),
) {
    val loaded: Boolean get() = records.isNotEmpty()

    operator fun get(poiId: String): ContentRecord? = records[poiId]

    /** Badges present among the station's records, in display order: the filter chips worth showing. */
    val badges: List<ContentBadge> by lazy {
        val seen = records.values.flatMapTo(HashSet()) { it.badges }
        ContentBadge.entries.filter { it.wire in seen }
    }

    fun has(poiId: String, badge: ContentBadge): Boolean = records[poiId]?.badges?.contains(badge.wire) == true

    /** The cache key of the hero photo of [poiId]. */
    fun heroKey(poiId: String): String = "$token/$poiId"

    companion object {
        private val tokens = AtomicLong()
        fun nextToken(): Long = tokens.incrementAndGet()

        fun of(summary: ContentSummary): PlaceContent = PlaceContent(summary.records.associateBy { it.poiId })

        /** Search rows asked of the core while a badge filter is on, so badge matches past the usual 200 are not cut. */
        const val BADGE_SEARCH_LIMIT = 10_000
    }
}

/** Which rich sections a place gets: every one strictly conditional on its data. */
data class StoreSections(
    val hero: Boolean = false,
    val summary: Boolean = false,
    val description: Boolean = false,
    val hours: Boolean = false,
    val badges: Boolean = false,
    val contact: Boolean = false,
) {
    val any: Boolean get() = hero || summary || description || hours || badges || contact

    companion object {
        fun of(record: ContentRecord?): StoreSections = if (record == null) {
            StoreSections()
        } else {
            StoreSections(
                hero = !record.heroImage.isNullOrBlank(),
                summary = !record.summary.isNullOrBlank(),
                description = !record.description.isNullOrBlank(),
                hours = !record.hours.isNullOrBlank(),
                badges = record.contentBadges.isNotEmpty(),
                contact = record.dialablePhone != null || record.safeUrl != null,
            )
        }
    }
}

/**
 * Where a station's sidecar comes from: one imported through the file picker
 * (`filesDir/sidecars/<station>.sidecar.zip`) first, else one pushed beside the
 * packages (`<external files>/<station>.sidecar.zip`). `<station>` is the package's
 * file name without `.knznav`.
 */
object Sidecars {
    const val DIR = "sidecars"
    const val SUFFIX = ".sidecar.zip"

    /** The most a sidecar may weigh (`knz_core::content::MAX_SIDECAR_BYTES`). */
    const val MAX_BYTES = 128L shl 20

    fun fileName(station: String): String = "$station$SUFFIX"

    /** Where an imported sidecar of [station] lives under the app's own files ([filesDir]). */
    fun imported(filesDir: File, station: String): File = File(File(filesDir, DIR), fileName(station))

    /** The sidecar to load for [station]: the first of [dirs] holding `<station>.sidecar.zip`. */
    fun find(station: String, dirs: List<File?>): File? =
        dirs.firstNotNullOfOrNull { dir -> dir?.let { File(it, fileName(station)) }?.takeIf { it.isFile && it.length() in 1..MAX_BYTES } }
}
