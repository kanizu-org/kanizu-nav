import Foundation

// Rich place content from a sideloaded sidecar `.zip` (`stores.json` + `images/…`).
//
// The core reads the archive and joins every record to the open package by exact
// `poi_id` (`content.load_sidecar` / `content.summary`); this file only types what it
// returns and decides which sections a place gets. Fields without data are absent,
// and nothing here invents a placeholder.

/// One `content.summary` record: text already resolved for the requested language.
struct ContentRecord: Decodable, Hashable {
    var poiId: String
    var summary: String?
    var description: String?
    var hours: String?
    var heroImage: String?
    var phone: String?
    var url: String?
    var badges: [String] = []

    init(poiId: String, summary: String? = nil, description: String? = nil, hours: String? = nil, heroImage: String? = nil, phone: String? = nil, url: String? = nil, badges: [String] = []) {
        self.poiId = poiId
        self.summary = summary
        self.description = description
        self.hours = hours
        self.heroImage = heroImage
        self.phone = phone
        self.url = url
        self.badges = badges
    }

    enum CodingKeys: String, CodingKey {
        case poiId, summary, description, hours, heroImage, phone, url, badges
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        poiId = try c.decode(String.self, forKey: .poiId)
        summary = try c.decodeIfPresent(String.self, forKey: .summary)
        description = try c.decodeIfPresent(String.self, forKey: .description)
        hours = try c.decodeIfPresent(String.self, forKey: .hours)
        heroImage = try c.decodeIfPresent(String.self, forKey: .heroImage)
        phone = try c.decodeIfPresent(String.self, forKey: .phone)
        url = try c.decodeIfPresent(String.self, forKey: .url)
        badges = try c.value(.badges, or: [])
    }

    /// The badges the app knows, in display order.
    var contentBadges: [ContentBadge] { ContentBadge.allCases.filter { badges.contains($0.rawValue) } }

    /// What a `tel:` link dials (digits and `+`), or nil when `phone` has no digit.
    var dialablePhone: String? { ContentRecord.dialable(phone) }

    /// `url` when it parses as `https:` with a host, else nil (`"https://"` is not a link).
    var safeURL: URL? { ContentRecord.safeHTTPSURL(url) }

    static func dialable(_ phone: String?) -> String? {
        guard let phone = phone else { return nil }
        let dial = String(phone.filter { $0.isASCII && ($0.isNumber || $0 == "+") })
        return dial.contains(where: { $0.isNumber }) ? dial : nil
    }

    static func safeHTTPSURL(_ raw: String?) -> URL? {
        // iOS 17 percent-encodes what it cannot parse, so whitespace inside is refused up front.
        guard let raw = raw?.trimmingCharacters(in: .whitespacesAndNewlines),
              !raw.contains(where: { $0.isWhitespace }),
              let components = URLComponents(string: raw),
              components.scheme?.lowercased() == "https",
              let host = components.host, !host.isEmpty,
              let url = components.url else { return nil }
        return url
    }
}

struct ContentSummary: Decodable, Equatable {
    var loaded = false
    var matched = 0
    var unmatched = 0
    var rejectedImages = 0
    var records: [ContentRecord] = []

    enum CodingKeys: String, CodingKey {
        case loaded, matched, unmatched, rejectedImages, records
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        loaded = try c.value(.loaded, or: false)
        matched = try c.value(.matched, or: 0)
        unmatched = try c.value(.unmatched, or: 0)
        rejectedImages = try c.value(.rejectedImages, or: 0)
        records = try c.value(.records, or: [])
    }
}

/// Service badges the core recognises, in display order (`knz_core::content::BADGES`).
enum ContentBadge: String, CaseIterable {
    case wifi
    case icCard = "ic_card"
    case cashless
    case taxFree = "tax_free"
    case takeout
    case seating
    case power
    case wheelchair
    case stroller

    var label: L10n {
        switch self {
        case .wifi: return L10n("Wi-Fi", "Wi-Fi", zhHant: "Wi-Fi", zhHans: "Wi-Fi", ko: "Wi-Fi")
        case .icCard: return L10n("交通系IC", "Transit IC", zhHant: "交通IC卡", zhHans: "交通IC卡", ko: "교통 IC카드")
        case .cashless: return L10n("キャッシュレス", "Cashless", zhHant: "無現金支付", zhHans: "无现金支付", ko: "캐시리스")
        case .taxFree: return L10n("免税", "Tax-free", zhHant: "免稅", zhHans: "免税", ko: "면세")
        case .takeout: return L10n("テイクアウト", "Takeout", zhHant: "外帶", zhHans: "外带", ko: "테이크아웃")
        case .seating: return L10n("席あり", "Seating", zhHant: "有座位", zhHans: "有座位", ko: "좌석 있음")
        case .power: return L10n("電源あり", "Power outlets", zhHant: "有插座", zhHans: "有插座", ko: "콘센트")
        case .wheelchair: return L10n("車いす可", "Wheelchair access", zhHant: "輪椅可通行", zhHans: "轮椅可通行", ko: "휠체어 이용 가능")
        case .stroller: return L10n("ベビーカー可", "Stroller friendly", zhHant: "嬰兒車可通行", zhHans: "婴儿车可通行", ko: "유모차 이용 가능")
        }
    }
}

