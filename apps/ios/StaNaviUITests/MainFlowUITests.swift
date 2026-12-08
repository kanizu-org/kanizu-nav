import XCTest

/// Walks the main flow on the bundled synthetic station and attaches a
/// screenshot at each step: map, 3D, a floor, search, detail, both route
/// profiles, navigation with the demo walk, background and back, the menu,
/// the end of the trip back on the 2D station view, and a route preview
/// started from the 3D view.
///
/// Whether the map itself drew is read from `map.diagnostics` (the app's frame
/// counters, shown with `-KNZDiagnostics YES`), attached as text and asserted:
/// the surface attaches, and frames keep reaching the screen through normal
/// use and again after the app comes back from the background.
final class MainFlowUITests: XCTestCase {
    private var app: XCUIApplication!

    override func setUpWithError() throws {
        continueAfterFailure = false
        app = XCUIApplication()
        app.launchArguments += [
            "-KNZDiagnostics", "YES",
            "-kanizu_terms_accepted_v1", "YES",
            "-kanizu_tutorial_seen_v1", "YES",
            "-knz.liveSensorsEnabled", "NO",
            "-knz.showDemoControls", "NO",
            "-AppleLanguages", "(en)",
            "-AppleLocale", "en_US",
        ]
        app.launch()
    }

    private func shot(_ name: String) {
        let attachment = XCTAttachment(screenshot: app.screenshot())
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }

    private func note(_ name: String, _ text: String) {
        let attachment = XCTAttachment(string: text)
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }

    private func diagnostics() -> String {
        let element = app.staticTexts["map.diagnostics"]
        return element.exists ? element.label : "map.diagnostics not shown"
    }

    /// The `presented=` frame counter in a diagnostics line.
    private func presented(_ diagnostics: String) -> Int? {
        diagnostics.split(separator: " ").first { $0.hasPrefix("presented=") }.flatMap { Int($0.dropFirst("presented=".count)) }
    }

    /// The traveller dot's point (`dot=x,y`, in points) in a diagnostics line.
    private func dot(_ diagnostics: String) -> CGPoint? {
        guard let field = diagnostics.split(separator: " ").first(where: { $0.hasPrefix("dot=") }) else { return nil }
        let xy = field.dropFirst("dot=".count).split(separator: ",").compactMap { Double($0) }
        return xy.count == 2 ? CGPoint(x: xy[0], y: xy[1]) : nil
    }

    private func assertAttached(_ diagnostics: String, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertTrue(diagnostics.contains("attach=ok"), "the map surface attached: \(diagnostics)", file: file, line: line)
    }

