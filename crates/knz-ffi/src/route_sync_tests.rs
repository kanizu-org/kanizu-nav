//! Route freshness and route replacement through the JSON wire: what the
//! iOS and Android controllers see.
//!
//! - A floor confirmation the position engine cannot honour changes nothing.
//! - A preview or reroute offer planned before the overlay changed, or under
//!   another profile, never starts as it was.
//! - Every reply in which the active route changed carries the new
//!   `route_revision`, the new `guidance` and progress measured along it.

use knz_core::package::Verify;
use knz_core::testkit::{demo_station, DemoOptions, NOW_MS};
use serde_json::{json, Value};

use crate::api::{ApiError, Package, Session};

fn session_of(bytes: Vec<u8>) -> Session {
    Session::new(&Package::from_vec(bytes, Verify::Full).unwrap())
}

fn demo() -> Session {
    session_of(demo_station(&DemoOptions::v1_1()).build())
}

/// The demo station with its B1F landing `321` renumbered `0`: a real node 0.
fn demo_with_node_zero() -> Session {
    let mut fixture = demo_station(&DemoOptions::v1_1());
    let renumber = |id: &mut Value| {
        if id == &json!(321) {
            *id = json!(0);
        }
    };
    for node in fixture.graph["nodes"].as_array_mut().unwrap() {
        renumber(&mut node["id"]);
    }
    for edge in fixture.graph["edges"].as_array_mut().unwrap() {
        renumber(&mut edge["from"]);
        renumber(&mut edge["to"]);
    }
    session_of(fixture.build())
}

fn try_call(s: &mut Session, method: &str, payload: Value) -> Result<Value, ApiError> {
    s.call(method, payload.to_string().as_bytes()).map(|out| serde_json::from_str(&out).unwrap())
}

fn call(s: &mut Session, method: &str, payload: Value) -> Value {
    try_call(s, method, payload).unwrap_or_else(|e| panic!("{method}: {e}"))
}

fn plan(s: &mut Session, from: u32, to: u32, profile: &str) -> Value {
    call(s, "route.plan", json!({ "from": { "node_id": from }, "to": { "node_id": to }, "profile": profile, "now_unix_ms": NOW_MS }))
}

fn start(s: &mut Session, profile: Option<&str>) -> Value {
    let mut payload = json!({ "mode": "live", "now_ms": NOW_MS });
    if let Some(profile) = profile {
        payload["profile"] = json!(profile);
    }
    call(s, "nav.start", payload)
}

fn pin(s: &mut Session, node: u32, at_ms: i64) -> Value {
    call(s, "position.pin", json!({ "at": { "node_id": node }, "timestamp_ms": NOW_MS + at_ms }))
}

fn close_both_lifts(s: &mut Session) -> Value {
    call(s, "overlay.apply", json!({ "station_id": "demo-central", "overlay_seq": 2, "outages": [{ "asset_id": "ev-a" }, { "asset_id": "ev-b" }] }))
}

/// Every asset the guidance's vertical transitions use.
fn transition_assets(guidance: &Value) -> Vec<String> {
    guidance["transitions"].as_array().unwrap().iter().flat_map(|t| t["asset_ids"].as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_owned())).collect()
}

fn transition_kinds(guidance: &Value) -> Vec<String> {
    guidance["transitions"].as_array().unwrap().iter().map(|t| t["kind"].as_str().unwrap().to_owned()).collect()
}

fn origin_id(s: &Session) -> Option<u32> {
    let pkg = s.nav.package().clone();
    s.trip.as_ref().unwrap().current_origin_node(&pkg).map(|n| pkg.graph().node_id(n))
}

fn revision(s: &mut Session) -> u64 {
    call(s, "nav.state", json!({}))["route_revision"].as_u64().expect("nav.state carries route_revision")
}

/// Starts a live step-free trip from `from` to `to` and walks off the route
/// until the trip offers a reroute. `None` when this walk produces no offer.
fn walk_into_offer(from: u32, to: u32, via: u32, off: u32) -> Option<Session> {
    let mut s = demo();
    if plan(&mut s, from, to, "step_free")["outcome"] != "route" {
        return None;
    }
    start(&mut s, None);
    for (node, at_ms) in [(from, 1_000), (via, 2_000), (off, 7_000)] {
        pin(&mut s, node, at_ms);
    }
    s.pending_reroute.is_some().then_some(s)
}

