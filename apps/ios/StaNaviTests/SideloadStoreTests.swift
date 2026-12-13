import XCTest
@testable import StaNavi

final class SideloadStoreTests: XCTestCase {
    private var root: URL!
    private var work: URL!

    override func setUpWithError() throws {
        let base = FileManager.default.temporaryDirectory.appendingPathComponent("SideloadStoreTests-\(UUID().uuidString)", isDirectory: true)
        root = base.appendingPathComponent("store", isDirectory: true)
        work = base.appendingPathComponent("work", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: work, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: root.deletingLastPathComponent())
    }

    /// Minimal valid uncompressed (STORE) ZIP builder for tests with `manifest.json` + payload.
    private func makeBundle(name: String, manifest: String, payload: String) throws -> URL {
        let url = work.appendingPathComponent(name)
        let data = Self.buildStoreZip(entries: [
            ("manifest.json", Data(manifest.utf8)),
            ("data.bin", Data(payload.utf8)),
        ])
        try data.write(to: url)
        return url
    }

    private static func buildStoreZip(entries: [(String, Data)]) -> Data {
        var out = Data()
        var central = Data()
        for (name, body) in entries {
            let nameData = Data(name.utf8)
            let localOffset = UInt32(out.count)
            // Local file header
            out.append(contentsOf: [0x50, 0x4B, 0x03, 0x04])
            appendLE16(&out, 20) // version needed
            appendLE16(&out, 0)  // flags
            appendLE16(&out, 0)  // method: STORE
            appendLE16(&out, 0)  // mod time
            appendLE16(&out, 0)  // mod date
            appendLE32(&out, 0)  // crc32 (unused by structural validator)
            appendLE32(&out, UInt32(body.count))
            appendLE32(&out, UInt32(body.count))
            appendLE16(&out, UInt16(nameData.count))
            appendLE16(&out, 0)  // extra len
            out.append(nameData)
            out.append(body)

            // Central directory header
            central.append(contentsOf: [0x50, 0x4B, 0x01, 0x02])
            appendLE16(&central, 20)
            appendLE16(&central, 20)
            appendLE16(&central, 0)
            appendLE16(&central, 0)
            appendLE16(&central, 0)
            appendLE16(&central, 0)
            appendLE32(&central, 0)
            appendLE32(&central, UInt32(body.count))
            appendLE32(&central, UInt32(body.count))
            appendLE16(&central, UInt16(nameData.count))
            appendLE16(&central, 0)
            appendLE16(&central, 0)
            appendLE16(&central, 0)
            appendLE16(&central, 0)
            appendLE32(&central, 0)
            appendLE32(&central, localOffset)
            central.append(nameData)
        }
        let cdOffset = UInt32(out.count)
        let cdSize = UInt32(central.count)
        out.append(central)

        // End of central directory
        out.append(contentsOf: [0x50, 0x4B, 0x05, 0x06])
        appendLE16(&out, 0)
        appendLE16(&out, 0)
        appendLE16(&out, UInt16(entries.count))
        appendLE16(&out, UInt16(entries.count))
        appendLE32(&out, cdSize)
        appendLE32(&out, cdOffset)
        appendLE16(&out, 0)
        return out
    }

    private static func appendLE16(_ data: inout Data, _ v: UInt16) {
        data.append(UInt8(v & 0xFF))
        data.append(UInt8((v >> 8) & 0xFF))
    }

    private static func appendLE32(_ data: inout Data, _ v: UInt32) {
        data.append(UInt8(v & 0xFF))
        data.append(UInt8((v >> 8) & 0xFF))
        data.append(UInt8((v >> 16) & 0xFF))
        data.append(UInt8((v >> 24) & 0xFF))
    }

    private struct SimulatedCorruptOpenError: Error {}

