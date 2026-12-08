import XCTest
@testable import StaNavi

final class StringsParityTests: XCTestCase {
    private let brandAllowlist: Set<String> = ["appName"]

    private func containsHangul(_ text: String) -> Bool {
        text.unicodeScalars.contains { scalar in
            scalar.value >= 0xAC00 && scalar.value <= 0xD7A3
        }
    }

    func testEveryStrKeyShipsAllFiveLanguagesNonBlank() {
        let all = Str.allStrings
        XCTAssertGreaterThan(all.count, 100)

        for (key, value) in all {
            XCTAssertFalse(value.ja.isBlank, "\(key).ja is blank")
            XCTAssertFalse(value.en.isBlank, "\(key).en is blank")
            XCTAssertNotNil(value.zhHant, "\(key).zhHant is nil")
            XCTAssertFalse((value.zhHant ?? "").isBlank, "\(key).zhHant is blank")
            XCTAssertNotNil(value.zhHans, "\(key).zhHans is nil")
            XCTAssertFalse((value.zhHans ?? "").isBlank, "\(key).zhHans is blank")
            XCTAssertNotNil(value.ko, "\(key).ko is nil")
            XCTAssertFalse((value.ko ?? "").isBlank, "\(key).ko is blank")

            for lang in Lang.allCases {
                XCTAssertFalse(value.get(lang).isBlank, "\(key).get(\(lang)) is blank")
            }

            if !brandAllowlist.contains(key) {
                XCTAssertNotEqual(value.zhHant, value.en, "\(key).zhHant fell back to en")
                XCTAssertNotEqual(value.zhHans, value.en, "\(key).zhHans fell back to en")
                XCTAssertNotEqual(value.ko, value.en, "\(key).ko fell back to en")
                XCTAssertTrue(containsHangul(value.ko ?? ""), "\(key).ko should contain Hangul: \(value.ko ?? "")")
            }
        }
    }

    func testTraditionalAndSimplifiedChineseUseDistinctTransitIdioms() {
        XCTAssertEqual(categoryLabel("restroom").get(.zhHant), "廁所")
        XCTAssertEqual(categoryLabel("restroom").get(.zhHans), "洗手间")
        XCTAssertEqual(categoryLabel("restroom").get(.ko), "화장실")

        XCTAssertEqual(categoryLabel("elevator").get(.zhHant), "電梯")
        XCTAssertEqual(categoryLabel("elevator").get(.zhHans), "电梯")
        XCTAssertEqual(categoryLabel("elevator").get(.ko), "엘리베이터")

        XCTAssertEqual(categoryLabel("gate").get(.zhHant), "驗票閘門")
        XCTAssertEqual(categoryLabel("gate").get(.zhHans), "检票闸机")
        XCTAssertEqual(categoryLabel("gate").get(.ko), "개찰구")

        XCTAssertEqual(categoryLabel("locker").get(.zhHant), "寄物櫃")
        XCTAssertEqual(categoryLabel("locker").get(.zhHans), "寄存柜")
        XCTAssertEqual(categoryLabel("locker").get(.ko), "물품보관함")

        XCTAssertEqual(categoryLabel("platform").get(.zhHant), "月台")
        XCTAssertEqual(categoryLabel("platform").get(.zhHans), "站台")
        XCTAssertEqual(categoryLabel("platform").get(.ko), "승강장")

        XCTAssertEqual(Str.stepFree.get(.zhHant), "無階梯")
        XCTAssertEqual(Str.stepFree.get(.zhHans), "无台阶")
        XCTAssertEqual(Str.stepFree.get(.ko), "계단 없음")

        // Post-2021 MLIT barrier-free label (never deprecated "多目的").
        XCTAssertEqual(Str.filterAccessible.get(.ja), "バリアフリー")
        XCTAssertEqual(Str.filterAccessible.get(.en), "Accessible")

        // Preserve exact English labels asserted by MainFlowUITests.
        XCTAssertEqual(Str.view2d.get(.en), "Switch to 2D")
        XCTAssertEqual(Str.view3d.get(.en), "Switch to 3D")
    }