fn any_offer() -> Session {
    [(100, 301, 150, 151), (101, 310, 150, 151), (100, 302, 150, 151), (101, 201, 150, 151), (100, 241, 150, 151)]
        .into_iter()
        .find_map(|(a, b, via, off)| walk_into_offer(a, b, via, off))
        .expect("a synthetic walk that produces a reroute offer")
}

// ---- Floor confirmation ------------------------------------------------------

#[test]
fn a_floor_with_no_node_near_the_traveller_changes_nothing() {
    let mut s = demo_with_node_zero();
    let planned = plan(&mut s, 151, 201, "step_free");
    assert_eq!(planned["outcome"], "route");
    start(&mut s, None);
    let pinned = pin(&mut s, 151, 1_000);
    let before_nav = call(&mut s, "nav.state", json!({}));
    let before_revision = revision(&mut s);
    assert_eq!(origin_id(&s), Some(151));

    // B1F has no walkable node within 60 m of the annex (x = 120 m); node 0 is on B1F, 100 m away.
    let refused = try_call(&mut s, "nav.confirm_floor", json!({ "level_id": "level-b1f", "now_ms": NOW_MS + 2_000 }));
    assert_eq!(refused.unwrap_err().code, "no_node_nearby");

    assert_eq!(origin_id(&s), Some(151), "the trip must not replan from node 0");
    assert_eq!(revision(&mut s), before_revision, "the route must not be replaced");
    let after_nav = call(&mut s, "nav.state", json!({}));
    assert_eq!(after_nav["nav"]["phase"], before_nav["nav"]["phase"]);
    let here = call(&mut s, "position.estimate", json!({}));
    assert_eq!(here["estimate"]["level_id"], pinned["estimate"]["level_id"]);
    assert_eq!(here["estimate"]["node_id"], 151);
    assert_eq!(s.bridge().read().guided.as_deref().map(|g| g.steps[0].from_node_id), Some(151));
}

#[test]
fn a_real_node_zero_is_an_origin_like_any_other() {
    let mut s = demo_with_node_zero();
    assert_eq!(plan(&mut s, 0, 302, "step_free")["outcome"], "route");
    start(&mut s, None);
    pin(&mut s, 0, 1_000);
    assert_eq!(origin_id(&s), Some(0));
    // Confirming the storey the traveller is already on keeps them at node 0.
    let confirmed = call(&mut s, "nav.confirm_floor", json!({ "level_id": "level-b1f", "now_ms": NOW_MS + 2_000 }));
    assert_eq!(confirmed["nav"]["phase"]["kind"], "guiding");
    assert_eq!(origin_id(&s), Some(0));
}

fn level_of_node(s: &Session, id: u32) -> String {
    let pkg = s.nav.package();
    pkg.levels().get(pkg.graph().node_level(pkg.graph().node_index(id).unwrap())).level_id.clone()
}

#[test]
fn a_confirmed_arrival_by_lift_keeps_the_route() {
    let mut s = demo();
    let planned = plan(&mut s, 104, 204, "step_free");
    assert_eq!(transition_assets(&planned["guidance"]), ["ev-b"]);
    start(&mut s, None);
    pin(&mut s, 111, 1_000);
    let before = revision(&mut s);

    let confirmed = call(&mut s, "nav.confirm_floor", json!({ "level_id": "level-2f", "now_ms": NOW_MS + 2_000 }));
    assert_ne!(confirmed["nav"]["phase"]["kind"], "wrong_floor");
    assert_eq!(confirmed["route_revision"].as_u64().unwrap(), before, "the lift ride is the route: nothing to replace");
    assert!(confirmed.get("guidance").is_none());
    assert_eq!(call(&mut s, "position.estimate", json!({}))["estimate"]["level_id"], "level-2f");
    assert_eq!(level_of_node(&s, origin_id(&s).unwrap()), "level-2f");
}

