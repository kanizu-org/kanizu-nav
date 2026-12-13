import Foundation
@testable import StaNavi

/// A straight-then-turn route on 1F of an invented station: 30 m north, then
/// 40 m east. Shaped like what `route.plan` returns, trimmed to what the shell reads.
let guidanceJSON = """
{"cumulative_m":[0.0,30.0,30.0,70.0],
 "points":[{"level":1,"xyz":[0.0,0.0,0.0]},{"level":1,"xyz":[0.0,30.0,0.0]},{"level":1,"xyz":[0.0,30.0,0.0]},{"level":1,"xyz":[40.0,30.0,0.0]}],
 "steps":[
  {"instruction":{"ja":"現在地から出発","en":"Start from your location"},"maneuver":"start","distance_m":0.0,"cumulative_m":0.0,"level_id":"level-1f"},
  {"instruction":{"ja":"30m進む","en":"Walk 30 m"},"maneuver":"continue","distance_m":30.0,"cumulative_m":30.0,"level_id":"level-1f"},
  {"instruction":{"ja":"右に曲がり40m進む","en":"Turn right, walk 40 m"},"maneuver":"turn","distance_m":40.0,"cumulative_m":70.0,"level_id":"level-1f"},
  {"instruction":{"ja":"到着","en":"Arrive"},"maneuver":"arrive","distance_m":0.0,"cumulative_m":70.0,"level_id":"level-1f"}],
 "summary":{"distance_m":70.0,"duration_s":60.0,"level_ids":["level-1f"],"gates":0,"outdoor_m":0.0,"step_free":false}}
"""

let packageInfoJSON = """
{"station_id":"synthetic","name":{"ja":"テスト駅","en":"Test Station"},"generation":1,"schema_version":"1.2",
 "levels":[{"level_id":"level-b1f","floor":0,"name":{"ja":"B1F","en":"B1F"},"short_name":"B1F","ordinal":-1,"z_m":-6.0},
           {"level_id":"level-1f","floor":1,"name":{"ja":"1F","en":"1F"},"short_name":"1F","ordinal":0,"z_m":0.0}],
 "floors":[{"canonical_level_id":"level-b1f","level_ids":["level-b1f"],"short_name":"B1F","z_m":-6.0},
           {"canonical_level_id":"level-1f","level_ids":["level-1f"],"short_name":"1F","z_m":0.0}],
 "some_future_field":{"ignored":true}}
"""

let poisJSON = """
[{"poi_id":"poi-cafe","name":{"ja":"カフェ","en":"Cafe"},"category":"room","level_id":"level-1f","node_id":3,"xyz":[40.0,30.0,0.0],"step_free_reachable":true},
 {"poi_id":"poi-exit","name":{"ja":"南口","en":"South Exit"},"category":"exit","level_id":"level-1f","node_id":1,"xyz":[0.0,0.0,0.0],"step_free_reachable":true},
 {"poi_id":"poi-staff","name":{"ja":"事務室","en":"Office"},"category":"room","level_id":"level-1f","hidden":true}]
"""

/// What `route.plan` guides when the destination is the traveller's own node: start and arrive, no distance.
let zeroLengthGuidanceJSON = """
{"cumulative_m":[0.0],
 "points":[{"level":1,"xyz":[0.0,0.0,0.0]}],
 "steps":[
  {"instruction":{"ja":"現在地から出発","en":"Start from your location"},"maneuver":"start","distance_m":0.0,"cumulative_m":0.0,"level_id":"level-1f"},
  {"instruction":{"ja":"到着","en":"Arrive"},"maneuver":"arrive","distance_m":0.0,"cumulative_m":0.0,"level_id":"level-1f"}]}
"""