    func testAtomicContentAddressedInstallNeverOverwritesInPlace() throws {
        let store = SideloadStore(root: root)
        let v1 = try makeBundle(name: "station_v1.knznav", manifest: #"{"station_id":"demo-central","v":1}"#, payload: "p1")
        let v2 = try makeBundle(name: "station_v2.knznav", manifest: #"{"station_id":"demo-central","v":2}"#, payload: "p2")

        let r1 = try store.install(stationKey: "demo.knznav", source: v1, sourceStamp: "stamp-1")
        XCTAssertFalse(r1.reused)
        XCTAssertEqual(r1.hash.count, 64)
        XCTAssertNil(r1.pointer.previous)
        XCTAssertTrue(FileManager.default.fileExists(atPath: r1.url.path))

        let r1Reused = try store.install(stationKey: "demo.knznav", source: v1, sourceStamp: "stamp-1")
        XCTAssertTrue(r1Reused.reused)
        XCTAssertEqual(r1Reused.hash, r1.hash)

        let v1DataBefore = try Data(contentsOf: r1.url)
        let r2 = try store.install(stationKey: "demo.knznav", source: v2, sourceStamp: "stamp-2")
        XCTAssertFalse(r2.reused)
        XCTAssertNotEqual(r1.hash, r2.hash)
        XCTAssertEqual(r2.pointer.previous, r1.hash)
        XCTAssertEqual(r2.pointer.active, r2.hash)
        XCTAssertEqual(try Data(contentsOf: r1.url), v1DataBefore, "previous mmap'd file remains untouched")

        let contents = try FileManager.default.contentsOfDirectory(at: store.stationDir(for: "demo.knznav"), includingPropertiesForKeys: nil)
        XCTAssertTrue(contents.allSatisfy { $0.pathExtension != "tmp" })
    }

    func testValidationFailureRejectsCorruptBundleWithoutChangingPointer() throws {
        let store = SideloadStore(root: root)
        let good = try makeBundle(name: "good.knznav", manifest: #"{"station_id":"demo-central"}"#, payload: "ok")
        let bad = work.appendingPathComponent("corrupt.knznav")
        try Data("not a zip".utf8).write(to: bad)

        let installed = try store.install(stationKey: "demo.knznav", source: good, sourceStamp: "s1")
        XCTAssertThrowsError(try store.install(stationKey: "demo.knznav", source: bad, sourceStamp: "s2"))

        let ptr = store.readPointer(for: "demo.knznav")
        XCTAssertEqual(ptr?.active, installed.hash)
        XCTAssertNil(ptr?.previous)
    }

    func testAutomaticRollbackOnCorruptOpenPersistsHealthyPreviousPointer() throws {
        let store = SideloadStore(root: root)
        let v1 = try makeBundle(name: "rb1.knznav", manifest: #"{"v":1}"#, payload: "ok-1")
        let v2 = try makeBundle(name: "rb2.knznav", manifest: #"{"v":2}"#, payload: "bad-2")

        let r1 = try store.install(stationKey: "demo.knznav", source: v1, sourceStamp: "s1")
        let r2 = try store.install(stationKey: "demo.knznav", source: v2, sourceStamp: "s2")
        XCTAssertEqual(r2.pointer.previous, r1.hash)

        let opened = try store.openWithRollback(stationKey: "demo.knznav") { url -> String in
            let hash = url.deletingPathExtension().lastPathComponent
            if hash == r2.hash { throw SimulatedCorruptOpenError() }
            return hash
        }
        XCTAssertTrue(opened.rolledBack)
        XCTAssertEqual(opened.hash, r1.hash)
        XCTAssertEqual(opened.value, r1.hash)

        let ptrAfter = store.readPointer(for: "demo.knznav")
        XCTAssertEqual(ptrAfter?.active, r1.hash)
        XCTAssertNil(ptrAfter?.previous)
        XCTAssertEqual(ptrAfter?.rejectedStamp, "s2")

        // Re-opening the same bad source stamp short-circuits cleanly to healthy v1 with zero re-install.
        var validateCalls = 0
        let skippedBad = try store.install(stationKey: "demo.knznav", source: v2, sourceStamp: "s2") { url in
            validateCalls += 1
            try SideloadStore.validateZipManifest(at: url)
        }
        XCTAssertTrue(skippedBad.reused)
        XCTAssertEqual(skippedBad.hash, r1.hash)
        XCTAssertEqual(validateCalls, 0)

        let reopened = try store.openWithRollback(stationKey: "demo.knznav") { $0.deletingPathExtension().lastPathComponent }
        XCTAssertFalse(reopened.rolledBack)
        XCTAssertEqual(reopened.hash, r1.hash)

        // A new fixed bundle with a new source stamp installs normally and clears rejectedStamp.
        let v3 = try makeBundle(name: "rb3.knznav", manifest: #"{"v":3}"#, payload: "fixed-3")
        let r3 = try store.install(stationKey: "demo.knznav", source: v3, sourceStamp: "s3")
        XCTAssertFalse(r3.reused)
        XCTAssertEqual(r3.pointer.active, r3.hash)
        XCTAssertEqual(r3.pointer.previous, r1.hash)
        XCTAssertNil(r3.pointer.rejectedStamp)
    }

    func testDeferredGcPreservesActivePreviousAndInUseHashes() throws {
        let store = SideloadStore(root: root)
        let v1 = try makeBundle(name: "gc1.knznav", manifest: #"{"v":1}"#, payload: "1")
        let v2 = try makeBundle(name: "gc2.knznav", manifest: #"{"v":2}"#, payload: "2")
        let v3 = try makeBundle(name: "gc3.knznav", manifest: #"{"v":3}"#, payload: "3")

        let r1 = try store.install(stationKey: "demo.knznav", source: v1, sourceStamp: "s1")
        let r2 = try store.install(stationKey: "demo.knznav", source: v2, sourceStamp: "s2")
        let r3 = try store.install(stationKey: "demo.knznav", source: v3, sourceStamp: "s3")

        XCTAssertEqual(store.gc(stationKey: "demo.knznav", inUseHashes: [r1.hash]), 0)
        XCTAssertTrue(FileManager.default.fileExists(atPath: r1.url.path))

        XCTAssertEqual(store.gc(stationKey: "demo.knznav", inUseHashes: [r3.hash]), 1)
        XCTAssertFalse(FileManager.default.fileExists(atPath: r1.url.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: r2.url.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: r3.url.path))
    }

    /// Answers `overlay.apply` the way core does: malformed JSON and another station's overlay are
    /// errors; `overlay_seq` orders two overlays when both carry one, otherwise `generated_at` does,
    /// and an overlay that cannot be ordered is let in. `mask` is the overlay in force.
    private final class FakeOverlayCore: JSONCaller, @unchecked Sendable {
        struct Rejected: Error {}
        let stationId: String
        private(set) var mask: String?
        private(set) var payloads: [String] = []
        var afterApply: (String) -> Void = { _ in }
        private var seq: Int?
        private var generatedAt: Date?

        init(stationId: String = "station-alpha") { self.stationId = stationId }

        private static func date(_ text: String) -> Date? {
            let plain = ISO8601DateFormatter()
            let fractional = ISO8601DateFormatter()
            fractional.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
            return fractional.date(from: text) ?? plain.date(from: text)
        }

        func call(_ method: String, _ payload: String) throws -> String {
            XCTAssertEqual(method, "overlay.apply")
            payloads.append(payload)
            guard let overlay = try JSONSerialization.jsonObject(with: Data(payload.utf8)) as? [String: Any] else { throw Rejected() }
            if let station = overlay["station_id"] as? String, station != stationId { throw Rejected() }
            let nextSeq = overlay["overlay_seq"] as? Int
            let nextAt = try (overlay["generated_at"] as? String).map { text -> Date in
                guard let date = Self.date(text) else { throw Rejected() }
                return date
            }
            let newer: Bool
            if mask == nil {
                newer = true
            } else if let seq, let nextSeq {
                newer = nextSeq > seq
            } else if let generatedAt, let nextAt {
                newer = nextAt > generatedAt
            } else {
                newer = true
            }
            guard newer else { return #"{"applied":false,"changed":false}"# }
            seq = nextSeq
            generatedAt = nextAt
            mask = payload
            afterApply(payload)
            return #"{"applied":true,"changed":true}"#
        }
    }

    /// An overlay whose outages default to one asset named after `seq`.
    private func overlay(_ seq: Int?, station: String? = "station-alpha", generatedAt: String? = nil, outages: [String]? = nil) -> String {
        var fields: [String] = []
        if let station { fields.append(#""station_id":"\#(station)""#) }
        if let generatedAt { fields.append(#""generated_at":"\#(generatedAt)""#) }
        if let seq { fields.append(#""overlay_seq":\#(seq)"#) }
        let ids = outages ?? ["ev-\(seq.map(String.init) ?? "null")"]
        fields.append(#""outages":["# + ids.map { #"{"asset_id":"\#($0)"}"# }.joined(separator: ",") + "]")
        return "{" + fields.joined(separator: ",") + "}"
    }

    private func sidecarDir(_ name: String, _ text: String) throws -> URL {
        let dir = work.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        try Data(text.utf8).write(to: dir.appendingPathComponent(name))
        return dir
    }

    private func assertNoTemps(_ store: SideloadStore, file: StaticString = #filePath, line: UInt = #line) {
        let dir = store.overlayURL(for: "station-alpha").deletingLastPathComponent()
        let names = (try? FileManager.default.contentsOfDirectory(atPath: dir.path)) ?? []
        XCTAssertEqual(names.filter { $0.hasSuffix(".tmp") }, [], file: file, line: line)
    }

    func testAcceptedOverlayPersistsPerStationAndIsRestoredOnReopen() {
        let store = SideloadStore(root: root)
        let alpha = overlay(5)
        let beta = overlay(2, station: "station-beta")
        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: alpha, session: FakeOverlayCore()), .saved)
        XCTAssertEqual(store.acceptOverlay(stationId: "station-beta", overlayJSON: beta, session: FakeOverlayCore(stationId: "station-beta")), .saved)
        XCTAssertEqual(store.loadOverlay(stationId: "station-alpha"), alpha)
        XCTAssertEqual(store.loadOverlay(stationId: "station-beta"), beta)

        let reopened = FakeOverlayCore()
        store.openOverlay(stationId: "station-alpha", entryTitle: "Alpha", searchDirs: [], session: reopened)
        XCTAssertEqual(reopened.mask, alpha)

        let other = FakeOverlayCore(stationId: "station-gamma")
        store.openOverlay(stationId: "station-gamma", entryTitle: "Gamma", searchDirs: [], session: other)
        XCTAssertNil(other.mask)
        XCTAssertTrue(other.payloads.isEmpty)
    }

    /// Payloads that core accepts, or would accept over an undated overlay, but must not replace stored closures.
    private var unsafeUpdates: [(String, String)] {
        [
            ("empty object", "{}"),
            ("outages only", #"{"outages":[]}"#),
            ("station only", #"{"station_id":"station-alpha"}"#),
            ("undated all-clear", overlay(nil, outages: [])),
            ("undated closures", overlay(nil, outages: ["ev-x"])),
            ("no outages list", #"{"station_id":"station-alpha","overlay_seq":9}"#),
            ("no station", overlay(9, station: nil)),
            ("truncated", String(overlay(9).dropLast(7))),
            ("wrong station", overlay(9, station: "station-beta")),
            ("older sequence", overlay(4)),
            ("same sequence", overlay(5).replacingOccurrences(of: "ev-5", with: "ev-other")),
            ("dated, stored has only a sequence", overlay(nil, generatedAt: "2099-01-01T00:00:00Z", outages: [])),
            ("bad timestamp", overlay(9, generatedAt: "yesterday")),
            ("not an object", "[]"),
        ]
    }

    func testColdRestartWithUnsafeSidecarKeepsLastAcceptedOverlay() throws {
        let good = overlay(5)
        for (label, text) in unsafeUpdates {
            let store = SideloadStore(root: root.appendingPathComponent(UUID().uuidString, isDirectory: true))
            XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: good, session: FakeOverlayCore()), .saved)

            let restarted = FakeOverlayCore()
            let sidecars = try sidecarDir("station-alpha.overlay.json", text)
            store.openOverlay(stationId: "station-alpha", entryTitle: "Alpha", searchDirs: [sidecars], session: restarted)

            XCTAssertEqual(restarted.mask, good, "\(label): mask")
            XCTAssertEqual(store.loadOverlay(stationId: "station-alpha"), good, "\(label): storage")
            XCTAssertEqual(restarted.payloads, [good], "\(label): only the stored overlay reaches core")
            assertNoTemps(store)
        }
    }

    func testDirectApplyOfUnsafeUpdateKeepsLastAcceptedOverlay() {
        let good = overlay(5)
        for (label, text) in unsafeUpdates {
            let store = SideloadStore(root: root.appendingPathComponent(UUID().uuidString, isDirectory: true))
            let session = FakeOverlayCore()
            XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: good, session: session), .saved)

            XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: text, session: session), .rejected, label)

            XCTAssertEqual(session.mask, good, "\(label): mask")
            XCTAssertEqual(store.loadOverlay(stationId: "station-alpha"), good, "\(label): storage")
            assertNoTemps(store)
        }
    }

    func testExplicitNewerAllClearReplacesClosuresAndSurvivesRestart() throws {
        let store = SideloadStore(root: root)
        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: overlay(5), session: FakeOverlayCore()), .saved)
        let allClear = overlay(6, outages: [])

        let restarted = FakeOverlayCore()
        store.openOverlay(stationId: "station-alpha", entryTitle: "Alpha", searchDirs: [try sidecarDir("Alpha.overlay.json", allClear)], session: restarted)
        XCTAssertEqual(restarted.mask, allClear)

        let again = FakeOverlayCore()
        store.openOverlay(stationId: "station-alpha", entryTitle: "Alpha", searchDirs: [], session: again)
        XCTAssertEqual(again.payloads, [allClear])
        XCTAssertEqual(again.mask, allClear)
    }

    func testTimestampsOrderUpdatesWithoutSequenceNumbers() {
        let store = SideloadStore(root: root)
        let session = FakeOverlayCore()
        let first = overlay(nil, generatedAt: "2026-12-04T08:16:11.250Z", outages: ["ev-first"])
        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: first, session: session), .saved)

        // The same instant in JST, and an earlier one, are not newer.
        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: overlay(nil, generatedAt: "2026-12-04T17:16:11.250+09:00", outages: []), session: session), .rejected)
        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: overlay(nil, generatedAt: "2026-12-04T08:16:11Z", outages: []), session: session), .rejected)
        // A sequence-only update cannot be ordered against a timestamp-only overlay.
        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: overlay(7, outages: []), session: session), .rejected)
        XCTAssertEqual(store.loadOverlay(stationId: "station-alpha"), first)

        let later = overlay(nil, generatedAt: "2026-12-04T08:16:11.251Z", outages: [])
        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: later, session: session), .saved)
        XCTAssertEqual(session.mask, later)

        // With both stamps stored, an update that carries only a later timestamp is ordered by it, as in core.
        let both = overlay(3, generatedAt: "2026-12-05T00:00:00Z")
        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: both, session: session), .saved)
        let dated = overlay(nil, generatedAt: "2026-12-05T00:00:01Z", outages: ["ev-dated"])
        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: dated, session: session), .saved)

        let restarted = FakeOverlayCore()
        store.openOverlay(stationId: "station-alpha", entryTitle: "Alpha", searchDirs: [], session: restarted)
        XCTAssertEqual(restarted.mask, dated)
    }

    func testLegacyUndatedStoredOverlayStillLoadsAndYieldsOnlyToLaterDatedUpdates() throws {
        let store = SideloadStore(root: root)
        let legacy = #"{"outages":[{"asset_id":"ev-legacy"}]}"#
        let url = store.overlayURL(for: "station-alpha")
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data(legacy.utf8).write(to: url)
        let storedAt = Date(timeIntervalSince1970: 1_780_272_000) // 2026-06-01T00:00:00Z
        try FileManager.default.setAttributes([.modificationDate: storedAt], ofItemAtPath: url.path)

        let restarted = FakeOverlayCore()
        store.openOverlay(stationId: "station-alpha", entryTitle: "Alpha", searchDirs: [], session: restarted)
        XCTAssertEqual(restarted.mask, legacy)

        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: overlay(9), session: restarted), .rejected)
        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: overlay(9, generatedAt: "2026-05-31T23:59:59Z"), session: restarted), .rejected)
        XCTAssertEqual(store.loadOverlay(stationId: "station-alpha"), legacy)

        let newer = overlay(9, generatedAt: "2026-06-01T00:00:01Z")
        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: newer, session: restarted), .saved)
        XCTAssertEqual(restarted.mask, newer)
        XCTAssertEqual(store.loadOverlay(stationId: "station-alpha"), newer)
    }

    func testFreshSidecarReplacesStoredOverlayAfterRestore() throws {
        let store = SideloadStore(root: root)
        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: overlay(5), session: FakeOverlayCore()), .saved)

        let restarted = FakeOverlayCore()
        let sidecars = try sidecarDir("Alpha.overlay.json", overlay(6))
        store.openOverlay(stationId: "station-alpha", entryTitle: "Alpha", searchDirs: [nil, sidecars], session: restarted)

        XCTAssertEqual(restarted.payloads, [overlay(5), overlay(6)])
        XCTAssertEqual(restarted.mask, overlay(6))
        XCTAssertEqual(store.loadOverlay(stationId: "station-alpha"), overlay(6))
        assertNoTemps(store)
    }

    func testColdStartWithoutStoredOverlayIngestsSidecar() throws {
        let store = SideloadStore(root: root)
        let sidecars = try sidecarDir("station-alpha.overlay.json", overlay(1))
        let session = FakeOverlayCore()
        store.openOverlay(stationId: "station-alpha", entryTitle: "Alpha", searchDirs: [sidecars], session: session)
        XCTAssertEqual(session.mask, overlay(1))
        XCTAssertEqual(store.loadOverlay(stationId: "station-alpha"), overlay(1))
    }

    func testAcceptOverlayRespectsAppliedFalse() throws {
        let store = SideloadStore(root: root)
        let session = FakeOverlayCore()
        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: overlay(5), session: session), .saved)
        // A newer overlay held only by the session (for example from the network) outranks the update.
        _ = try session.call("overlay.apply", overlay(8))

        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: overlay(6), session: session), .rejected)

        XCTAssertEqual(session.mask, overlay(8))
        XCTAssertEqual(store.loadOverlay(stationId: "station-alpha"), overlay(5))
        assertNoTemps(store)
    }

    func testFailedWriteLeavesSessionAndStorageOnLastAcceptedOverlay() throws {
        let store = SideloadStore(root: root)
        let session = FakeOverlayCore()
        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: overlay(5), session: session), .saved)
        let overlays = store.overlayURL(for: "station-alpha").deletingLastPathComponent()
        try FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: overlays.path)
        defer { try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: overlays.path) }

        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: overlay(6), session: session), .rejected)

        XCTAssertEqual(session.payloads, [overlay(5)])
        XCTAssertEqual(session.mask, overlay(5))
        XCTAssertEqual(store.loadOverlay(stationId: "station-alpha"), overlay(5))
    }

    func testFailedRenameIsReportedAndRecoveredOnColdRestart() throws {
        let fm = FileManager.default
        let store = SideloadStore(root: root)
        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: overlay(5), session: FakeOverlayCore()), .saved)
        let target = store.overlayURL(for: "station-alpha")
        // A non-empty directory in the target's place makes the final rename fail.
        try fm.removeItem(at: target)
        try fm.createDirectory(at: target, withIntermediateDirectories: true)
        try Data("x".utf8).write(to: target.appendingPathComponent("blocker"))

        let session = FakeOverlayCore()
        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: overlay(6), session: session), .appliedNotSaved)
        XCTAssertEqual(session.mask, overlay(6))

        try fm.removeItem(at: target)
        try Data(overlay(5).utf8).write(to: target)
        let restarted = FakeOverlayCore()
        store.openOverlay(stationId: "station-alpha", entryTitle: "Alpha", searchDirs: [], session: restarted)
        XCTAssertEqual(restarted.payloads, [overlay(5), overlay(6)])
        XCTAssertEqual(restarted.mask, overlay(6))
        XCTAssertEqual(store.loadOverlay(stationId: "station-alpha"), overlay(6))
        assertNoTemps(store)
    }

    func testAcceptOverlayReportingReturnsCoreReportOnlyWhenApplied() throws {
        let store = SideloadStore(root: root)
        let session = FakeOverlayCore()
        let applied = #"{"applied":true,"changed":true}"#

        XCTAssertEqual(store.acceptOverlayReporting(stationId: "station-alpha", overlayJSON: overlay(5), session: session), AcceptedOverlay(outcome: .saved, report: applied))
        // Not newer: never offered to core, so there is no report to follow.
        XCTAssertEqual(store.acceptOverlayReporting(stationId: "station-alpha", overlayJSON: overlay(4), session: session), AcceptedOverlay(outcome: .rejected, report: nil))
        // Offered, but core keeps a newer overlay it holds: its report is not followed either.
        _ = try session.call("overlay.apply", overlay(8))
        XCTAssertEqual(store.acceptOverlayReporting(stationId: "station-alpha", overlayJSON: overlay(6), session: session), AcceptedOverlay(outcome: .rejected, report: nil))
        XCTAssertEqual(store.loadOverlay(stationId: "station-alpha"), overlay(5))
        assertNoTemps(store)
    }

    func testAcceptOverlayReportingReturnsCoreReportWhenAppliedButNotSaved() throws {
        let fm = FileManager.default
        let store = SideloadStore(root: root)
        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: overlay(5), session: FakeOverlayCore()), .saved)
        let target = store.overlayURL(for: "station-alpha")
        try fm.removeItem(at: target)
        try fm.createDirectory(at: target, withIntermediateDirectories: true)
        try Data("x".utf8).write(to: target.appendingPathComponent("blocker"))
        let session = FakeOverlayCore()

        let accepted = store.acceptOverlayReporting(stationId: "station-alpha", overlayJSON: overlay(6), session: session)

        XCTAssertEqual(accepted, AcceptedOverlay(outcome: .appliedNotSaved, report: #"{"applied":true,"changed":true}"#))
        XCTAssertEqual(session.mask, overlay(6))
    }

    func testConcurrentUpdatesLeaveTheNewestStored() {
        let store = SideloadStore(root: root)
        let other = SideloadStore(root: root)
        let session = FakeOverlayCore()
        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: overlay(5), session: session), .saved)

        // While overlay 6 sits between core and its rename, overlay 7 arrives through another store.
        let racerDone = DispatchSemaphore(value: 0)
        let seven = overlay(7)
        session.afterApply = { [overlay6 = overlay(6)] payload in
            guard payload == overlay6 else { return }
            DispatchQueue.global().async {
                other.acceptOverlay(stationId: "station-alpha", overlayJSON: seven, session: session)
                racerDone.signal()
            }
            if racerDone.wait(timeout: .now() + 0.3) == .success { racerDone.signal() }
        }
        XCTAssertEqual(store.acceptOverlay(stationId: "station-alpha", overlayJSON: overlay(6), session: session), .saved)
        racerDone.wait()

        XCTAssertEqual(session.mask, overlay(7))
        XCTAssertEqual(store.loadOverlay(stationId: "station-alpha"), overlay(7))
        assertNoTemps(store)
    }

    func testTimestampParsingMatchesCore() {
        XCTAssertEqual(OverlayStamp.parseRFC3339("1970-01-01T00:00:00Z"), 0)
        XCTAssertEqual(OverlayStamp.parseRFC3339("2000-03-01T00:00:00Z"), 951_868_800_000)
        XCTAssertEqual(OverlayStamp.parseRFC3339("2026-12-04T17:16:11+09:00"), 1_796_372_171_000)
        XCTAssertEqual(OverlayStamp.parseRFC3339("2026-12-04T08:16:11.250Z"), 1_796_372_171_250)
        XCTAssertEqual(OverlayStamp.parseRFC3339("2026-12-04T08:16:11.5Z"), 1_796_372_171_500)
        XCTAssertEqual(OverlayStamp.parseRFC3339("2026-12-04 08:16:11z"), 1_796_372_171_000)
        for bad in ["2026-12-04", "2026-12-04T08:16:11", "2026-13-04T08:16:11Z", "2026-12-04T08:16:11.Z", "2026-12-04T08:16:11+0900"] {
            XCTAssertNil(OverlayStamp.parseRFC3339(bad), bad)
        }
    }

    func testThermalTierScaleCapAndFrameRateRanges() {
        XCTAssertEqual(ThermalTier(processInfoState: .nominal), .nominal)
        XCTAssertEqual(ThermalTier(processInfoState: .fair), .fair)
        XCTAssertEqual(ThermalTier(processInfoState: .serious), .serious)
        XCTAssertEqual(ThermalTier(processInfoState: .critical), .critical)

        // Gem #8: 3x phone capped at 2.0x Nominal, stepping down under thermal load.
        XCTAssertEqual(ThermalTier.nominal.cappedScale(for: 3.0), 2.0, accuracy: 0.001)
        XCTAssertEqual(ThermalTier.fair.cappedScale(for: 3.0), 1.75, accuracy: 0.001)
        XCTAssertEqual(ThermalTier.serious.cappedScale(for: 3.0), 1.5, accuracy: 0.001)
        XCTAssertEqual(ThermalTier.critical.cappedScale(for: 3.0), 1.25, accuracy: 0.001)
        XCTAssertEqual(ThermalTier.nominal.cappedScale(for: 2.0), 2.0, accuracy: 0.001)

        // CADisplayLink pacing (Doc #7 Gem 3.4):
        // - FULL: capped at 60 Hz for Nominal/Fair, 30 Hz for Serious, 15..30 (preferred 20) for Critical.
        // - SLOW: 30 Hz Nominal, 20 Hz Fair, 15 Hz (15..20) Serious/Critical.
        let fullNominal = ThermalTier.nominal.frameRateRange(for: .full)
        XCTAssertEqual(fullNominal.minimum, 30)
        XCTAssertEqual(fullNominal.maximum, 60)
        XCTAssertEqual(fullNominal.preferred, 60)
        let fullFair = ThermalTier.fair.frameRateRange(for: .full)
        XCTAssertEqual(fullFair.minimum, 30)
        XCTAssertEqual(fullFair.maximum, 60)
        XCTAssertEqual(fullFair.preferred, 60)
        let fullSerious = ThermalTier.serious.frameRateRange(for: .full)
        XCTAssertEqual(fullSerious.minimum, 20)
        XCTAssertEqual(fullSerious.maximum, 30)
        XCTAssertEqual(fullSerious.preferred, 30)
        let fullCritical = ThermalTier.critical.frameRateRange(for: .full)
        XCTAssertEqual(fullCritical.minimum, 15)
        XCTAssertEqual(fullCritical.maximum, 30)
        XCTAssertEqual(fullCritical.preferred, 20)
        let slowNominal = ThermalTier.nominal.frameRateRange(for: .slow)
        XCTAssertEqual(slowNominal.minimum, 15)
        XCTAssertEqual(slowNominal.maximum, 30)
        XCTAssertEqual(slowNominal.preferred, 30)
        let slowFair = ThermalTier.fair.frameRateRange(for: .slow)
        XCTAssertEqual(slowFair.minimum, 15)
        XCTAssertEqual(slowFair.maximum, 30)
        XCTAssertEqual(slowFair.preferred, 20)
        let slowSerious = ThermalTier.serious.frameRateRange(for: .slow)
        XCTAssertEqual(slowSerious.minimum, 15)
        XCTAssertEqual(slowSerious.maximum, 20)
        XCTAssertEqual(slowSerious.preferred, 15)
        let slowCritical = ThermalTier.critical.frameRateRange(for: .slow)
        XCTAssertEqual(slowCritical.minimum, 15)
        XCTAssertEqual(slowCritical.maximum, 20)
        XCTAssertEqual(slowCritical.preferred, 15)
    }
}