#[test]
fn a_confirmed_other_floor_replans_from_that_floor() {
    let mut s = demo();
    let planned = plan(&mut s, 100, 241, "step_free");
    let level = |s: &Session, id: &str| json!(s.nav.package().levels().index_of(id).unwrap());
    assert_eq!(planned["guidance"]["points"][0]["level"], level(&s, "level-1f"));
    start(&mut s, None);
    pin(&mut s, 101, 1_000);
    let before = revision(&mut s);

    // Still before the lift, the traveller says they are on 2F: replan from 2F.
    let confirmed = call(&mut s, "nav.confirm_floor", json!({ "level_id": "level-2f", "now_ms": NOW_MS + 2_000 }));
    assert_eq!(confirmed["outcome"], "route", "{confirmed}");
    assert!(confirmed["route_revision"].as_u64().unwrap() > before);
    assert_eq!(confirmed["route_revision"].as_u64().unwrap(), revision(&mut s));
    assert_eq!(confirmed["guidance"]["points"][0]["level"], level(&s, "level-2f"));
    assert!(transition_assets(&confirmed["guidance"]).is_empty(), "already on 2F, no lift left to take");
    assert_eq!(level_of_node(&s, origin_id(&s).unwrap()), "level-2f");
}

// ---- Previews and offers that went stale ------------------------------------

#[test]
fn a_preview_through_lifts_that_closed_does_not_start() {
    let mut s = demo();
    let planned = plan(&mut s, 100, 241, "step_free");
    assert_eq!(transition_kinds(&planned["guidance"]), ["elevator"]);
    close_both_lifts(&mut s);

    let started = start(&mut s, Some("step_free"));
    assert_eq!(started["outcome"], "step_free_blocked_by_outage", "{started}");
    assert!(started["nav"].is_null());
    assert!(started["refusal"]["blocking_asset_ids"].as_array().is_some_and(|ids| !ids.is_empty()));
    assert!(s.trip.is_none());
    assert!(s.bridge().read().route.is_none(), "no map may keep drawing the closed route");
    assert_eq!(try_call(&mut s, "nav.start", json!({})).unwrap_err().code, "no_active_route");
}

#[test]
fn a_preview_planned_under_another_profile_starts_on_a_step_free_route() {
    let mut s = demo();
    let fastest = plan(&mut s, 100, 241, "fastest");
    assert!(transition_kinds(&fastest["guidance"]).iter().any(|k| k != "elevator"), "the fastest preview uses steps: {}", fastest["guidance"]);

    let started = start(&mut s, Some("step_free"));
    assert_eq!(started["outcome"], "route");
    assert_eq!(started["nav"]["phase"]["kind"], "guiding");
    assert_eq!(transition_kinds(&started["guidance"]), ["elevator"]);
    assert!(s.route.as_ref().unwrap().step_free);
    assert_eq!(started["route_revision"].as_u64().unwrap(), revision(&mut s));

    // With both lifts closed the same mismatch is refused instead.
    let mut s = demo();
    close_both_lifts(&mut s);
    assert_eq!(plan(&mut s, 100, 241, "fastest")["outcome"], "route");
    let refused = start(&mut s, Some("step_free"));
    assert_eq!(refused["outcome"], "step_free_blocked_by_outage");
    assert!(refused["nav"].is_null() && s.trip.is_none());
}

#[test]
fn a_current_preview_starts_unchanged() {
    let mut s = demo();
    plan(&mut s, 100, 241, "step_free");
    let before = revision(&mut s);
    let started = start(&mut s, Some("step_free"));
    assert_eq!(started["nav"]["phase"]["kind"], "guiding");
    assert!(started.get("outcome").is_none() && started.get("guidance").is_none());
    assert_eq!(started["route_revision"].as_u64().unwrap(), before);
}

#[test]
fn an_offer_through_lifts_that_closed_cannot_be_accepted() {
    let mut s = any_offer();
    let offered = s.pending_reroute.as_ref().map(|(_, g)| g.transitions.len()).unwrap();
    assert!(offered > 0, "the offer takes a lift");

    let closed = close_both_lifts(&mut s);
    // The active step-free route ran through a lift: the closure replans it at once.
    assert_eq!(closed["outcome"], "step_free_blocked_by_outage", "{closed}");
    assert_eq!(closed["nav"]["prompt"]["kind"], "step_free_blocked");
    assert!(s.pending_reroute.is_none());

    match try_call(&mut s, "nav.reroute.accept", json!({ "now_ms": NOW_MS + 9_000 })) {
        Err(error) => assert_eq!(error.code, "no_reroute_offer"),
        Ok(accepted) => {
            assert_ne!(accepted["outcome"], "route", "{accepted}");
            assert!(accepted["guidance"].is_null());
        }
    }
}