func estimateJSON(_ x: Double, _ y: Double, seq: Int, level: String = "level-1f", floor: String = "1F", headingDeg: Double? = nil) -> String {
    let headingPart = headingDeg.map { #","heading_deg":\#($0)"# } ?? ""
    return #"{"xyz":[\#(x),\#(y),0.0],"level_id":"\#(level)","floor_short_name":"\#(floor)","seq":\#(seq),"accuracy_m":1.5\#(headingPart),"tier":"manual"}"#
}

typealias Call = (method: String, payload: [String: Any]?)

private func parse(_ payload: String) -> [String: Any]? {
    guard !payload.isBlank else { return nil }
    return (try? JSONSerialization.jsonObject(with: Data(payload.utf8))) as? [String: Any]
}

/// Answers session methods like the core does for the route above; records every call.
/// With `turnToB1f`, the leg after the corner is on B1F: a trip that changes storey.
final class FakeSession: JSONCaller {
    var stepFreeRefused = false
    var noRouteRefused = false
    var turnToB1f = false
    var routePlanErrorCode: String? = nil
    var navStateOverrideJSON: String? = nil
    var guidanceOverrideJSON: String? = nil
    var detourGuidanceJSON: String? = nil
    var estimateHeadingDeg: Double? = nil
    var quickPickProgressM: Double = 35.0
    var pinProgressM: Double = 42.0
    var scanAnchorJSON: String? = nil
    /// What every route (`route.plan`) and the active one (`route.warnings`) cannot vouch for.
    var staleOverlay = false
    var widthUnverified = false
    /// The core has withdrawn the route under a blocked trip, as it answers then: `route.warnings`
    /// and `position.scrub` fail with `no_active_route`, `nav.step_through.*` with `invalid_state`,
    /// and fixes measure no `route_progress`.
    var noActiveRoute = false
    /// Where live sensors (`position.sensors`) put the traveller, instead of on the route.
    var sensorFix: (Double, Double)? = nil
    /// `nav.confirm_floor` fails with this error code, as the core does when it cannot place the traveller.
    var confirmFloorErrorCode: String? = nil
    /// Replaces the `nav.start` reply (a stale preview the core replanned or refused).
    var navStartJSON: String? = nil
    /// `nav.start` fails with this error code, as the core does when no route is active.
    var navStartErrorCode: String? = nil
    /// Extra members for `position.scrub` replies, such as a route replacement's `route_revision` and `guidance`.
    var scrubExtraJSON = ""
    /// Extra members for `position.pin` and `position.sensors` replies, such as the trip's `route_revision`.
    var fixExtraJSON = ""
    /// Replaces the `nav.reroute.accept` reply ("Try again" on a blocked trip).
    var navRerouteAcceptJSON: String? = nil
    /// Extra members for `nav.tick` replies, such as a `route_revision` moved elsewhere.
    var navTickExtraJSON = ""
    /// The `nav.guidance` reply.
    var navGuidanceJSON = #"{"guidance":\#(guidanceJSON),"route_revision":1}"#
    var categoriesJSON = #"{"has_zones":false,"chips":[{"id":"restroom","label":{"ja":"トイレ","en":"Restrooms"},"icon_id":"poi_default_toilet","count":0,"is_quick":true},{"id":"cafe","label":{"ja":"カフェ","en":"Cafe"},"icon_id":"poi_default_shop","count":1,"is_quick":true}],"categories":[{"id":"cafe","label":{"ja":"カフェ","en":"Cafe"},"icon_id":"poi_default_shop","count":1,"is_quick":true},{"id":"exit","label":{"ja":"出口","en":"Exits"},"icon_id":"poi_default_gate","count":1,"is_quick":false}]}"#
    var searchHitsJSON: String? = nil
    private(set) var calls: [Call] = []
    private var seq = 0
    private var navSeq = 0
    private var navActive = false
    private var navPaused = false
    private var navStepIndex = 1
    private var navProgressM = 0.0
    private var navLocale = "ja"

    private func navStateJSON(
        phaseKind: String? = nil,
        progressM: Double? = nil,
        stepIndex: Int? = nil,
        promptJSON: String? = nil
    ) -> String {
        if let override = navStateOverrideJSON { return override }
        navSeq += 1
        let p = progressM ?? navProgressM
        let step = stepIndex ?? navStepIndex
        let phase = phaseKind ?? (navPaused ? "paused" : (p >= 69.95 ? "arrived" : "guiding"))
        let remainingM = max(0.0, 70.0 - p)
        let remainingS = remainingM / 1.3
        let progress = min(max(p / 70.0, 0.0), 1.0)
        // Quantize countdown_m in 5 m steps like Rust knz-nav so routine frames don't churn the banner.
        let countdownM = Int((remainingM / 5.0).rounded()) * 5
        let tone = phase == "arrived" ? "success" : (phase == "paused" || phase == "off_route" || phase == "wrong_floor" ? "attention" : "route")
        let glyph = phase == "arrived" ? "arrive" : (phase == "off_route" || phase == "wrong_floor" ? "warning" : "continue")
        let primaryText = navLocale == "en" ? "Continue toward Cafe" : "カフェ方面へ直進"
        let promptPart = promptJSON.map { #","prompt":\#($0)"# } ?? ""
        return #"{"seq":\#(navSeq),"fence":{"package_generation":1,"overlay_revision":0},"mode":"live","phase":{"kind":"\#(phase)"},"confidence":"high","banner":{"glyph":"\#(glyph)","countdown_m":\#(countdownM),"approximate":false,"primary":{"text":"\#(primaryText)","lang":"\#(navLocale)"},"tone":"\#(tone)","anchors":["カフェ"],"anchor_ja":"カフェ"},"hud":{"remaining_m":\#(remainingM),"remaining_s":\#(remainingS),"progress":\#(progress),"floor_changes_left":0,"strip":[{"level_id":"level-1f","short_name":"1F","share":1.0}],"strip_at":\#(progress)}\#(promptPart),"cues":[],"step_index":\#(step),"step_count":4,"progress_m":\#(p),"locale":"\#(navLocale)","voice":"mute"}"#
    }

    func call(_ method: String, _ payload: String) throws -> String {
        let body = parse(payload)
        calls.append((method, body))
        switch method {
        case "position.pin":
            seq += 1
            if navActive && noActiveRoute {
                return #"{"estimate":\#(estimateJSON(0, 0, seq: seq)),"nav":\#(navStateJSON(progressM: navProgressM))\#(fixExtraJSON)}"#
            }
            if navActive {
                let p = pinProgressM
                navProgressM = p
                let (x, y) = p <= 30 ? (0.0, p) : (p - 30, 30.0)
                return #"{"estimate":\#(estimateJSON(x, y, seq: seq)),"route_progress":{"progress_m":\#(p),"remaining_m":\#(max(0, 70 - p)),"remaining_s":\#(max(0, 70 - p) / 1.2),"step_index":2,"state":"on_route","matched_xyz":[\#(x),\#(y),0.0]},"nav":\#(navStateJSON(progressM: p))\#(fixExtraJSON)}"#
            }
            return #"{"estimate":\#(estimateJSON(0, 0, seq: seq))}"#
        case "position.quick_pick":
            seq += 1
            let p = quickPickProgressM
            navProgressM = p
            let (x, y) = p <= 30 ? (0.0, p) : (p - 30, 30.0)
            let navPart = navActive ? #","nav":\#(navStateJSON(progressM: p))"# : ""
            return #"{"estimate":\#(estimateJSON(x, y, seq: seq)),"route_progress":{"progress_m":\#(p),"remaining_m":\#(max(0, 70 - p)),"remaining_s":\#(max(0, 70 - p) / 1.2),"step_index":2,"state":"on_route","matched_xyz":[\#(x),\#(y),0.0]}\#(navPart)}"#
        case "route.plan":
            if let code = routePlanErrorCode {
                throw KnzError(code: code, message: "simulated \(code)")
            }
            let profile = body?["profile"] as? String ?? ""
            let guided = body?["guidance"] as? Bool ?? true
            let fromObj = body?["from"] as? [String: Any]
            let fromAtOrigin = fromObj?.string("poi_id") == "poi-exit" ||
                (fromObj?.double("x") == 0.0 && fromObj?.double("y") == 0.0)
            let toExit = (body?["to"] as? [String: Any])?["poi_id"] as? String == "poi-exit"
            let (distance, guidance) = (fromAtOrigin && toExit) ? (0.0, zeroLengthGuidanceJSON) : (70.0, guidanceOverrideJSON ?? guidanceJSON)
            if noRouteRefused {
                return #"{"outcome":"no_route","fence":{"package_generation":1,"overlay_revision":1}}"#
            }
            if profile == "step_free" && stepFreeRefused {
                return #"{"outcome":"step_free_blocked_by_outage","fence":{"package_generation":1,"overlay_revision":1}}"#
            }
            let guidancePart = guided ? #","guidance":\#(guidance)"# : ""
            let stepFree = profile == "step_free"
            return #"{"outcome":"route","distance_m":\#(distance),"duration_s":60.0,"profile":"\#(profile)","step_free":\#(stepFree),"stale_overlay_warning":\#(staleOverlay),"width_unverified":\#(widthUnverified)\#(guidancePart)}"#
        case "route.warnings":
            if noActiveRoute { throw KnzError(code: "no_active_route", message: "no route is active") }
            return #"{"stale_overlay_warning":\#(staleOverlay),"width_unverified":\#(widthUnverified)}"#
        case "position.scrub":
            if noActiveRoute { throw KnzError(code: "no_active_route", message: "there is no active guidance to scrub along") }
            let p = (body?["progress_m"] as? NSNumber)?.doubleValue ?? 0
            navProgressM = p
            let (x, y) = p <= 30 ? (0.0, p) : (p - 30, 30.0)
            seq += 1
            let estimate = turnToB1f && p > 30
                ? estimateJSON(x, y, seq: seq, level: "level-b1f", floor: "B1F", headingDeg: estimateHeadingDeg)
                : estimateJSON(x, y, seq: seq, headingDeg: estimateHeadingDeg)
            let navPart = navActive ? #","nav":\#(navStateJSON(progressM: p))"# : ""
            return #"{"estimate":\#(estimate),"route_progress":{"progress_m":\#(p),"remaining_m":\#(70 - p),"remaining_s":\#((70 - p) / 1.2),"step_index":1,"state":"on_route","matched_xyz":[\#(x),\#(y),0.0]}\#(navPart)\#(scrubExtraJSON)}"#
        case "position.scan_anchor":
            if let scanAnchorJSON { return scanAnchorJSON }
            throw KnzError(code: "unknown_anchor", message: "unknown anchor")
        case "position.confirm_floor":
            seq += 1
            let levelId = body?.string("level_id") ?? "level-1f"
            let floorName = levelId == "level-b1f" ? "B1F" : "1F"
            return #"{"estimate":\#(estimateJSON(0, 0, seq: seq, level: levelId, floor: floorName))}"#
        case "position.confirm_zone":
            seq += 1
            return #"{"estimate":\#(estimateJSON(0, 0, seq: seq))}"#
        case "position.reset":
            return "{}"
        case "nav.start":
            if let code = navStartErrorCode { throw KnzError(code: code, message: "simulated \(code)") }
            navActive = true
            navPaused = false
            navStepIndex = 1
            navProgressM = 0
            if let locale = body?.string("locale") { navLocale = locale }
            if let navStartJSON { return navStartJSON }
            return #"{"nav":\#(navStateJSON(phaseKind: "guiding", progressM: 0, stepIndex: 1))}"#
        case "nav.state":
            return #"{"nav":\#(navStateJSON())}"#
        case "nav.tick":
            return #"{"nav":\#(navStateJSON())\#(navTickExtraJSON)}"#
        case "nav.pause":
            navPaused = true
            return #"{"nav":\#(navStateJSON(phaseKind: "paused"))}"#
        case "nav.resume":
            navPaused = false
            return #"{"nav":\#(navStateJSON(phaseKind: "guiding"))}"#
        case "nav.end":
            navActive = false
            navPaused = false
            return #"{"nav":\#(navStateJSON(phaseKind: "ended"))}"#
        case "nav.undo_end":
            navActive = true
            return #"{"nav":\#(navStateJSON(phaseKind: "guiding"))}"#
        case "nav.step_through.next" where noActiveRoute, "nav.step_through.prev" where noActiveRoute:
            throw KnzError(code: "invalid_state", message: "a blocked trip has no step to page to")
        case "nav.step_through.next":
            navStepIndex = min(navStepIndex + 1, 3)
            navProgressM = navStepIndex >= 2 ? 30.0 : 0.0
            return #"{"nav":\#(navStateJSON(progressM: navProgressM, stepIndex: navStepIndex))}"#
        case "nav.step_through.prev":
            navStepIndex = max(navStepIndex - 1, 0)
            navProgressM = navStepIndex >= 2 ? 30.0 : 0.0
            return #"{"nav":\#(navStateJSON(progressM: navProgressM, stepIndex: navStepIndex))}"#
        case "nav.guidance":
            return navGuidanceJSON
        case "nav.confirm_floor", "nav.reroute.accept":
            if method == "nav.reroute.accept", let navRerouteAcceptJSON { return navRerouteAcceptJSON }
            if method == "nav.confirm_floor", let code = confirmFloorErrorCode {
                throw KnzError(code: code, message: "simulated \(code)")
            }
            return #"{"outcome":"route","nav":\#(navStateJSON(phaseKind: "guiding")),"guidance":\#(guidanceJSON)}"#
        case "nav.reroute.decline":
            return #"{"nav":\#(navStateJSON(phaseKind: "guiding"))}"#
        case "nav.confirm_arrival":
            navProgressM = 70.0
            return #"{"nav":\#(navStateJSON(phaseKind: "arrived", progressM: 70.0, stepIndex: 3))}"#
        case "nav.set_options":
            if let locale = body?.string("locale") { navLocale = locale }
            if noRouteRefused {
                return #"{"outcome":"no_route","nav":\#(navStateJSON())}"#
            }
            if body?.string("profile") == "step_free" && stepFreeRefused {
                return #"{"outcome":"step_free_blocked_by_outage","nav":\#(navStateJSON(promptJSON: #"{"kind":"step_free_blocked"}"#))}"#
            }
            return #"{"outcome":"route","nav":\#(navStateJSON()),"guidance":\#(guidanceJSON)}"#
        case "route.reroute_avoiding":
            let req = body?["request"] as? [String: Any]
            let profile = req?["profile"] as? String ?? "fastest"
            if noRouteRefused {
                navActive = false
                return #"{"outcome":"no_route","fence":{"package_generation":1,"overlay_revision":2}}"#
            }
            if profile == "step_free" && stepFreeRefused {
                navActive = false
                return #"{"outcome":"step_free_blocked_by_outage","fence":{"package_generation":1,"overlay_revision":2}}"#
            }
            navProgressM = 0
            navStepIndex = 1
            let detour = detourGuidanceJSON ?? guidanceJSON
            let stepFree = profile == "step_free"
            return #"{"outcome":"route","distance_m":90.0,"duration_s":75.0,"profile":"\#(profile)","step_free":\#(stepFree),"guidance":\#(detour)}"#
        case "asset.block":
            return #"{"fence":{"package_generation":1,"overlay_revision":1}}"#
        case "position.sensors":
            seq += 1
            let p = navProgressM
            let (x, y) = sensorFix ?? (p <= 30 ? (0.0, p) : (p - 30, 30.0))
            let estimate = estimateJSON(x, y, seq: seq, headingDeg: estimateHeadingDeg)
            let navPart = navActive ? #","nav":\#(navStateJSON(progressM: p))"# : ""
            let progressPart = noActiveRoute ? "" : #","route_progress":{"progress_m":\#(p),"remaining_m":\#(max(0, 70 - p)),"remaining_s":\#(max(0, 70 - p) / 1.2),"step_index":\#(navStepIndex),"state":"on_route","matched_xyz":[\#(x),\#(y),0.0]}"#
            return #"{"estimate":\#(estimate)\#(progressPart)\#(navPart)\#(fixExtraJSON)}"#
        case "search.categories":
            return categoriesJSON
        case "search.query":
            if let custom = searchHitsJSON { return custom }
            return #"{"hits":[{"poi_id":"poi-cafe","name":{"ja":"カフェ","en":"Cafe"},"category":"room","stanavi_icon":"poi_default_shop","level_id":"level-1f","score":80.0}]}"#
        case "route.clear":
            return #"{"fence":{"package_generation":1,"overlay_revision":0}}"#
        case "content.load_sidecar":
            if body?["path"] as? String == brokenSidecarPath {
                throw KnzError(code: "not_a_zip", message: "simulated")
            }
            sidecarLoaded = true
            return contentSummaryJSON(body?["lang"] as? String ?? "en")
        case "content.summary":
            return contentSummaryJSON(body?["lang"] as? String ?? "en")
        case "content.clear_sidecar":
            let was = sidecarLoaded
            sidecarLoaded = false
            return #"{"cleared":\#(was)}"#
        case "content.image":
            if sidecarLoaded && body?["poi_id"] as? String == "poi-cafe" {
                return #"{"image":{"path":"images/cafe.jpg","base64":"AQID"}}"#
            }
            return #"{"image":null}"#
        default:
            throw KnzError(code: "unknown_method", message: "unexpected session method \(method)")
        }
    }

    /// Whether `content.load_sidecar` took a sidecar that is still loaded.
    var sidecarLoaded = false

    /// What `content.summary` answers for the invented sidecar: the cafe only, its text in `lang`.
    private func contentSummaryJSON(_ lang: String) -> String {
        guard sidecarLoaded else { return #"{"loaded":false,"matched":0,"unmatched":0,"rejected_images":0,"records":[]}"# }
        let summary = lang == "ja" ? "自家焙煎のコーヒー" : "House-roasted coffee"
        return #"{"loaded":true,"matched":1,"unmatched":1,"rejected_images":0,"records":[{"poi_id":"poi-cafe","summary":"\#(summary)","hours":"07:00-21:00","hero_image":"images/cafe.jpg","badges":["wifi","power"]}]}"#
    }

    func count(_ method: String) -> Int { calls.filter { $0.method == method }.count }
    func last(_ method: String) -> [String: Any]? { calls.last { $0.method == method }?.payload }
}

/// A sidecar path `FakeSession` refuses as not a zip.
let brokenSidecarPath = "/sidecars/broken.sidecar.zip"

/// What `map.route_floors` reports for a trip that walks 1F, then takes the stairs down to B1F.
let routeFloorsJSON = """
{"floors":[
  {"leg_index":0,"level_id":"level-1f","floor_index":1,"short_name":"1F","prev_anchor":null,
   "next_anchor":{"east_m":40.0,"north_m":30.0,"to_level_id":"level-b1f","to_floor_index":0,"connector":"stairs"}},
  {"leg_index":1,"level_id":"level-b1f","floor_index":0,"short_name":"B1F",
   "prev_anchor":{"east_m":42.0,"north_m":30.0,"to_level_id":"level-1f","to_floor_index":1,"connector":"stairs"},"next_anchor":null}]}
"""

/// Records map calls; answers picks with `pickJSON`, and any method in `responses` with its answer.
final class FakeMap: JSONCaller {
    var pickJSON = #"{"hit":null}"#
    var responses: [String: String] = [:]
    private(set) var calls: [Call] = []

    func call(_ method: String, _ payload: String) throws -> String {
        calls.append((method, parse(payload)))
        if let answer = responses[method] { return answer }
        return method == "map.pick" ? pickJSON : #"{"active_floor":1,"level_id":"level-1f","mode":"plan_2d"}"#
    }

    func count(_ method: String) -> Int { calls.filter { $0.method == method }.count }
    func last(_ method: String) -> [String: Any]? { calls.last { $0.method == method }?.payload }
}

extension Dictionary where Key == String, Value == Any {
    func double(_ key: String) -> Double? { (self[key] as? NSNumber)?.doubleValue }
    func string(_ key: String) -> String? { self[key] as? String }
    func bool(_ key: String) -> Bool? { self[key] as? Bool }
    func object(_ key: String) -> [String: Any]? { self[key] as? [String: Any] }
}