/// Copy for the sidecar import, self-contained so the shared string table stays untouched.
enum PlaceContentStrings {
    static let section = L10n("店舗情報", "Place content", zhHant: "店鋪資訊", zhHans: "店铺信息", ko: "매장 정보")
    static let load = L10n("店舗情報 (.zip) を読み込む", "Load place content (.zip)", zhHant: "載入店鋪資訊 (.zip)", zhHans: "加载店铺信息 (.zip)", ko: "매장 정보(.zip) 불러오기")
    static let failed = L10n("店舗情報を読み込めませんでした", "Could not load place content", zhHant: "無法載入店鋪資訊", zhHans: "无法加载店铺信息", ko: "매장 정보를 불러올 수 없습니다")
    static let clear = L10n("店舗情報を外す", "Remove place content", zhHant: "移除店鋪資訊", zhHans: "移除店铺信息", ko: "매장 정보 제거")
    static let hours = L10n("営業時間", "Hours", zhHant: "營業時間", zhHans: "营业时间", ko: "영업시간")
    static let call = L10n("電話", "Call", zhHant: "電話", zhHans: "电话", ko: "전화")
    static let website = L10n("ウェブサイト", "Website", zhHant: "網站", zhHans: "网站", ko: "웹사이트")

    /// "1 place with rich content" / "N places with rich content".
    static func loaded(_ count: Int) -> L10n {
        L10n(
            "\(count)件の店舗情報を読み込みました",
            count == 1 ? "1 place with rich content" : "\(count) places with rich content",
            zhHant: "\(count) 個地點已載入店鋪資訊",
            zhHans: "\(count) 个地点已加载店铺信息",
            ko: "\(count)곳의 매장 정보를 불러왔습니다"
        )
    }
}

/// The sidecar joined to the station on show, by `poi_id`. `token` is new for every load,
/// clear and station: the key hero photos are cached under, so none outlives its sidecar.
struct PlaceContent: Equatable {
    var records: [String: ContentRecord] = [:]
    var token = UUID()

    var loaded: Bool { !records.isEmpty }

    subscript(poiId: String) -> ContentRecord? { records[poiId] }

    /// Badges present among the station's records, in display order: the filter chips worth showing.
    var badges: [ContentBadge] {
        var seen = Set<String>()
        for record in records.values { seen.formUnion(record.badges) }
        return ContentBadge.allCases.filter { seen.contains($0.rawValue) }
    }

    func has(_ poiId: String, _ badge: ContentBadge) -> Bool {
        records[poiId]?.badges.contains(badge.rawValue) ?? false
    }

    /// The cache key of the hero photo of `poiId`.
    func heroKey(_ poiId: String) -> String { "\(token.uuidString)/\(poiId)" }

    /// Search rows asked of the core while a badge filter is on, so badge matches past the usual 200 are not cut.
    static let badgeSearchLimit = 10_000

    static func of(_ summary: ContentSummary) -> PlaceContent {
        var records: [String: ContentRecord] = [:]
        for record in summary.records where records[record.poiId] == nil { records[record.poiId] = record }
        return PlaceContent(records: records)
    }
}

/// Which rich sections a place gets: every one strictly conditional on its data.
struct StoreSections: Equatable {
    var hero = false
    var summary = false
    var description = false
    var hours = false
    var badges = false
    var contact = false

    var any: Bool { hero || summary || description || hours || badges || contact }

    static func of(_ record: ContentRecord?) -> StoreSections {
        guard let record else { return StoreSections() }
        return StoreSections(
            hero: !(record.heroImage ?? "").isBlank,
            summary: !(record.summary ?? "").isBlank,
            description: !(record.description ?? "").isBlank,
            hours: !(record.hours ?? "").isBlank,
            badges: !record.contentBadges.isEmpty,
            contact: record.dialablePhone != nil || record.safeURL != nil
        )
    }

    /// The one-line digest a result card shows under its name: the summary, then up to three badges.
    static func line(_ record: ContentRecord?, _ lang: Lang) -> String? {
        guard let record else { return nil }
        var parts: [String] = []
        if let summary = record.summary, !summary.isBlank { parts.append(summary) }
        parts += record.contentBadges.prefix(3).map { $0.label.get(lang) }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }
}

/// Where a station's sidecar comes from: one imported through the document picker
/// (`Application Support/sidecars/<station>.sidecar.zip`) first, else one copied into
/// Documents beside the packages (`<station>.sidecar.zip`). `<station>` is the package's
/// file name without `.knznav`.
enum Sidecars {
    static let dirName = "sidecars"
    static let suffix = ".sidecar.zip"
    /// The most a sidecar may weigh (`knz_core::content::MAX_SIDECAR_BYTES`).
    static let maxBytes: Int64 = 128 << 20

    static func fileName(_ station: String) -> String { station + suffix }

    /// Where an imported sidecar of `station` lives under `support` (Application Support).
    static func imported(_ support: URL, _ station: String) -> URL {
        support.appendingPathComponent(dirName, isDirectory: true).appendingPathComponent(fileName(station))
    }

    /// The sidecar to load for `station`: the first of `dirs` holding `<station>.sidecar.zip`.
    static func find(_ station: String, in dirs: [URL?], fileManager: FileManager = .default) -> URL? {
        for case let dir? in dirs {
            let url = dir.appendingPathComponent(fileName(station))
            let size = ((try? fileManager.attributesOfItem(atPath: url.path))?[.size] as? NSNumber)?.int64Value ?? 0
            if size > 0 && size <= maxBytes { return url }
        }
        return nil
    }

    /// Imported first, then Documents.
    static func searchDirs(fileManager: FileManager = .default) -> [URL?] {
        let support = fileManager.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
        let documents = fileManager.urls(for: .documentDirectory, in: .userDomainMask).first
        return [support?.appendingPathComponent(dirName, isDirectory: true), documents]
    }
}