#[test]
fn an_offer_from_before_an_overlay_change_is_replanned_on_accept() {
    let mut s = any_offer();
    // Unrelated to the route: the fence moves, the offer goes stale, the active route stays.
    let blocked = call(&mut s, "asset.block", json!({ "asset_id": "stairs-south" }));
    assert!(blocked.get("outcome").is_none(), "{blocked}");
    assert!(s.pending_reroute.is_some());
    let before = revision(&mut s);

    let accepted = call(&mut s, "nav.reroute.accept", json!({ "now_ms": NOW_MS + 9_000 }));
    assert_eq!(accepted["outcome"], "route", "{accepted}");
    assert_eq!(accepted["guidance"]["fence"], call(&mut s, "session.fence", json!({})));
    assert!(accepted["route_revision"].as_u64().unwrap() > before);
}

#[test]
fn a_current_offer_is_accepted_as_offered() {
    let mut s = any_offer();
    let offered = s.pending_reroute.as_ref().map(|(route, _)| route.hops.len()).unwrap();
    let before = revision(&mut s);
    let accepted = call(&mut s, "nav.reroute.accept", json!({ "now_ms": NOW_MS + 9_000 }));
    assert_eq!(s.route.as_ref().unwrap().hops.len(), offered);
    assert!(accepted["guidance"].is_object());
    assert_eq!(accepted["route_revision"].as_u64().unwrap(), before + 1);
}

#[test]
fn closing_the_lift_under_way_moves_guidance_to_the_other_lift() {
    let mut s = demo();
    let planned = plan(&mut s, 100, 204, "step_free");
    let lift = transition_assets(&planned["guidance"]).pop().unwrap();
    let other = if lift == "ev-a" { "ev-b" } else { "ev-a" };
    start(&mut s, None);
    pin(&mut s, 100, 1_000);
    let before = revision(&mut s);

    let blocked = call(&mut s, "asset.block", json!({ "asset_id": lift }));
    assert_eq!(blocked["outcome"], "route", "{blocked}");
    assert_eq!(transition_assets(&blocked["guidance"]), [other]);
    assert_eq!(blocked["route_revision"].as_u64().unwrap(), before + 1);
    assert_eq!(blocked["nav"]["phase"]["kind"], "guiding");

    // A client that missed that reply catches up from the revision alone.
    let caught_up = call(&mut s, "nav.guidance", json!({}));
    assert_eq!(caught_up["route_revision"], blocked["route_revision"]);
    assert_eq!(transition_assets(&caught_up["guidance"]), [other]);

    // Reopening it changes nothing the trip relies on.
    let reopened = call(&mut s, "asset.unblock", json!({ "asset_id": lift }));
    assert!(reopened.get("outcome").is_none());
    assert_eq!(revision(&mut s), before + 1);
}

// ---- Silent replacement ------------------------------------------------------

#[test]
fn a_silent_reroute_reaches_the_client_with_its_guidance_and_progress() {
    for (a, b, via, off) in [(100, 201, 150, 151), (100, 241, 150, 151), (100, 204, 105, 109), (100, 201, 104, 111), (100, 201, 109, 111)] {
        let mut s = demo();
        let planned = plan(&mut s, a, b, "step_free");
        if planned["outcome"] != "route" {
            continue;
        }
        start(&mut s, None);
        for (node, at_ms) in [(a, 1_000), (via, 2_000), (off, 7_000)] {
            let before = revision(&mut s);
            let fix = pin(&mut s, node, at_ms);
            let after = fix["route_revision"].as_u64().unwrap();
            if after == before {
                assert!(fix.get("guidance").is_none());
                continue;
            }
            if transition_assets(&planned["guidance"]) == transition_assets(&fix["guidance"]) {
                continue;
            }
            // The reply carries the route the session now follows…
            assert_eq!(after, revision(&mut s));
            let active = s.guidance_json(s.guided.as_ref().unwrap());
            assert_eq!(transition_assets(&fix["guidance"]), transition_assets(&active));
            assert_eq!(fix["guidance"]["transitions"][0]["edge_ids"], active["transitions"][0]["edge_ids"]);
            assert_eq!(fix["guidance"]["points"].as_array().unwrap().len(), active["points"].as_array().unwrap().len());
            assert_eq!(s.bridge().read().guided.as_ref().map(|g| g.transitions.len()), Some(active["transitions"].as_array().unwrap().len()));
            // …and progress measured along it, agreeing with the trip.
            let progress = &fix["route_progress"];
            assert!(progress["distance_from_route_m"].as_f64().is_some_and(|d| d < 5.0), "{progress}");
            assert!((progress["progress_m"].as_f64().unwrap() - fix["nav"]["progress_m"].as_f64().unwrap()).abs() < 1.0, "{progress} vs {}", fix["nav"]);
            assert_eq!(progress["route_is_current"], true);
            assert!(fix["nav"]["cues"].as_array().unwrap().iter().any(|c| c["kind"] == "route_updated"), "the change is announced: {}", fix["nav"]);
            return;
        }
    }
    panic!("no synthetic walk changed the guided connector silently");
}

