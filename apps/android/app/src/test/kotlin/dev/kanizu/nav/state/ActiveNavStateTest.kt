package dev.kanizu.nav.state

import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.NavResponse
import dev.kanizu.nav.core.NavState
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.core.QuickPick
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.ui.SnSheet
import androidx.compose.ui.unit.dp
import kotlinx.serialization.json.addJsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.double
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.Parameterized

@RunWith(Parameterized::class)
class ActiveNavStateTest(throughDispatcher: Boolean) {
    @get:Rule val sessions = SessionRule(throughDispatcher)

    // ── NavState JSON decoding ──────────────────────────────────────────────

    @Test
    fun decodes_guiding_banner_with_anchor_ja_chained_glyph_lookahead_and_strip() {
        val json = """
            {
              "seq": 7,
              "fence": { "package_generation": 2, "overlay_revision": 4 },
              "mode": "live",
              "phase": { "kind": "guiding", "maneuver": 2, "stage": "prepare" },
              "confidence": "fair",
              "banner": {
                "glyph": "turn_left",
                "chained": "turn_right",
                "countdown_m": 20,
                "approximate": true,
                "primary": { "text": "Turn left at Cafe Sora", "lang": "en" },
                "lookahead": {
                  "glyph": "escalator_up",
                  "text": { "text": "Then escalator up to 2F", "lang": "en" }
                },
                "tone": "route",
                "anchors": ["poi-cafe", "poi-esc-1"],
                "anchor_ja": "カフェ・ソラ"
              },
              "hud": {
                "remaining_m": 182.5,
                "remaining_s": 145.0,
                "progress": 0.35,
                "floor_changes_left": 1,
                "strip": [
                  { "level_id": "level-1f", "short_name": "1F", "share": 0.4, "connector": "escalator" },
                  { "level_id": "level-2f", "short_name": "2F", "share": 0.6 }
                ],
                "strip_at": 0.35
              },
              "cues": [
                {
                  "cue_seq": 3,
                  "kind": "prepare",
                  "step_index": 2,
                  "haptic": "tick",
                  "spoken": { "text": "In 20 metres, turn left at Cafe Sora", "lang": "en" },
                  "voice_level": "full",
                  "expires_at_m": 45.0,
                  "timestamp_ms": 12000
                }
              ],
              "step_index": 2,
              "step_count": 6,
              "progress_m": 25.0,
              "locale": "en",
              "voice": "alerts",
              "future_unknown_field": { "ignored": true }
            }
        """.trimIndent()

        val nav = KnzJson.decodeFromString<NavState>(json)
        assertEquals(7L, nav.seq)
        assertEquals(2L, nav.fence.packageGeneration)
        assertEquals("live", nav.mode)
        assertTrue(nav.phase.isGuiding)
        assertEquals(2, nav.phase.maneuver)
        assertEquals("prepare", nav.phase.stage)
        assertEquals("fair", nav.confidence)

        assertEquals("turn_left", nav.banner.glyph)
        assertEquals("turn_right", nav.banner.chained)
        assertEquals(20, nav.banner.countdownM)
        assertTrue(nav.banner.approximate)
        assertEquals("Turn left at Cafe Sora", nav.banner.primary.text)
        assertEquals("カフェ・ソラ", nav.banner.anchorJa)
        assertEquals("escalator_up", nav.banner.lookahead?.glyph)
        assertEquals("Then escalator up to 2F", nav.banner.lookahead?.text?.text)
        assertEquals("route", nav.banner.tone)

        assertEquals(182.5, nav.hud.remainingM, 1e-6)
        assertEquals(145.0, nav.hud.remainingS, 1e-6)
        assertEquals(1, nav.hud.floorChangesLeft)
        assertEquals(2, nav.hud.strip.size)
        assertEquals("escalator", nav.hud.strip[0].connector)
        assertNull(nav.hud.strip[1].connector)
        assertEquals(1, nav.cues.size)
        assertEquals("tick", nav.cues[0].haptic)
    }

