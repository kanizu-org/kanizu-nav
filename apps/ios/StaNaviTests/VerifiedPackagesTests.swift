import XCTest
@testable import StaNavi

final class VerifiedPackagesTests: XCTestCase {
    private struct Refused: Error, Equatable { let verify: Knz.Verify }

    private var suite = ""
    private var defaults: UserDefaults!
    private var dir: URL!

    override func setUpWithError() throws {
        suite = "VerifiedPackagesTests-\(UUID().uuidString)"
        defaults = UserDefaults(suiteName: suite)
        dir = FileManager.default.temporaryDirectory.appendingPathComponent(suite, isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        defaults.removePersistentDomain(forName: suite)
        try? FileManager.default.removeItem(at: dir)
    }

    private func package(_ name: String, bytes: Int = 64) throws -> URL {
        let url = dir.appendingPathComponent(name)
        try Data(count: bytes).write(to: url)
        return url
    }

    /// The mode `url` was opened with.
    private func openedWith(_ url: URL) throws -> Knz.Verify {
        try VerifiedPackages.open(url, defaults: defaults) { $0 }
    }

    private var marks: [String: String] { defaults.dictionary(forKey: VerifiedPackages.key) as? [String: String] ?? [:] }

    func testTheFirstOpenVerifiesEverythingAndLaterOpensTheIndex() throws {
        let url = try package("a.knznav")
        XCTAssertEqual(try openedWith(url), .full)
        XCTAssertEqual(try openedWith(url), .index)
        // A relaunch: the marks are in the user defaults.
        XCTAssertEqual(try openedWith(url), .index)
    }

    func testAChangedSizeOrModificationTimeVerifiesEverythingAgain() throws {
        let url = try package("a.knznav")
        _ = try openedWith(url)
        try Data(count: 65).write(to: url)
        XCTAssertEqual(try openedWith(url), .full, "a new size")
        XCTAssertEqual(try openedWith(url), .index)
        let modified = try XCTUnwrap(FileManager.default.attributesOfItem(atPath: url.path)[.modificationDate] as? Date)
        try FileManager.default.setAttributes([.modificationDate: modified.addingTimeInterval(-10)], ofItemAtPath: url.path)
        XCTAssertEqual(try openedWith(url), .full, "a new modification time")
    }

    func testAFailedFullVerifyRefusesThePackageAndIsNotRemembered() throws {
        let url = try package("a.knznav")
        XCTAssertThrowsError(try VerifiedPackages.open(url, defaults: defaults) { verify -> Void in throw Refused(verify: verify) }) {
            XCTAssertEqual($0 as? Refused, Refused(verify: .full))
        }
        XCTAssertNil(marks[url.path])
        XCTAssertEqual(try openedWith(url), .full)
    }

    func testAFailedIndexOpenForgetsTheFile() throws {
        let url = try package("a.knznav")
        _ = try openedWith(url)
        XCTAssertThrowsError(try VerifiedPackages.open(url, defaults: defaults) { verify -> Void in throw Refused(verify: verify) }) {
            XCTAssertEqual($0 as? Refused, Refused(verify: .index))
        }
        XCTAssertEqual(try openedWith(url), .full, "verified in full again")
    }

    func testMarksOfFilesThatAreGoneAreDropped() throws {
        let (a, b) = try (package("a.knznav"), package("b.knznav"))
        _ = try openedWith(a)
        try FileManager.default.removeItem(at: a)
        _ = try openedWith(b)
        XCTAssertEqual(Set(marks.keys), [b.path])
    }

    func testAFileChangedDuringTheFullVerifyIsNotRemembered() throws {
        let url = try package("a.knznav")
        try VerifiedPackages.open(url, defaults: defaults) { _ in try Data(count: 65).write(to: url) }
        XCTAssertNil(marks[url.path])
        XCTAssertEqual(try openedWith(url), .full)
        // Only the modification time: still not the bytes that were verified.
        try VerifiedPackages.open(url, defaults: defaults) { _ in
            let modified = try XCTUnwrap(FileManager.default.attributesOfItem(atPath: url.path)[.modificationDate] as? Date)
            try FileManager.default.setAttributes([.modificationDate: modified.addingTimeInterval(-10)], ofItemAtPath: url.path)
        }
        XCTAssertEqual(try openedWith(url), .full)
    }

    func testAMapBuildThatFailsAfterAnIndexOpenForgetsTheFile() throws {
        let url = try package("a.knznav")
        _ = try openedWith(url)
        XCTAssertThrowsError(try VerifiedPackages.open(url, defaults: defaults, { $0 }, then: { verify -> Void in throw Refused(verify: verify) })) {
            XCTAssertEqual($0 as? Refused, Refused(verify: .index))
        }
        XCTAssertEqual(try openedWith(url), .full, "verified in full again")
    }

    func testAMapBuildThatFailsAfterAFullVerifyIsNotRemembered() throws {
        let url = try package("a.knznav")
        XCTAssertThrowsError(try VerifiedPackages.open(url, defaults: defaults, { $0 }, then: { verify -> Void in throw Refused(verify: verify) }))
        XCTAssertNil(marks[url.path])
    }

    func testALaterFailureForgetsTheFile() throws {
        let url = try package("a.knznav")
        _ = try openedWith(url)
        // An attach, or the meshes of a renderer, failed.
        VerifiedPackages.forget(url, defaults: defaults)
        XCTAssertEqual(try openedWith(url), .full)
    }
}