// ---- No step-free detour left ------------------------------------------------

/// A live step-free trip from 1F entrance 100 to 2F node 204, under way at
/// 100: its route takes one of the two lifts.
fn step_free_trip_under_way() -> Session {
    let mut s = demo();
    let planned = plan(&mut s, 100, 204, "step_free");
    assert_eq!(transition_kinds(&planned["guidance"]), ["elevator"]);
    start(&mut s, None);
    pin(&mut s, 100, 1_000);
    s
}

fn cue_kinds(nav: &Value) -> Vec<String> {
    nav["cues"].as_array().unwrap().iter().map(|c| c["kind"].as_str().unwrap().to_owned()).collect()
}

/// What a blocked trip shows: no route to draw, no step to take, the
/// assistance prompt, and the trip itself kept for recovery.
fn assert_blocked(s: &mut Session, nav: &Value) {
    assert_eq!(nav["phase"]["kind"], "blocked", "{nav}");
    assert_eq!(nav["prompt"]["kind"], "step_free_blocked", "{nav}");
    assert_eq!(nav["banner"]["glyph"], "warning");
    assert_eq!(nav["step_count"], 0);
    assert!(nav.get("transition").is_none() && nav.get("arrival").is_none(), "{nav}");
    assert!(nav["hud"]["strip"].as_array().unwrap().is_empty());
    assert_eq!(nav["hud"]["remaining_m"], 0.0);
    assert!(cue_kinds(nav).iter().all(|k| k == "step_free_blocked"), "no route cue may fire: {nav}");
    assert!(s.route.is_none() && s.guided.is_none());
    assert!(s.pending_reroute.is_none());
    assert!(call(s, "nav.guidance", json!({}))["guidance"].is_null());
    let bridge = s.bridge();
    let view = bridge.read();
    assert!(view.route.is_none() && view.guided.is_none(), "the map must stop drawing the closed route");
    assert!(view.nav.is_some_and(|nav| nav.active));
    // Position and destination are kept for recovery.
    assert_eq!(s.trip.as_ref().unwrap().route().destination, s.nav.package().graph().node_index(204).unwrap());
}

#[test]
fn closing_both_lifts_under_way_withdraws_the_guidance() {
    let mut s = step_free_trip_under_way();
    let before = revision(&mut s);

    let closed = close_both_lifts(&mut s);
    assert_eq!(closed["outcome"], "step_free_blocked_by_outage", "{closed}");
    assert!(closed["refusal"]["blocking_asset_ids"].as_array().is_some_and(|ids| !ids.is_empty()));
    assert!(closed.as_object().unwrap().contains_key("guidance") && closed["guidance"].is_null(), "the reply clears the route: {closed}");
    assert_eq!(closed["route_revision"].as_u64().unwrap(), before + 1);
    assert_eq!(cue_kinds(&closed["nav"]), ["step_free_blocked"]);
    assert_blocked(&mut s, &closed["nav"].clone());
}

#[test]
fn a_user_block_of_the_last_lift_withdraws_the_guidance() {
    let mut s = step_free_trip_under_way();
    let lift = transition_assets(&s.guidance_json(s.guided.as_ref().unwrap())).pop().unwrap();
    let other = if lift == "ev-a" { "ev-b" } else { "ev-a" };
    assert_eq!(call(&mut s, "asset.block", json!({ "asset_id": lift }))["outcome"], "route");
    let blocked = call(&mut s, "asset.block", json!({ "asset_id": other }));
    assert_eq!(blocked["outcome"], "step_free_blocked_by_outage", "{blocked}");
    assert!(blocked["guidance"].is_null());
    assert_blocked(&mut s, &blocked["nav"].clone());
}