    @Test
    fun decodes_transition_wrong_stop_with_stops_door_hint_and_bank() {
        val json = """
            {
              "seq": 12,
              "fence": { "package_generation": 1, "overlay_revision": 0 },
              "mode": "live",
              "phase": { "kind": "transition", "transition": 0, "stage": "wrong_stop" },
              "confidence": "high",
              "banner": {
                "glyph": "warning",
                "approximate": false,
                "primary": { "text": "Stay on for B1", "lang": "en" },
                "tone": "attention",
                "anchors": [null, null]
              },
              "hud": {
                "remaining_m": 65.0,
                "remaining_s": 55.0,
                "progress": 0.5,
                "floor_changes_left": 1,
                "strip": [],
                "strip_at": 0.5
              },
              "transition": {
                "transition_index": 0,
                "asset_id": "ev-a",
                "kind": "elevator",
                "direction": "down",
                "from": { "level_id": "level-2f", "short_name": "2F" },
                "to": { "level_id": "level-b1", "short_name": "B1" },
                "stage": "wrong_stop",
                "ride_fraction": 0.5,
                "flight_count": 1,
                "observed_stop": { "level_id": "level-1f", "short_name": "1F" },
                "exit_turn_deg": -90.0,
                "door": { "entry": "front", "exit": "rear" },
                "stops": ["2F", "1F", "B1"],
                "bank": { "index": 0, "count": 2 },
                "stand_side": "left"
              },
              "cues": [],
              "step_index": 3,
              "step_count": 5,
              "progress_m": 40.0,
              "locale": "en",
              "voice": "mute"
            }
        """.trimIndent()

        val nav = KnzJson.decodeFromString<NavState>(json)
        assertTrue(nav.phase.isTransition)
        assertEquals("wrong_stop", nav.phase.stage)
        assertEquals("attention", nav.banner.tone)
        val tr = nav.transition!!
        assertEquals("ev-a", tr.assetId)
        assertEquals("elevator", tr.kind)
        assertEquals("down", tr.direction)
        assertEquals("1F", tr.observedStop?.shortName)
        assertEquals("B1", tr.to.shortName)
        assertEquals("rear", tr.door?.exit)
        assertEquals(listOf("2F", "1F", "B1"), tr.stops)
        assertEquals(0, tr.bank?.index)
        assertEquals(2, tr.bank?.count)
        assertEquals("left", tr.standSide)
    }

    @Test
    fun decodes_all_prompt_variants_and_phases() {
        val prompts = listOf(
            """{"kind":"reroute_offer","delta_s":75.0,"delta_m":52.0,"new_duration_s":180.0,"new_distance_m":220.0,"fare_gate_change":true}""",
            """{"kind":"wrong_floor","observed":{"level_id":"level-1f","short_name":"1F"},"expected":{"level_id":"level-2f","short_name":"2F"}}""",
            """{"kind":"elevator_wait_alternative","waited_s":95}""",
            """{"kind":"step_free_blocked"}""",
            """{"kind":"fix_position"}""",
            """{"kind":"confirm_arrival"}""",
        )
        for (promptJson in prompts) {
            val wrapped = """{"nav":{"seq":1,"phase":{"kind":"guiding","maneuver":1,"stage":"cruise"},"banner":{"glyph":"continue","primary":{"text":"Walk","lang":"en"},"tone":"route"},"hud":{"remaining_m":10.0,"remaining_s":8.0,"progress":0.5,"strip":[],"strip_at":0.5},"prompt":$promptJson}}"""
            val parsed = KnzJson.decodeFromString<NavResponse>(wrapped).nav!!
            assertNotNull(parsed.prompt)
        }

        val reroute = KnzJson.decodeFromString<NavResponse>(
            """{"nav":{"phase":{"kind":"off_route","offer":{"delta_s":65.0,"delta_m":40.0,"new_duration_s":120.0,"new_distance_m":140.0,"fare_gate_change":true}},"prompt":{"kind":"reroute_offer","delta_s":65.0,"delta_m":40.0,"new_duration_s":120.0,"new_distance_m":140.0,"fare_gate_change":true}}}""",
        ).nav!!
        assertTrue(reroute.phase.isOffRoute)
        assertEquals(true, reroute.phase.offer?.fareGateChange)
        assertEquals("reroute_offer", reroute.prompt?.kind)
        val reroutePrompt = requireNotNull(reroute.prompt)
        assertEquals(65.0, reroutePrompt.deltaS, 1e-6)
        assertTrue(reroutePrompt.fareGateChange)

        val arrived = KnzJson.decodeFromString<NavState>(
            """{"phase":{"kind":"arrived"},"banner":{"glyph":"arrive","primary":{"text":"Arrived","lang":"en"},"tone":"success"},"arrival":{"arrived":true,"level":{"level_id":"level-2f","short_name":"2F"},"distance_m":140.0,"floor_changes":1,"side":"right"}}""",
        )
        assertTrue(arrived.phase.isArrived)
        assertEquals("success", arrived.banner.tone)
        assertEquals("right", arrived.arrival?.side)
        assertEquals(1, arrived.arrival?.floorChanges)
    }

    // ── StationController active-nav lifecycle & 60 Hz Demo Walk smoothness ──