    func testParameterizedHelpersRenderCleanlyInAllFiveLanguages() {
        let helpers: [L10n] = [
            Str.resultCountOne(1),
            Str.explodeLimited(6, "1.5"),
            Str.floorsGap("2F", "B1F"),
            Str.walkMinutes(4),
            Str.showInsideGates(3),
            Str.showOutsideGates(2),
            Str.showOtherFloors(5),
            Str.formatMinutes(3),
            Str.formatRemaining("3 min"),
            Str.formatArrival("14:30"),
            Str.formatGateMany(2),
            Str.rerouteOfferDelta("+", 2),
            Str.wrongFloorHeadline("2F", "1F"),
            Str.switchToFloorLabel("1F"),
            Str.rerouteFromFloorLabel("2F"),
            Str.elevatorWaitPrompt(45),
            Str.wrongStopBadge("2F", "B1F"),
            Str.arrivedOnFloor("2F"),
        ]

        for item in helpers {
            for lang in Lang.allCases {
                let rendered = item.get(lang)
                XCTAssertFalse(rendered.isBlank, "empty helper output for \(lang)")
                XCTAssertFalse(rendered.contains("{"), "unsubstituted '{' in \(lang): \(rendered)")
                XCTAssertFalse(rendered.contains("}"), "unsubstituted '}' in \(lang): \(rendered)")
            }
            XCTAssertNotEqual(item.get(.zhHant), item.en)
            XCTAssertNotEqual(item.get(.zhHans), item.en)
            XCTAssertNotEqual(item.get(.ko), item.en)
        }

        XCTAssertEqual(Str.resultCount(1, .ja), "1件")
        XCTAssertEqual(Str.resultCount(1, .en), "1 place")
        XCTAssertEqual(Str.resultCount(2, .en), "2 places")
        XCTAssertEqual(Str.resultCount(2, .zhHant), "2 個地點")
        XCTAssertEqual(Str.resultCount(2, .zhHans), "2 个地点")
        XCTAssertEqual(Str.resultCount(2, .ko), "2곳")

        for lang in Lang.allCases {
            XCTAssertFalse(Format.minutes(25, lang).isBlank)
            XCTAssertFalse(Format.minutes(180, lang).isBlank)
            XCTAssertFalse(Format.remaining(180, lang).isBlank)
            XCTAssertFalse(Format.arrival(nowMs: 0, remainingS: 120, lang).isBlank)
            XCTAssertFalse((Format.gateNote(1, lang) ?? "").isBlank)
            XCTAssertFalse((Format.gateNote(2, lang) ?? "").isBlank)
        }
    }

    func testAllCategoryLabelsShipInFiveLanguages() {
        let categories = [
            "restroom", "locker", "elevator", "escalator", "stairs",
            "gate", "food", "platform", "exit", "shop", "info", "firstaid", "unknown_cat",
        ]
        for cat in categories {
            let l10n = categoryLabel(cat)
            for lang in Lang.allCases {
                XCTAssertFalse(l10n.get(lang).isBlank, "category \(cat) blank for \(lang)")
            }
            XCTAssertNotEqual(l10n.get(.zhHant), l10n.en)
            XCTAssertNotEqual(l10n.get(.zhHans), l10n.en)
            XCTAssertTrue(containsHangul(l10n.get(.ko)), "category \(cat) ko missing Hangul")
        }
    }

    #if DEBUG
    func testQ8DebugUnreviewedListIsPopulatedAndExcludesJaEn() {
        let unreviewed = Str.unreviewedStringKeys
        XCTAssertGreaterThan(unreviewed.count, 100)
        for (key, langs) in unreviewed {
            XCTAssertFalse(langs.isEmpty, "\(key) has empty unreviewed lang list")
            XCTAssertFalse(langs.contains(.ja), "\(key) should not mark ja unreviewed")
            XCTAssertFalse(langs.contains(.en), "\(key) should not mark en unreviewed")
        }
    }
    #endif
}