#[test]
fn a_client_that_missed_the_blocking_reply_catches_up() {
    let mut s = step_free_trip_under_way();
    let closed = close_both_lifts(&mut s);
    let blocked_revision = closed["route_revision"].as_u64().unwrap();

    // The next fix, tick and state all name the revision and the blocked trip,
    // and no cue of the old route fires again.
    for (node, at_ms) in [(101, 2_000), (102, 4_000), (103, 6_000), (104, 8_000)] {
        let fix = pin(&mut s, node, at_ms);
        assert_eq!(fix["route_revision"].as_u64(), Some(blocked_revision), "{fix}");
        assert!(fix.get("guidance").is_none() && fix.get("route_progress").is_none(), "{fix}");
        assert_eq!(fix["nav"]["phase"]["kind"], "blocked");
        assert!(cue_kinds(&fix["nav"]).is_empty(), "{fix}");
        assert_eq!(fix["nav"]["prompt"]["kind"], "step_free_blocked");
    }
    let ticked = call(&mut s, "nav.tick", json!({ "now_ms": NOW_MS + 20_000 }));
    assert_eq!(ticked["nav"]["phase"]["kind"], "blocked");
    assert!(cue_kinds(&ticked["nav"]).is_empty());
    assert_eq!(ticked["route_revision"].as_u64(), Some(blocked_revision));
    let caught_up = call(&mut s, "nav.guidance", json!({}));
    assert_eq!(caught_up["route_revision"].as_u64(), Some(blocked_revision));
    assert!(caught_up["guidance"].is_null());
    let state = call(&mut s, "nav.state", json!({}));
    assert_blocked(&mut s, &state["nav"]);

    // A later overlay that changes nothing for the trip neither replans nor re-announces.
    let same =
        call(&mut s, "overlay.apply", json!({ "station_id": "demo-central", "overlay_seq": 3, "outages": [{ "asset_id": "ev-a" }, { "asset_id": "ev-b" }] }));
    assert!(same.get("guidance").is_none(), "{same}");
    assert!(same["nav"].is_null() || cue_kinds(&same["nav"]).is_empty(), "{same}");
    assert_eq!(revision(&mut s), blocked_revision);
}

#[test]
fn a_reopened_lift_replaces_the_blocked_trip_with_a_detour() {
    let mut s = step_free_trip_under_way();
    let closed = close_both_lifts(&mut s);
    let blocked_revision = closed["route_revision"].as_u64().unwrap();
    pin(&mut s, 101, 2_000);

    let reopened = call(&mut s, "overlay.apply", json!({ "station_id": "demo-central", "overlay_seq": 3, "outages": [{ "asset_id": "ev-a" }] }));
    assert_eq!(reopened["outcome"], "route", "{reopened}");
    assert_eq!(transition_assets(&reopened["guidance"]), ["ev-b"]);
    assert_eq!(reopened["route_revision"].as_u64().unwrap(), blocked_revision + 1);
    assert_eq!(reopened["nav"]["phase"]["kind"], "guiding", "{reopened}");
    assert!(reopened["nav"].get("prompt").is_none(), "{reopened}");
    assert_eq!(cue_kinds(&reopened["nav"]), ["route_updated"]);
    assert_eq!(reopened["guidance"]["steps"][0]["from_node_id"], 101, "replanned from where the traveller is");
    assert!(s.bridge().read().route.is_some());
    let caught_up = call(&mut s, "nav.guidance", json!({}));
    assert_eq!(transition_assets(&caught_up["guidance"]), ["ev-b"]);

    // The detour is followed like any route.
    let fix = pin(&mut s, 102, 4_000);
    assert!(["guiding", "transition"].contains(&fix["nav"]["phase"]["kind"].as_str().unwrap()), "{fix}");
    assert!(fix["route_progress"]["progress_m"].as_f64().unwrap() > 0.0, "{fix}");
}

#[test]
fn retry_from_a_blocked_trip_refuses_until_a_route_exists() {
    let mut s = step_free_trip_under_way();
    close_both_lifts(&mut s);
    let blocked_revision = revision(&mut s);

    let retried = call(&mut s, "nav.reroute.accept", json!({ "now_ms": NOW_MS + 3_000 }));
    assert_eq!(retried["outcome"], "step_free_blocked_by_outage", "{retried}");
    assert_eq!(retried["nav"]["phase"]["kind"], "blocked");
    assert!(retried.get("guidance").is_none());
    assert_eq!(revision(&mut s), blocked_revision);
    assert_blocked(&mut s, &retried["nav"].clone());

    // Staff took the traveller up: a fix on 2F has a step-free route again.
    let fix = pin(&mut s, 201, 60_000);
    assert_eq!(fix["nav"]["phase"]["kind"], "guiding", "{fix}");
    assert_eq!(fix["route_revision"].as_u64().unwrap(), blocked_revision + 1);
    assert!(transition_assets(&fix["guidance"]).is_empty());
    assert_eq!(fix["guidance"]["steps"][0]["from_node_id"], 201);
    assert!(fix["route_progress"].is_object());
    assert!(cue_kinds(&fix["nav"]).contains(&"route_updated".to_owned()));
}