    private fun newController(session: FakeSession = FakeSession(), map: FakeMap = FakeMap()): Triple<StationController, FakeSession, FakeMap> {
        var clock = 10_000L
        val controller = StationController(sessions.open(session), requestRender = {}) { clock += 100; clock }.also {
            it.map = map
            it.load(KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON), KnzJson.decodeFromString<List<Poi>>(POIS_JSON), Lang.En)
        }
        return Triple(controller, session, map)
    }

    @Test
    fun active_nav_lifecycle_wires_all_rust_nav_commands_and_3_control_hud_state() {
        val (controller, session, map) = newController()
        val cafe = controller.state.value.pois.first { it.poiId == "poi-cafe" }

        // Collapsed nav sheet matches Fable 5.2's 132 dp spec.
        assertEquals(132.dp, SnSheet.navigating)

        controller.directions(cafe)
        controller.startNav()
        assertEquals(1, session.count("nav.start"))
        val started = controller.state.value.phase as Phase.Navigating
        val startedNav = requireNotNull(started.nav) { "NavState must populate on startNav" }
        assertEquals("Turn right at Cafe Sora", startedNav.banner.primary.text)
        assertEquals("カフェ・ソラ", startedNav.banner.anchorJa)
        assertFalse(started.optionsOpen)

        // Toggle mid-trip Options control in the 3-control HUD.
        controller.toggleNavOptions()
        assertTrue((controller.state.value.phase as Phase.Navigating).optionsOpen)

        // Pause & Resume dispatch nav.pause / nav.resume.
        controller.navPause()
        assertEquals(1, session.count("nav.pause"))
        assertTrue((controller.state.value.phase as Phase.Navigating).nav!!.phase.isPaused)
        controller.navResume()
        assertEquals(1, session.count("nav.resume"))
        assertFalse((controller.state.value.phase as Phase.Navigating).nav!!.phase.isPaused)

        // Step-through Next & Prev.
        controller.navStepNext()
        assertEquals(1, session.count("nav.step_through.next"))
        assertEquals(2, (controller.state.value.phase as Phase.Navigating).nav!!.stepIndex)
        controller.navStepPrev()
        assertEquals(1, session.count("nav.step_through.prev"))
        assertEquals(1, (controller.state.value.phase as Phase.Navigating).nav!!.stepIndex)

        // Confirm floor, accept reroute, dismiss reroute.
        controller.confirmFloor("level-1f")
        assertEquals(1, session.count("nav.confirm_floor"))
        assertEquals("level-1f", map.last("map.set_floor")!!["level_id"]!!.jsonPrimitive.content)

        controller.acceptReroute()
        assertEquals(1, session.count("nav.reroute.accept"))
        controller.dismissReroute()
        assertEquals(1, session.count("nav.reroute.decline"))

        // Mid-trip step-free refusal preserves active trip & ADR-05 (no silent stairs switch).
        session.stepFreeRefused = true
        controller.setNavOptions(profile = RouteProfile.StepFree)
        val afterRefusal = controller.state.value.phase as Phase.Navigating
        assertEquals("profile stays intact when step-free is refused", RouteProfile.Fastest, afterRefusal.profile)
        assertEquals("step_free_blocked", afterRefusal.nav!!.prompt?.kind)
        assertNotNull(controller.state.value.toast)

        // End trip sends nav.end and clears route.
        controller.endNav()
        assertEquals(1, session.count("nav.end"))
        assertEquals(Phase.Browse, controller.state.value.phase)
    }

    @Test
    fun demo_walk_scrubs_smoothly_at_60hz_without_redundant_per_frame_state_emissions() {
        val session = FakeSession()
        // Keep NavState banner countdown constant across 1 second so only the 5 Hz timer drives HUD publishes.
        session.navStateOverrideJson = """{"seq":1,"fence":{"package_generation":1,"overlay_revision":0},"mode":"live","phase":{"kind":"guiding","maneuver":1,"stage":"cruise"},"confidence":"high","banner":{"glyph":"continue","countdown_m":30,"approximate":false,"primary":{"text":"Walk straight","lang":"en"},"tone":"route","anchors":[null,null]},"hud":{"remaining_m":65.0,"remaining_s":50.0,"progress":0.1,"floor_changes_left":0,"strip":[{"level_id":"level-1f","short_name":"1F","share":1.0}],"strip_at":0.1},"cues":[],"step_index":1,"step_count":4,"progress_m":5.0,"locale":"en","voice":"mute"}"""
        val (controller, _, map) = newController(session)
        val cafe = controller.state.value.pois.first { it.poiId == "poi-cafe" }
        controller.directions(cafe)
        controller.startNav()

        val scrubsBefore = session.count("position.scrub")
        val flightsBefore = map.count("map.fly_to")
        var stateChanges = 0
        var lastSnapshot = controller.state.value

        // Simulate 1.0 s of 60 Hz frame ticks (60 frames at 16.67 ms each).
        repeat(60) {
            controller.tick(1.0 / 60.0)
            val current = controller.state.value
            if (current !== lastSnapshot) {
                stateChanges++
                lastSnapshot = current
            }
        }

        assertEquals("position.scrub runs smoothly on every 60 Hz frame", 60, session.count("position.scrub") - scrubsBefore)
        assertEquals("map.fly_to follows smoothly on every 60 Hz frame", 60, map.count("map.fly_to") - flightsBefore)
        assertTrue("UI state publishes at ~5 Hz (got $stateChanges, expected 4..8)", stateChanges in 4..8)
    }

    @Test
    fun block_current_connector_calls_route_reroute_avoiding_for_detour_and_step_free_refusal() {
        val session = FakeSession(
            guidanceOverrideJson = """
                {"cumulative_m":[0.0,30.0,70.0],
                 "points":[{"level":1,"xyz":[0.0,0.0,0.0]},{"level":1,"xyz":[0.0,30.0,0.0]},{"level":1,"xyz":[40.0,30.0,0.0]}],
                 "steps":[
                  {"instruction":{"ja":"出発","en":"Start"},"maneuver":"start","distance_m":0.0,"cumulative_m":0.0,"level_id":"level-1f"},
                  {"instruction":{"ja":"エレベーターA","en":"Take Elevator A"},"maneuver":"take_elevator","distance_m":30.0,"cumulative_m":30.0,"level_id":"level-1f","asset_id":"elev-a"},
                  {"instruction":{"ja":"到着","en":"Arrive"},"maneuver":"arrive","distance_m":40.0,"cumulative_m":70.0,"level_id":"level-1f"}],
                 "summary":{"distance_m":70.0,"duration_s":60.0,"level_ids":["level-1f"],"gates":0,"outdoor_m":0.0,"step_free":true}}
            """.trimIndent(),
            detourGuidanceJson = """
                {"cumulative_m":[0.0,40.0,90.0],
                 "points":[{"level":1,"xyz":[0.0,0.0,0.0]},{"level":1,"xyz":[0.0,40.0,0.0]},{"level":1,"xyz":[50.0,40.0,0.0]}],
                 "steps":[
                  {"instruction":{"ja":"出発","en":"Start"},"maneuver":"start","distance_m":0.0,"cumulative_m":0.0,"level_id":"level-1f"},
                  {"instruction":{"ja":"エレベーターB","en":"Take Elevator B"},"maneuver":"take_elevator","distance_m":40.0,"cumulative_m":40.0,"level_id":"level-1f","asset_id":"elev-b"},
                  {"instruction":{"ja":"到着","en":"Arrive"},"maneuver":"arrive","distance_m":50.0,"cumulative_m":90.0,"level_id":"level-1f"}],
                 "summary":{"distance_m":90.0,"duration_s":75.0,"level_ids":["level-1f"],"gates":0,"outdoor_m":0.0,"step_free":true}}
            """.trimIndent(),
        )
        val (controller, _, _) = newController(session)
        val cafe = controller.state.value.pois.first { it.poiId == "poi-cafe" }
        controller.directions(cafe)
        controller.setProfile(RouteProfile.StepFree)
        controller.startNav()

        val setOptionsBefore = session.count("nav.set_options")
        controller.blockCurrentConnector()

        assertEquals(1, session.count("route.reroute_avoiding"))
        assertEquals("blockCurrentConnector must call route.reroute_avoiding, not nav.set_options", setOptionsBefore, session.count("nav.set_options"))
        assertEquals("elev-a", session.last("route.reroute_avoiding")!!["asset_id"]!!.jsonPrimitive.content)
        assertTrue(session.count("nav.state") >= 1)
        val detoured = controller.state.value.phase as Phase.Navigating
        assertEquals(90.0, detoured.plan.guidance!!.totalM, 1e-9)
        assertEquals(90.0, detoured.walk.totalM, 1e-9)
        assertEquals(0.0, detoured.walk.progressM, 1e-9)

        // When no step-free detour remains, Rust finish() ends the active trip.
        // Controller must exit Phase.Navigating cleanly to Phase.Preview carrying the ADR-05 refusal (never dead nav.* state or silent stairs).
        val navCallsBeforeRefusal = session.calls.count { it.first.startsWith("nav.") }
        session.stepFreeRefused = true
        controller.blockCurrentConnector()

        assertEquals(2, session.count("route.reroute_avoiding"))
        assertEquals("elev-b", session.last("route.reroute_avoiding")!!["asset_id"]!!.jsonPrimitive.content)
        assertEquals(setOptionsBefore, session.count("nav.set_options"))
        assertFalse("must exit Phase.Navigating when route.reroute_avoiding refuses", controller.state.value.phase is Phase.Navigating)
        val refusedPreview = controller.state.value.phase as Phase.Preview
        assertEquals(RouteEndpoint.Place(cafe), refusedPreview.destination)
        assertEquals(RouteProfile.StepFree, refusedPreview.profile)
        assertEquals("step_free_blocked_by_outage", refusedPreview.selected?.outcome)
        assertEquals(false, refusedPreview.selected?.isRoute)
        assertEquals(0, session.count("nav.end"))
        assertNotNull(controller.state.value.toast)

        // Subsequent nav interactions must emit zero dead `nav.*` calls.
        controller.tick(0.5)
        controller.navPause()
        controller.navStepNext()
        assertEquals(navCallsBeforeRefusal, session.calls.count { it.first.startsWith("nav.") })

        // Same clean exit to Phase.Preview when `route.reroute_avoiding` returns `no_route`.
        session.stepFreeRefused = false
        controller.directions(cafe)
        controller.startNav()
        val navCallsBeforeNoRoute = session.calls.count { it.first.startsWith("nav.") }
        session.noRouteRefused = true
        controller.blockCurrentConnector()

        assertFalse(controller.state.value.phase is Phase.Navigating)
        val noRoutePreview = controller.state.value.phase as Phase.Preview
        assertEquals(RouteEndpoint.Place(cafe), noRoutePreview.destination)
        assertEquals(RouteProfile.Fastest, noRoutePreview.profile)
        assertEquals("no_route", noRoutePreview.selected?.outcome)
        assertEquals(false, noRoutePreview.selected?.isRoute)
        assertNotNull(controller.state.value.toast)
        controller.tick(0.5)
        controller.navPause()
        assertEquals(navCallsBeforeNoRoute, session.calls.count { it.first.startsWith("nav.") })
    }

    @Test
    fun set_nav_options_no_route_keeps_active_profile_and_guidance_intact() {
        val (controller, session, _) = newController()
        val cafe = controller.state.value.pois.first { it.poiId == "poi-cafe" }
        controller.directions(cafe)
        controller.startNav()
        val originalGuidance = (controller.state.value.phase as Phase.Navigating).plan.guidance

        session.noRouteRefused = true
        controller.setNavOptions(profile = RouteProfile.StepFree)

        val nav = controller.state.value.phase as Phase.Navigating
        assertEquals("ADR-05: no_route must leave active profile unchanged", RouteProfile.Fastest, nav.profile)
        assertEquals(originalGuidance, nav.plan.guidance)
        assertNotNull(controller.state.value.toast)
    }

    @Test
    fun demo_walk_follow_prefers_route_tangent_over_estimate_heading() {
        val session = FakeSession(estimateHeadingDeg = 225.0)
        val (controller, _, map) = newController(session)
        val cafe = controller.state.value.pois.first { it.poiId == "poi-cafe" }
        controller.directions(cafe)
        controller.startNav()

        // Route starts due north (0 deg) -> camera azimuth must stay 0.0, not -225 deg from estimate.heading_deg.
        assertEquals(0.0, map.last("map.fly_to")!!["azimuth_rad"]!!.jsonPrimitive.double, 1e-9)
    }

    @Test
    fun nav_start_and_set_options_forward_five_language_locales() {
        val (controller, session, _) = newController()
        val cafe = controller.state.value.pois.first { it.poiId == "poi-cafe" }

        controller.setLang(Lang.ZhHant)
        controller.directions(cafe)
        controller.startNav()
        assertEquals("zh-Hant", session.last("nav.start")!!["locale"]!!.jsonPrimitive.content)
        assertEquals("zh-Hant", (controller.state.value.phase as Phase.Navigating).nav?.locale)

        controller.setLang(Lang.Ko)
        assertEquals("ko", session.last("nav.set_options")!!["locale"]!!.jsonPrimitive.content)
        assertEquals("ko", (controller.state.value.phase as Phase.Navigating).nav?.locale)

        controller.setLang(Lang.ZhHans)
        assertEquals("zh-Hans", session.last("nav.set_options")!!["locale"]!!.jsonPrimitive.content)
        assertEquals("zh-Hans", (controller.state.value.phase as Phase.Navigating).nav?.locale)

        // Replaying after arrival also forwards the active 5-language locale in nav.start.
        repeat(400) { controller.tick(0.25) }
        assertTrue((controller.state.value.phase as Phase.Navigating).arrived)
        controller.setLang(Lang.Ko)
        controller.setPlaying(true)
        assertEquals("ko", session.last("nav.start")!!["locale"]!!.jsonPrimitive.content)
    }

    @Test
    fun apply_quick_pick_and_map_teleport_pause_demo_walk_and_rebase_progress() {
        val (controller, session, map) = newController()
        val cafe = controller.state.value.pois.first { it.poiId == "poi-cafe" }
        controller.directions(cafe)
        controller.startNav()
        assertTrue((controller.state.value.phase as Phase.Navigating).walk.playing)

        controller.tick(1.0)
        assertTrue((controller.state.value.phase as Phase.Navigating).walk.progressM > 0.0)

        val scrubsBeforeQuickPick = session.count("position.scrub")
        val pick = QuickPick(kind = "gate", nodeId = 10L, levelId = "level-1f", poiId = "poi-cafe", labelJa = "カフェ", labelEn = "Cafe")
        controller.applyQuickPick(pick)

        val afterPick = controller.state.value.phase as Phase.Navigating
        assertFalse("applyQuickPick must pause Demo Walk so 60 Hz ticks do not overwrite the Tier 0 fix", afterPick.walk.playing)
        assertEquals(session.quickPickProgressM, afterPick.walk.progressM, 1e-9)

        // Subsequent 60 Hz ticks must not emit position.scrub and clobber the manual fix.
        controller.tick(1.0 / 60.0)
        controller.tick(1.0 / 60.0)
        assertEquals(scrubsBeforeQuickPick, session.count("position.scrub"))
        assertEquals(session.quickPickProgressM, (controller.state.value.phase as Phase.Navigating).walk.progressM, 1e-9)

        // Resuming and starting map teleport from Fix Sheet must also pause Demo Walk immediately.
        controller.setPlaying(true)
        assertTrue((controller.state.value.phase as Phase.Navigating).walk.playing)
        controller.startMapTeleportFromFixSheet()
        assertFalse((controller.state.value.phase as Phase.Navigating).walk.playing)
        assertTrue(controller.state.value.teleportArmed)

        // Tapping the map while teleportArmed rebases progressM and keeps Demo Walk paused.
        val scrubsBeforePin = session.count("position.scrub")
        map.pickJson = """{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":"poi-cafe","enu":[12.0,30.0,0.0]}}"""
        controller.onMapTap(100f, 200f)
        assertFalse(controller.state.value.teleportArmed)
        val afterPin = controller.state.value.phase as Phase.Navigating
        assertFalse(afterPin.walk.playing)
        assertEquals(session.pinProgressM, afterPin.walk.progressM, 1e-9)
        controller.tick(1.0 / 60.0)
        assertEquals(scrubsBeforePin, session.count("position.scrub"))
    }

    @Test
    fun follow_heading_uses_live_progress_not_frozen_walk_progress_m() {
        val session = FakeSession()
        val map = FakeMap()
        var clock = 10_000L
        val controller = StationController(session, requestRender = {}, now = { clock += 100; clock }).also {
            it.map = map
            it.load(KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON), KnzJson.decodeFromString<List<Poi>>(POIS_JSON), Lang.En)
        }
        val cafe = controller.state.value.pois.first { it.poiId == "poi-cafe" }
        controller.directions(cafe)
        controller.startNav()
        controller.setPlaying(false)
        assertEquals(0.0, (controller.state.value.phase as Phase.Navigating).walk.progressM, 1e-9)

        val liveHeading = 123.0
        session.estimateHeadingDeg = liveHeading
        controller.setLiveSensorsEnabled(true)
        val sensorPayload = buildJsonObject {
            putJsonArray("steps") {
                addJsonObject {
                    put("timestamp_ms", 2000L)
                    put("step_length_m", 0.7)
                    put("heading_deg", 90.0)
                    put("heading_accuracy_deg", 15.0)
                    put("heading_true", false)
                    put("pose_changed", false)
                }
            }
        }
        controller.onLiveSensorBatch(sensorPayload)
        controller.tick(0.016)

        val flyTo = map.last("map.fly_to")
        assertNotNull("follow must emit fly_to after live sensor batch", flyTo)
        val azimuthRad = flyTo!!["azimuth_rad"]!!.jsonPrimitive.double
        val resolvedHeadingDeg = -Math.toDegrees(azimuthRad)
        assertEquals(liveHeading, resolvedHeadingDeg, 0.5)
    }

    // ── Route freshness and replacement (audit findings 1, 2, 4) ──────────────

    private val elevatorBGuidance = GUIDANCE_JSON.replace("Turn right, walk 40 m", "Take elevator B")

    private fun navigating(controller: StationController) = controller.state.value.phase as Phase.Navigating

    @Test
    fun a_floor_the_core_cannot_place_the_traveller_on_leaves_the_map_and_opens_the_fix_sheet() {
        val (controller, session, map) = newController()
        controller.directions(controller.state.value.pois.first { it.poiId == "poi-cafe" })
        controller.startNav()
        val before = navigating(controller)
        session.confirmFloorErrorCode = "no_node_nearby"

        controller.confirmFloor("level-b1f")

        assertEquals(1, session.count("nav.confirm_floor"))
        assertTrue(map.calls.none { (method, body) -> method == "map.set_floor" && body?.get("level_id")?.jsonPrimitive?.content == "level-b1f" })
        assertTrue(controller.state.value.fixSheetOpen)
        assertEquals(before.plan, navigating(controller).plan)
    }

    @Test
    fun a_stale_preview_the_core_refuses_does_not_start_navigation() {
        val (controller, session, _) = newController(FakeSession(navStartJson = """{"nav":null,"outcome":"step_free_blocked_by_outage","refusal":{},"route_revision":2}"""))
        controller.directions(controller.state.value.pois.first { it.poiId == "poi-cafe" }, RouteProfile.StepFree)
        controller.startNav()

        assertEquals(1, session.count("nav.start"))
        assertTrue(controller.state.value.phase is Phase.Preview)
        assertEquals(Str.stepFreeBlockedNav, controller.state.value.toast?.text)
    }

    @Test
    fun a_stale_preview_the_core_replans_starts_on_the_new_guidance() {
        val session = FakeSession()
        val (controller, _, _) = newController(session)
        controller.directions(controller.state.value.pois.first { it.poiId == "poi-cafe" }, RouteProfile.StepFree)
        session.navStartJson = """{"nav":null,"outcome":"route","guidance":$elevatorBGuidance,"route_revision":3}"""
        controller.startNav()

        val started = navigating(controller)
        assertEquals("Take elevator B", started.plan.guidance!!.steps[2].instruction.en)
        assertEquals(3L, started.routeRevision)
    }

    @Test
    fun a_silent_reroute_on_a_fix_replaces_the_guidance_every_view_reads() {
        val session = FakeSession()
        val (controller, _, _) = newController(session)
        controller.directions(controller.state.value.pois.first { it.poiId == "poi-cafe" })
        session.navStartJson = """{"nav":null,"route_revision":1}"""
        controller.startNav()
        session.navStartJson = null
        assertEquals(1L, navigating(controller).routeRevision)

        session.scrubExtraJson = ""","route_revision":2,"guidance":$elevatorBGuidance"""
        controller.navStepNext()

        val after = navigating(controller)
        assertEquals(2L, after.routeRevision)
        assertEquals("Take elevator B", after.plan.guidance!!.steps[2].instruction.en)
        assertEquals(0, session.count("nav.guidance"))
    }

    @Test
    fun a_revision_that_moved_elsewhere_is_caught_up_through_nav_guidance() {
        val session = FakeSession()
        val (controller, _, _) = newController(session)
        controller.directions(controller.state.value.pois.first { it.poiId == "poi-cafe" })
        session.navStartJson = """{"nav":null,"route_revision":1}"""
        controller.startNav()
        session.navStartJson = null

        // An overlay refresh replaced the route; this fix only reports the new revision.
        session.navGuidanceJson = """{"guidance":$elevatorBGuidance,"route_revision":4}"""
        session.scrubExtraJson = ""","route_revision":4"""
        controller.navStepNext()

        assertEquals(1, session.count("nav.guidance"))
        val after = navigating(controller)
        assertEquals(4L, after.routeRevision)
        assertEquals("Take elevator B", after.plan.guidance!!.steps[2].instruction.en)
    }

    // ── Withdrawn guidance (ADR-05: no step-free detour left) ─────────────────

    private val blockedNavJson =
        """{"seq":90,"fence":{"package_generation":1,"overlay_revision":2},"mode":"live","phase":{"kind":"blocked","step_free":true},"confidence":"high","banner":{"glyph":"warning","approximate":false,"primary":{"text":"Step-free route is blocked. Ask station staff for assistance","lang":"en"},"tone":"attention","anchors":[null,null]},"hud":{"remaining_m":0.0,"remaining_s":0.0,"progress":0.0,"floor_changes_left":0,"strip":[],"strip_at":0.0},"prompt":{"kind":"step_free_blocked"},"cues":[],"step_index":0,"step_count":0,"progress_m":0.0,"locale":"en","voice":"mute"}"""

    private fun startStepFree(session: FakeSession): StationController {
        val (controller, _, _) = newController(session)
        controller.directions(controller.state.value.pois.first { it.poiId == "poi-cafe" }, RouteProfile.StepFree)
        session.navStartJson = """{"nav":null,"route_revision":1}"""
        controller.startNav()
        session.navStartJson = null
        assertEquals(1L, navigating(controller).routeRevision)
        return controller
    }

    /** Both lifts closed through an overlay refresh this controller never read: the core withdrew the route at [revision]. */
    private fun withdrawUnseen(session: FakeSession, revision: Long) {
        session.navStateOverrideJson = blockedNavJson
        session.navGuidanceJson = """{"guidance":null,"route_revision":$revision}"""
        session.navTickExtraJson = ""","route_revision":$revision"""
        session.fixExtraJson = ""","route_revision":$revision"""
        // As the core answers then: no step to page to, no route to scrub along or measure progress on.
        session.noActiveRoute = true
    }

    private fun assertBlockedWithoutRoute(controller: StationController, revision: Long, destination: RouteEndpoint) {
        val blocked = navigating(controller)
        assertNull("no stale steps or directions", blocked.plan.guidance)
        assertNull("no progress along the withdrawn route", blocked.progress)
        assertEquals(revision, blocked.routeRevision)
        assertFalse("the walk stops on the withdrawn route", blocked.walk.playing)
        assertFalse("never shown as arrived", blocked.arrived)
        assertTrue(blocked.nav!!.phase.isBlocked)
        assertEquals("step_free_blocked", blocked.nav!!.prompt!!.kind)
        assertEquals(destination, blocked.destination)
    }

    @Test
    fun a_rejected_step_and_scrub_after_a_missed_blocking_reply_catch_up_on_the_next_tick() {
        val session = FakeSession()
        val controller = startStepFree(session)
        val destination = navigating(controller).destination
        controller.setPlaying(true)
        withdrawUnseen(session, revision = 5)
        val scrubs = session.count("position.scrub")
        val ticks = session.count("nav.tick")

        // The core refuses to page a blocked trip: nothing it said is applied yet.
        controller.navStepNext()
        assertEquals(1, session.count("nav.step_through.next"))
        assertEquals(0, session.count("nav.guidance"))
        assertTrue(navigating(controller).walk.playing)

        // The playing walk's scrub finds no route; the controller catches up instead of walking on.
        controller.tick(1.0)
        assertEquals(scrubs + 1, session.count("position.scrub"))
        assertEquals(ticks + 1, session.count("nav.tick"))
        assertEquals(1, session.count("nav.guidance"))
        assertBlockedWithoutRoute(controller, revision = 5, destination = destination)

        // Later ticks, steps and taps at the same revision neither catch up again nor revive the route.
        controller.navStepNext()
        controller.tick(1.0)
        controller.setPlaying(true)
        controller.tick(1.0)
        assertEquals(1, session.count("nav.guidance"))
        assertEquals("a stopped walk scrubs no more", scrubs + 1, session.count("position.scrub"))
        assertBlockedWithoutRoute(controller, revision = 5, destination = destination)
    }

    @Test
    fun a_fix_after_a_missed_blocking_reply_withdraws_the_route_until_a_fix_reopens_one() {
        val session = FakeSession()
        val (controller, _, map) = newController(session)
        controller.directions(controller.state.value.pois.first { it.poiId == "poi-cafe" }, RouteProfile.StepFree)
        controller.startNav()
        val destination = navigating(controller).destination
        controller.pinByHand(map)
        assertNotNull(navigating(controller).progress)
        withdrawUnseen(session, revision = 5)

        // A fix succeeds on a blocked trip: it carries the revision, and no `route_progress`.
        controller.pinByHand(map)
        assertEquals(1, session.count("nav.guidance"))
        assertBlockedWithoutRoute(controller, revision = 5, destination = destination)
        controller.pinByHand(map)
        assertEquals(1, session.count("nav.guidance"))
        assertBlockedWithoutRoute(controller, revision = 5, destination = destination)

        // A fix where a route opens again: the core replans and measures the fix along the new route.
        session.noActiveRoute = false
        session.navStateOverrideJson = null
        session.fixExtraJson = ""","route_revision":6,"guidance":$GUIDANCE_JSON"""
        controller.pinByHand(map)
        val resumed = navigating(controller)
        assertEquals(1, session.count("nav.guidance"))
        assertEquals(6L, resumed.routeRevision)
        assertNotNull(resumed.plan.guidance)
        assertEquals(42.0, resumed.progress!!.progressM, 1e-9)
        assertFalse(resumed.nav!!.phase.isBlocked)
        controller.setPlaying(true)
        assertTrue("a replacement route can be walked again", navigating(controller).walk.playing)
    }

    @Test
    fun a_heartbeat_tick_catches_up_on_a_withdrawn_route() {
        val session = FakeSession()
        val controller = startStepFree(session)
        controller.setPlaying(false)
        session.navStateOverrideJson = blockedNavJson
        session.navGuidanceJson = """{"guidance":null,"route_revision":7}"""
        session.navTickExtraJson = ""","route_revision":7"""

        controller.tick(1.0)

        assertEquals(1, session.count("nav.tick"))
        assertEquals(1, session.count("nav.guidance"))
        assertNull(navigating(controller).plan.guidance)
        assertEquals(7L, navigating(controller).routeRevision)
    }

    @Test
    fun try_again_on_a_blocked_trip_reports_the_refusal_then_adopts_the_detour() {
        val session = FakeSession()
        val controller = startStepFree(session)
        session.navStateOverrideJson = blockedNavJson
        session.navGuidanceJson = """{"guidance":null,"route_revision":5}"""
        session.scrubExtraJson = ""","route_revision":5"""
        controller.navStepNext()
        assertNull(navigating(controller).plan.guidance)

        session.navRerouteAcceptJson =
            """{"nav":$blockedNavJson,"outcome":"step_free_blocked_by_outage","refusal":{"blocking_asset_ids":["ev-a","ev-b"]},"route_revision":5}"""
        controller.acceptReroute()
        assertNull(navigating(controller).plan.guidance)
        assertEquals(Str.stepFreeBlockedNav, controller.state.value.toast?.text)

        // A lift reopened: the retry finds the detour, which replaces the block.
        session.navStateOverrideJson = null
        session.navRerouteAcceptJson = null
        session.scrubExtraJson = ""
        controller.acceptReroute()
        val resumed = navigating(controller)
        assertNotNull(resumed.plan.guidance)
        assertFalse(resumed.nav!!.phase.isBlocked)
        assertEquals(1, session.count("nav.guidance"))
    }

    companion object {
        @JvmStatic
        @Parameterized.Parameters(name = "throughDispatcher={0}")
        fun sessionPaths() = listOf(false, true)
    }
}