    private func element(_ identifier: String) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: identifier).firstMatch
    }

    @discardableResult
    private func waitFor(_ identifier: String, timeout: TimeInterval = 10, file: StaticString = #filePath, line: UInt = #line) -> XCUIElement {
        let target = element(identifier)
        XCTAssertTrue(target.waitForExistence(timeout: timeout), "\(identifier) did not appear", file: file, line: line)
        return target
    }

    private func tap(_ identifier: String, file: StaticString = #filePath, line: UInt = #line) {
        waitFor(identifier, file: file, line: line).tap()
    }

    @discardableResult
    private func scrollTo(_ identifier: String, maxSwipes: Int = 8, file: StaticString = #filePath, line: UInt = #line) -> XCUIElement {
        let target = element(identifier)
        if target.waitForExistence(timeout: 1) && target.isHittable {
            return target
        }
        for _ in 0..<maxSwipes {
            let container: XCUIElement
            if app.collectionViews.firstMatch.exists {
                container = app.collectionViews.firstMatch
            } else if app.scrollViews.firstMatch.exists {
                container = app.scrollViews.firstMatch
            } else {
                container = app!
            }
            container.swipeUp()
            if target.exists && target.isHittable {
                return target
            }
        }
        return waitFor(identifier, file: file, line: line)
    }

    func testMainFlow() throws {
        // 1. The station loads: the map, the search field and the floor rail.
        waitFor("topbar.search", timeout: 60)
        waitFor("floor.1F", timeout: 30)
        XCTAssertTrue(element("map").exists)
        sleep(2)
        let loaded = diagnostics()
        note("diagnostics-1-loaded", loaded)
        assertAttached(loaded)
        let loadedFrames = try XCTUnwrap(presented(loaded), loaded)
        shot("01-map-2d")

        // 2. 3D, then a floor.
        tap("map.mode")
        sleep(2)
        XCTAssertEqual(element("map.mode").label, "Switch to 2D")
        shot("02-map-3d")
        tap("floor.2F")
        sleep(1)
        XCTAssertTrue(element("floor.2F").isSelected)
        shot("03-floor-2f")
        tap("map.mode")
        sleep(1)

        // 3. Search for the cafe.
        tap("topbar.search")
        let field = waitFor("search.field")
        field.tap()
        field.typeText("cafe")
        waitFor("search.result.poi-cafe")
        shot("04-search")
        tap("search.result.poi-cafe")

        // 4. The place, then directions.
        waitFor("detail.title")
        sleep(1)
        shot("05-detail")
        tap("detail.directions")

        // 5. Route preview: shortest, then step-free.
        waitFor("preview.start")
        sleep(2)
        shot("06-preview-shortest")
        tap("preview.profile.step_free")
        sleep(2)
        XCTAssertTrue(element("preview.profile.step_free").isSelected)
        shot("07-preview-step-free")
        XCTAssertFalse(element("preview.refused").exists, "the synthetic station has a step-free way to the cafe")

        // 6. Turn-by-turn with the demo walk (clean production UI: scrubber hidden by default).
        tap("preview.start")
        waitFor("nav.end")
        waitFor("nav.banner")
        XCTAssertFalse(element("nav.demo.controls").exists, "demo scrubber is hidden by default")
        XCTAssertFalse(element("nav.progress").exists, "simulation progress bar is hidden by default")
        sleep(1)
        shot("08-nav-start")
        let before = element("nav.distance").label
        sleep(5)
        let after = element("nav.distance").label
        note("walk-progress", "distance \(before) -> \(after)")
        XCTAssertNotEqual(before, after, "the demo walk moves the traveller smoothly even with scrubber hidden")
        shot("09-nav-walking")
        let walking = diagnostics()
        note("diagnostics-2-walking", walking)
        let walkingFrames = try XCTUnwrap(presented(walking), walking)
        XCTAssertGreaterThan(walkingFrames, loadedFrames, "frames reach the screen as the app is used")

        // 7. Background and foreground mid-trip: the map suspends and resumes, the trip carries on.
        XCUIDevice.shared.press(.home)
        sleep(2)
        app.activate()
        waitFor("nav.end", timeout: 15)
        sleep(2)
        let resumed = diagnostics()
        note("diagnostics-3-after-resume", resumed)
        assertAttached(resumed)
        XCTAssertGreaterThan(try XCTUnwrap(presented(resumed), resumed), walkingFrames, "frames reach the screen again after the background")
        shot("10-after-resume")

        // 8. The menu: pause the walk.
        tap("topbar.menu")
        let pause = scrollTo("menu.playpause")
        shot("11-menu")
        pause.tap()
        tap("menu.done")
        sleep(1)

        // 9. End the trip: back to the 2D station view.
        tap("nav.end")
        waitFor("topbar.search")
        sleep(2)
        XCTAssertFalse(element("nav.end").exists)
        XCTAssertEqual(element("map.mode").label, "Switch to 3D", "the trip ends on the 2D station view")
        shot("12-trip-ended")
        let ended = diagnostics()
        note("diagnostics-4-end", ended)
        assertAttached(ended)

        // 10. A route preview started from the 3D view: the route starts at the traveller (at the cafe
        // now), and once the sheet has settled at its preview height that start is framed above it.
        tap("map.mode")
        sleep(2)
        tap("topbar.search")
        let again = waitFor("search.field")
        again.tap()
        again.typeText("gate")
        tap("search.result.poi-gate")
        waitFor("detail.title")
        sleep(1)
        tap("detail.directions")
        let title = waitFor("preview.title")
        sleep(3)
        shot("13-preview-from-3d")
        let previewed = diagnostics()
        note("diagnostics-5-preview-from-3d", previewed)
        let start = try XCTUnwrap(dot(previewed), previewed)
        XCTAssertLessThan(start.y, title.frame.minY - 24, "the route's start is above the sheet: \(previewed), sheet title at \(title.frame)")
        XCTAssertGreaterThan(start.y, 0, previewed)
    }

    func testRouteEndpointPickerSwapAndOptions() throws {
        waitFor("topbar.search", timeout: 60)
        tap("topbar.search")
        let field = waitFor("search.field")
        field.tap()
        field.typeText("cafe")
        tap("search.result.poi-cafe")
        waitFor("detail.title")
        tap("detail.directions")

        // Preview opens with interactive From/To rows, Swap, Fastest/Shortest/Step-free, Prefer indoors, and summary.
        waitFor("preview.from")
        waitFor("preview.to")
        waitFor("preview.swap")
        waitFor("preview.summary")

        // Edit From via endpoint search -> pick gate.
        tap("preview.from")
        waitFor("search.purposeTitle")
        waitFor("search.shortcut.currentLocation")
        waitFor("search.shortcut.pickOnMap")
        let fromField = waitFor("search.field")
        fromField.tap()
        fromField.typeText("gate")
        tap("search.result.poi-gate")
        waitFor("preview.start")

        // Swap From and To, toggle Prefer indoors, and select Fastest.
        tap("preview.swap")
        waitFor("preview.start")
        tap("preview.profile.fastest")
        let indoor = waitFor("preview.preferIndoor")
        (indoor.switches.firstMatch.exists ? indoor.switches.firstMatch : indoor).tap()
        waitFor("preview.start")

        // Enter Pick on map for To, then cancel back to preview.
        tap("preview.to")
        tap("search.shortcut.pickOnMap")
        waitFor("pick.confirm")
        sleep(1)
        shot("14-pick-on-map")
        tap("pick.cancel")
        waitFor("preview.start")
    }
}