#[test]
fn a_blocked_trip_can_end_and_undo_end_stays_blocked() {
    let mut s = step_free_trip_under_way();
    close_both_lifts(&mut s);
    let ended = call(&mut s, "nav.end", json!({ "now_ms": NOW_MS + 3_000 }));
    assert_eq!(ended["nav"]["phase"]["kind"], "ended");
    let undone = call(&mut s, "nav.undo_end", json!({ "now_ms": NOW_MS + 4_000 }));
    assert_eq!(undone["nav"]["phase"]["kind"], "blocked");
    assert!(try_call(&mut s, "nav.step_through.next", json!({ "now_ms": NOW_MS + 5_000 })).is_err(), "no step to page to");
}

/// What an ended trip whose route was withdrawn shows: nothing of that route.
fn assert_no_withdrawn_route(nav: &Value) {
    assert_eq!(nav["step_count"], 0, "{nav}");
    assert_eq!(nav["step_index"], 0, "{nav}");
    assert!(nav["hud"]["strip"].as_array().unwrap().is_empty(), "{nav}");
    assert_eq!(nav["hud"]["remaining_m"], 0.0, "{nav}");
    assert!(nav.get("transition").is_none() && nav.get("arrival").is_none(), "{nav}");
}

#[test]
fn a_step_through_trip_without_a_fix_is_replanned_from_its_step() {
    let mut s = demo();
    plan(&mut s, 100, 204, "step_free");
    call(&mut s, "nav.start", json!({ "mode": "step_through", "now_ms": NOW_MS }));
    call(&mut s, "nav.step_through.next", json!({ "now_ms": NOW_MS + 100 }));
    call(&mut s, "nav.step_through.next", json!({ "now_ms": NOW_MS + 200 }));
    let paged_to = origin_id(&s).unwrap();
    assert_ne!(paged_to, 100, "paging moved the traveller off the trip start");

    let closed = close_both_lifts(&mut s);
    assert_blocked(&mut s, &closed["nav"].clone());
    assert_eq!(origin_id(&s), Some(paged_to), "the blank snapshot must not move the traveller back to the start");
    let retried = call(&mut s, "nav.reroute.accept", json!({ "now_ms": NOW_MS + 3_000 }));
    assert_eq!(retried["refusal"]["origin"], closed["refusal"]["origin"], "{retried}");
    assert_eq!(origin_id(&s), Some(paged_to));

    let reopened = call(&mut s, "overlay.apply", json!({ "station_id": "demo-central", "overlay_seq": 3, "outages": [{ "asset_id": "ev-a" }] }));
    assert_eq!(reopened["outcome"], "route", "{reopened}");
    assert_eq!(reopened["guidance"]["steps"][0]["from_node_id"], paged_to);
}

#[test]
fn a_fix_after_the_block_moves_the_replanning_origin() {
    let mut s = demo();
    plan(&mut s, 100, 204, "step_free");
    call(&mut s, "nav.start", json!({ "mode": "step_through", "now_ms": NOW_MS }));
    call(&mut s, "nav.step_through.next", json!({ "now_ms": NOW_MS + 100 }));
    call(&mut s, "nav.step_through.next", json!({ "now_ms": NOW_MS + 200 }));
    close_both_lifts(&mut s);
    pin(&mut s, 102, 2_000);
    assert_eq!(origin_id(&s), Some(102), "a newer fix wins over the step paged to");
    let reopened = call(&mut s, "overlay.apply", json!({ "station_id": "demo-central", "overlay_seq": 3, "outages": [{ "asset_id": "ev-a" }] }));
    assert_eq!(reopened["guidance"]["steps"][0]["from_node_id"], 102, "{reopened}");
}

