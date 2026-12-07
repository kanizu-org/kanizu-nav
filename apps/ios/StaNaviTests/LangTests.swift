import XCTest
@testable import StaNavi

/// Five UI languages, their BCP-47 tags, and how a Rust-resolved name reads in each.
final class LangTests: XCTestCase {
    /// A name as the Rust core serialises it: every language resolved, plus the reading.
    private let gateJSON = #"{"ja":"中央改札","en":"Central Gate","zh-Hant":"中央改札","zh-Hans":"中央改札","ko":"Central Gate","ja-Hira":"ちゅうおうかいさつ"}"#

    func testFiveLanguagesWithTheirTagsAndAutonymsInPickerOrder() {
        XCTAssertEqual(Lang.allCases.map(\.bcp47), ["ja", "en", "zh-Hant", "zh-Hans", "ko"])
        XCTAssertEqual(Lang.allCases.map(\.autonym), ["日本語", "English", "繁體中文", "简体中文", "한국어"])
        XCTAssertEqual(Lang.allCases.map(\.ui), [.ja, .en, .en, .en, .en])
        XCTAssertEqual(Lang.zhHant.locale.identifier, "zh-Hant")
        XCTAssertEqual(japaneseSignageLocale.identifier, "ja")
    }

    func testBCP47TagsParseAsTheRustCoreReadsThem() {
        let cases: [(String?, Lang)] = [
            ("ja", .ja), ("ja-JP", .ja), ("", .ja), (nil, .ja),
            ("en", .en), ("en-GB", .en), ("fr", .en),
            ("zh-Hant", .zhHant), ("zh-TW", .zhHant), ("zh_HK", .zhHant), ("zh-Hant-TW", .zhHant),
            ("zh-Hans", .zhHans), ("zh-CN", .zhHans), ("zh-SG", .zhHans), ("zh", .zhHans),
            ("ko", .ko), ("ko-KR", .ko),
        ]
        for (tag, lang) in cases {
            XCTAssertEqual(Lang.parse(tag), lang, tag ?? "nil")
        }
    }

    func testRustResolvedNamesReadInEveryLanguageWithTheJapaneseSignUnderThem() throws {
        let gate = try KnzJSON.decode(L10n.self, gateJSON)
        XCTAssertEqual(gate.get(.zhHant), "中央改札")
        XCTAssertEqual(gate.get(.ko), "Central Gate")
        XCTAssertEqual(gate.jaHira, "ちゅうおうかいさつ")
        XCTAssertNil(gate.secondaryJa(.zhHans), "already the sign")
        XCTAssertEqual(gate.secondaryJa(.en), "中央改札")
        XCTAssertEqual(gate.secondaryJa(.ko), "中央改札")
        XCTAssertNil(gate.secondaryJa(.ja))
        XCTAssertEqual(gate.other(.ja), "Central Gate")
        XCTAssertEqual(gate.other(.ko), "中央改札")
    }

    func testAGenericLabelOrAStandInJaIsNeverASign() throws {
        let generic = try KnzJSON.decode(L10n.self, #"{"ja":"店舗","en":"Shop","_generic":true}"#)
        XCTAssertNil(generic.secondaryJa(.en))
        let fallback = try KnzJSON.decode(L10n.self, #"{"ja":"Main Hall","en":"Main Hall","_fallback":["ja"]}"#)
        XCTAssertNil(fallback.secondaryJa(.ko))
    }

    func testUICopyWithoutChineseOrKoreanFallsBackToEnglish() {
        let back = L10n("戻る", "Back")
        XCTAssertEqual(back.get(.zhHant), "Back")
        XCTAssertEqual(back.get(.ko), "Back")
        XCTAssertEqual(back.get(.ja), "戻る")
        XCTAssertEqual(Str.resultCount(2, .en), "2 places")
        XCTAssertEqual(Str.resultCount(2, .zhHant), "2 個地點")
        XCTAssertEqual(Str.resultCount(2, .zhHans), "2 个地点")
        XCTAssertEqual(Str.resultCount(2, .ko), "2곳")
        XCTAssertEqual(Str.resultCount(2, .ja), "2件")
    }
}
