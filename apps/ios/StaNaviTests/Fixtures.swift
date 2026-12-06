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

func estimateJSON(_ x: Double, _ y: Double, seq: Int, level: String = "level-1f", floor: String = "1F") -> String {
    #"{"xyz":[\#(x),\#(y),0.0],"level_id":"\#(level)","floor_short_name":"\#(floor)","seq":\#(seq),"accuracy_m":1.5,"tier":"manual"}"#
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
    var turnToB1f = false
    var routePlanErrorCode: String? = nil
    var categoriesJSON = #"{"has_zones":false,"chips":[{"id":"restroom","label":{"ja":"トイレ","en":"Restrooms"},"icon_id":"poi_default_toilet","count":0,"is_quick":true},{"id":"cafe","label":{"ja":"カフェ","en":"Cafe"},"icon_id":"poi_default_shop","count":1,"is_quick":true}],"categories":[{"id":"cafe","label":{"ja":"カフェ","en":"Cafe"},"icon_id":"poi_default_shop","count":1,"is_quick":true},{"id":"exit","label":{"ja":"出口","en":"Exits"},"icon_id":"poi_default_gate","count":1,"is_quick":false}]}"#
    var searchHitsJSON: String? = nil
    private(set) var calls: [Call] = []
    private var seq = 0

    func call(_ method: String, _ payload: String) throws -> String {
        let body = parse(payload)
        calls.append((method, body))
        switch method {
        case "position.pin":
            seq += 1
            return #"{"estimate":\#(estimateJSON(0, 0, seq: seq))}"#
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
            let (distance, guidance) = (fromAtOrigin && toExit) ? (0.0, zeroLengthGuidanceJSON) : (70.0, guidanceJSON)
            if profile == "step_free" && stepFreeRefused {
                return #"{"outcome":"step_free_blocked_by_outage","fence":{"package_generation":1,"overlay_revision":1}}"#
            }
            let guidancePart = guided ? #","guidance":\#(guidance)"# : ""
            let stepFree = profile == "step_free"
            return #"{"outcome":"route","distance_m":\#(distance),"duration_s":60.0,"profile":"\#(profile)","step_free":\#(stepFree)\#(guidancePart)}"#
        case "position.scrub":
            let p = (body?["progress_m"] as? NSNumber)?.doubleValue ?? 0
            let (x, y) = p <= 30 ? (0.0, p) : (p - 30, 30.0)
            seq += 1
            let estimate = turnToB1f && p > 30
                ? estimateJSON(x, y, seq: seq, level: "level-b1f", floor: "B1F")
                : estimateJSON(x, y, seq: seq)
            return #"{"estimate":\#(estimate),"route_progress":{"progress_m":\#(p),"remaining_m":\#(70 - p),"remaining_s":\#((70 - p) / 1.2),"step_index":1,"state":"on_route","matched_xyz":[\#(x),\#(y),0.0]}}"#
        case "search.categories":
            return categoriesJSON
        case "search.query":
            if let custom = searchHitsJSON { return custom }
            return #"{"hits":[{"poi_id":"poi-cafe","name":{"ja":"カフェ","en":"Cafe"},"category":"room","stanavi_icon":"poi_default_shop","level_id":"level-1f","score":80.0}]}"#
        case "route.clear":
            return #"{"fence":{"package_generation":1,"overlay_revision":0}}"#
        default:
            throw KnzError(code: "unknown_method", message: "unexpected session method \(method)")
        }
    }

    func count(_ method: String) -> Int { calls.filter { $0.method == method }.count }
    func last(_ method: String) -> [String: Any]? { calls.last { $0.method == method }?.payload }
}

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