#[test]
fn pausing_a_blocked_trip_keeps_the_route_withdrawn() {
    let mut s = step_free_trip_under_way();
    close_both_lifts(&mut s);

    let paused = call(&mut s, "nav.pause", json!({ "now_ms": NOW_MS + 3_000 }));
    assert_blocked(&mut s, &paused["nav"].clone());
    for (node, at_ms) in [(101, 4_000), (102, 6_000), (103, 8_000), (104, 10_000)] {
        let fix = pin(&mut s, node, at_ms);
        assert_blocked(&mut s, &fix["nav"].clone());
        assert_eq!(fix["nav"]["progress_m"], 0.0, "{fix}");
    }
    assert!(try_call(&mut s, "nav.step_through.next", json!({ "now_ms": NOW_MS + 11_000 })).is_err());
    let state = call(&mut s, "nav.state", json!({}));
    assert_blocked(&mut s, &state["nav"]);

    let reopened = call(&mut s, "overlay.apply", json!({ "station_id": "demo-central", "overlay_seq": 3, "outages": [{ "asset_id": "ev-a" }] }));
    assert_eq!(reopened["outcome"], "route", "{reopened}");
    assert_eq!(reopened["nav"]["phase"]["kind"], "guiding", "{reopened}");
    assert_eq!(reopened["guidance"]["steps"][0]["from_node_id"], 104);
}

#[test]
fn a_trip_paused_when_the_lifts_close_is_blocked_and_stays_so() {
    let mut s = step_free_trip_under_way();
    call(&mut s, "nav.pause", json!({ "now_ms": NOW_MS + 2_000 }));
    let closed = close_both_lifts(&mut s);
    assert_eq!(closed["outcome"], "step_free_blocked_by_outage", "{closed}");
    assert_blocked(&mut s, &closed["nav"].clone());
    let fix = pin(&mut s, 101, 4_000);
    assert_blocked(&mut s, &fix["nav"].clone());
    assert_eq!(try_call(&mut s, "nav.resume", json!({ "now_ms": NOW_MS + 5_000 })).unwrap_err().code, "invalid_state");
    let state = call(&mut s, "nav.state", json!({}));
    assert_blocked(&mut s, &state["nav"]);

    let ended = call(&mut s, "nav.end", json!({ "now_ms": NOW_MS + 6_000 }));
    assert_eq!(ended["nav"]["phase"]["kind"], "ended");
    assert_no_withdrawn_route(&ended["nav"]);
    assert!(!s.bridge().read().nav.unwrap().active);
    let undone = call(&mut s, "nav.undo_end", json!({ "now_ms": NOW_MS + 7_000 }));
    assert_blocked(&mut s, &undone["nav"].clone());
    let fix = pin(&mut s, 102, 8_000);
    assert_blocked(&mut s, &fix["nav"].clone());
}

#[test]
fn a_fix_blackout_while_blocked_announces_no_mode_change() {
    let mut s = step_free_trip_under_way();
    close_both_lifts(&mut s);
    for k in 1..=8 {
        let ticked = call(&mut s, "nav.tick", json!({ "now_ms": NOW_MS + 1_000 + k * 5_000 }));
        assert!(cue_kinds(&ticked["nav"]).is_empty(), "tick {k}: {ticked}");
        assert_eq!(ticked["nav"]["mode"], "live", "tick {k}: no guidance to step through");
        assert_blocked(&mut s, &ticked["nav"].clone());
    }

    // Recovered, the blackout is the route's again.
    let reopened = call(&mut s, "overlay.apply", json!({ "station_id": "demo-central", "overlay_seq": 3, "outages": [{ "asset_id": "ev-a" }] }));
    assert_eq!(reopened["outcome"], "route", "{reopened}");
    let ticked = call(&mut s, "nav.tick", json!({ "now_ms": NOW_MS + 50_000 }));
    assert_eq!(ticked["nav"]["mode"], "step_through", "{ticked}");
    assert_eq!(cue_kinds(&ticked["nav"]), ["mode_changed"]);
}

#[test]
fn a_floor_confirmed_while_blocked_is_where_the_trip_replans_from() {
    let mut s = step_free_trip_under_way();
    close_both_lifts(&mut s);
    // Staff took the traveller up: on 2F a step-free route exists again.
    let confirmed = call(&mut s, "nav.confirm_floor", json!({ "level_id": "level-2f", "now_ms": NOW_MS + 3_000 }));
    assert_eq!(confirmed["nav"]["phase"]["kind"], "guiding", "{confirmed}");
    assert_eq!(level_of_node(&s, origin_id(&s).unwrap()), "level-2f");
    assert!(transition_assets(&confirmed["guidance"]).is_empty(), "{confirmed}");
}
