//! Clean-room synthetic 8-floor (`B4F..4F`), 2-wing mega-station extreme
//! navigation matrix test.
//!
//! Exercises multi-wing routing across 8 storeys, 2 distinct paid fare zones
//! plus an unpaid concourse, parallel stairs / one-way escalators / elevators /
//! ramps, MLIT 2026 generalized-time escalator preference with honest physical
//! ETA, ADR-05 step-free outage refusal, `REV-SAFE` reverse routing across
//! directional escalators, indoor preference, and paid-zone shortcut prevention.
//! All data is 100% synthetic.

mod common;

use std::collections::BTreeSet;
use std::sync::Arc;

use common::{assets_used, expect_route, node, open};
use knz_core::guidance::Labels;
use knz_core::package::LoadedPackage;
use knz_core::routing::graph::{ConnectorKind, NO_ASSET};
use knz_core::routing::{Profile, Route, RouteOutcome, RouteRequest, StepFreeBlocked, DEFAULT_STEP_FREE_WIDTH_M};
use knz_core::session::NavSession;
use knz_core::testkit::{fake_glb, rfc3339, Fixture, GraphAuthor, ANCHOR, NOW_MS};
use serde_json::{json, Value};

const FLOOR_SPECS: [(&str, i32, &str, f64); 8] = [
    ("level-b4f", -4, "B4F", -20.0),
    ("level-b3f", -3, "B3F", -15.0),
    ("level-b2f", -2, "B2F", -10.0),
    ("level-b1f", -1, "B1F", -5.0),
    ("level-1f", 0, "1F", 0.0),
    ("level-2f", 1, "2F", 5.0),
    ("level-3f", 2, "3F", 10.0),
    ("level-4f", 3, "4F", 15.0),
];

fn level_of(idx: usize) -> (&'static str, f64) {
    (FLOOR_SPECS[idx].0, FLOOR_SPECS[idx].3)
}

/// Authored node ID helpers for the 8-floor, 2-wing synthetic mega-station.
/// Wing A (west): 1000 + floor * 100 + slot
/// Wing B (east): 2000 + floor * 100 + slot
///
/// Slots:
/// - 0: Main concourse spine / platform hub
/// - 1: Stairs & Escalator hall (adjacent vertical bank)
/// - 2: Main elevator lobby (`ev-a-main` / `ev-b-main`)
/// - 3: Auxiliary elevator lobby (`ev-a-aux` / `ev-b-aux`)
/// - 4: Paid platform / fare-zone terminal (only on paid storeys)
/// - 5: Ramp landing (on `B1F`, `1F`, `2F`)
const fn wing_a(floor: usize, slot: u64) -> u64 {
    1000 + (floor as u64) * 100 + slot
}

const fn wing_b(floor: usize, slot: u64) -> u64 {
    2000 + (floor as u64) * 100 + slot
}

/// Special node IDs for cross-wing paid shortcut and outdoor plaza bridge.
const NODE_PAID_SHORTCUT_MID: u64 = 9001;
const NODE_OUTDOOR_BRIDGE_MID: u64 = 9002;
const NODE_WING_A_UNPAID_EAST: u64 = 9010;
const NODE_WING_B_UNPAID_WEST: u64 = 9011;

const STATION_ID: &str = "synthetic-megahub";

fn build_megahub_fixture() -> Fixture {
    let mut g = GraphAuthor::new();
    let wide_indoor = json!({ "width_m": 4.0, "indoor": true });
    let paid_alpha = json!({ "width_m": 4.0, "indoor": true, "paid_zone": true, "fare_zone_id": "zone-alpha" });
    let paid_beta = json!({ "width_m": 4.0, "indoor": true, "paid_zone": true, "fare_zone_id": "zone-beta" });

    // Place nodes across all 8 storeys (0 = B4F .. 7 = 4F) for both Wing A and Wing B.
    for f in 0..FLOOR_SPECS.len() {
        let lvl = level_of(f);
        // Wing A (west, x = 0..40)
        g.node(wing_a(f, 0), 10.0, 0.0, lvl, if f == 0 { "platform" } else { "walk" });
        g.node(wing_a(f, 1), 22.0, 0.0, lvl, "landing");
        g.node(wing_a(f, 2), 34.0, 8.0, lvl, "elevator");
        g.node(wing_a(f, 3), 34.0, -8.0, lvl, "elevator");

        // Wing B (east, x = 80..120)
        g.node(wing_b(f, 0), 110.0, 0.0, lvl, if f == 7 { "platform" } else { "walk" });
        g.node(wing_b(f, 1), 98.0, 0.0, lvl, "landing");
        g.node(wing_b(f, 2), 86.0, 8.0, lvl, "elevator");
        g.node(wing_b(f, 3), 86.0, -8.0, lvl, "elevator");

        // Horizontal distribution on each floor within each wing.
        // Wing A B4F..B2F (f = 0,1,2) sit inside paid `zone-alpha`; Wing A B1F..4F are unpaid.
        // Wing B 3F..4F (f = 6,7) sit inside paid `zone-beta`; Wing B B4F..2F are unpaid.
        let a_style = if f <= 2 { &paid_alpha } else { &wide_indoor };
        let b_style = if f >= 6 { &paid_beta } else { &wide_indoor };

        for (u, v) in [(wing_a(f, 0), wing_a(f, 1)), (wing_a(f, 1), wing_a(f, 2)), (wing_a(f, 1), wing_a(f, 3))] {
            g.edge(u, v, a_style.clone());
        }
        for (u, v) in [(wing_b(f, 0), wing_b(f, 1)), (wing_b(f, 1), wing_b(f, 2)), (wing_b(f, 1), wing_b(f, 3))] {
            g.edge(u, v, b_style.clone());
        }
    }

    // Paid fare terminals at deepest basement Wing A (B4F) and highest floor Wing B (4F).
    g.node(wing_a(0, 4), 0.0, 0.0, level_of(0), "platform");
    g.edge(wing_a(0, 4), wing_a(0, 0), paid_alpha.clone());

    g.node(wing_b(7, 4), 120.0, 0.0, level_of(7), "platform");
    g.edge(wing_b(7, 0), wing_b(7, 4), paid_beta.clone());

    // Fare gates separating Wing A paid zone (B2F) from Wing A unpaid concourse (B1F),
    // and Wing B unpaid concourse (2F) from Wing B paid zone (3F).
    // Gate nodes sit on B1F (Wing A) and 2F (Wing B) so travellers pass a single gate
    // entering/leaving each paid zone.
    g.node(wing_a(3, 4), 16.0, 0.0, level_of(3), "gate");
    g.edge(
        wing_a(3, 4),
        wing_a(3, 0),
        json!({ "fare_gate": true, "asset_id": "gate-alpha-main", "width_m": 1.1, "indoor": true, "name": { "ja": "アルファ改札", "en": "Alpha Gate" } }),
    );
    // Vertical connectors from Wing A B2F (paid) up to Wing A B1F gate vestibule (paid side).
    g.node(wing_a(3, 5), 22.0, 12.0, level_of(3), "landing"); // paid vestibule on B1F
    g.edge(wing_a(3, 5), wing_a(3, 4), paid_alpha.clone());

    g.node(wing_b(5, 4), 104.0, 0.0, level_of(5), "gate");
    g.edge(
        wing_b(5, 0),
        wing_b(5, 4),
        json!({ "fare_gate": true, "asset_id": "gate-beta-main", "width_m": 1.1, "indoor": true, "name": { "ja": "ベータ改札", "en": "Beta Gate" } }),
    );
    g.node(wing_b(5, 5), 98.0, 12.0, level_of(5), "landing"); // paid vestibule on 2F
    g.edge(wing_b(5, 4), wing_b(5, 5), paid_beta.clone());

    // Vertical connectors for Wing A across all adjacent storeys f -> f+1.
    for f in 0..(FLOOR_SPECS.len() - 1) {
        let is_paid_a = f < 2;
        let top_a = if f == 2 { wing_a(3, 5) } else { wing_a(f + 1, 1) };
        let top_ev_main_a = if f == 2 { wing_a(3, 5) } else { wing_a(f + 1, 2) };
        let top_ev_aux_a = if f == 2 { wing_a(3, 5) } else { wing_a(f + 1, 3) };

        let mut stairs_extra = json!({
            "connector": "stairs",
            "step_free": false,
            "cost_m": 11.0,
            "width_m": 2.4,
            "indoor": true,
            "asset_id": format!("stairs-a-{f}-{}", f + 1),
        });
        let mut esc_up_extra = json!({
            "connector": "escalator",
            "step_free": false,
            "one_way": true,
            "reversible": true,
            "cost_m": 11.0,
            "width_m": 1.2,
            "indoor": true,
            "asset_id": format!("esc-up-a-{f}-{}", f + 1),
        });
        let mut esc_dn_extra = json!({
            "connector": "escalator",
            "step_free": false,
            "one_way": true,
            "reversible": false,
            "cost_m": 11.0,
            "width_m": 1.2,
            "indoor": true,
            "asset_id": format!("esc-dn-a-{}-{}", f + 1, f),
        });
        let mut ev_main_extra = json!({
            "connector": "elevator",
            "step_free": true,
            "width_m": 1.4,
            "indoor": true,
            "asset_id": if f <= 2 { "ev-a-paid-main" } else { "ev-a-free-main" },
        });
        let mut ev_aux_extra = json!({
            "connector": "elevator",
            "step_free": true,
            "cost_m": 16.0,
            "width_m": 1.4,
            "indoor": true,
            "asset_id": if f <= 2 { "ev-a-paid-aux" } else { "ev-a-free-aux" },
        });
        if is_paid_a || f == 2 {
            for e in [&mut stairs_extra, &mut esc_up_extra, &mut esc_dn_extra, &mut ev_main_extra, &mut ev_aux_extra] {
                e["paid_zone"] = json!(true);
                e["fare_zone_id"] = json!("zone-alpha");
            }
        }
        g.edge(wing_a(f, 1), top_a, stairs_extra);
        g.edge(wing_a(f, 1), top_a, esc_up_extra);
        // Leave out down-escalator on f==1 (B3F->B2F) so reverse routing MUST use stairs
        // instead of reversing the one-way UP escalator `esc-up-a-1-2` (`REV-SAFE`).
        if f != 1 {
            g.edge(top_a, wing_a(f, 1), esc_dn_extra);
        }
        g.edge(wing_a(f, 2), top_ev_main_a, ev_main_extra);
        g.edge(wing_a(f, 3), top_ev_aux_a, ev_aux_extra);
    }

    // Vertical connectors for Wing B across all adjacent storeys f -> f+1.
    for f in 0..(FLOOR_SPECS.len() - 1) {
        let is_paid_b = f >= 5;
        let bot_b = if f == 5 { wing_b(5, 5) } else { wing_b(f, 1) };
        let bot_ev_main_b = if f == 5 { wing_b(5, 5) } else { wing_b(f, 2) };
        let bot_ev_aux_b = if f == 5 { wing_b(5, 5) } else { wing_b(f, 3) };

        let mut stairs_extra = json!({
            "connector": "stairs",
            "step_free": false,
            "cost_m": 11.0,
            "width_m": 2.4,
            "indoor": true,
            "asset_id": format!("stairs-b-{f}-{}", f + 1),
        });
        let mut esc_up_extra = json!({
            "connector": "escalator",
            "step_free": false,
            "one_way": true,
            "reversible": true,
            "cost_m": 11.0,
            "width_m": 1.2,
            "indoor": true,
            "asset_id": format!("esc-up-b-{f}-{}", f + 1),
        });
        let mut esc_dn_extra = json!({
            "connector": "escalator",
            "step_free": false,
            "one_way": true,
            "reversible": false,
            "cost_m": 11.0,
            "width_m": 1.2,
            "indoor": true,
            "asset_id": format!("esc-dn-b-{}-{}", f + 1, f),
        });
        let mut ev_main_extra = json!({
            "connector": "elevator",
            "step_free": true,
            "width_m": 1.4,
            "indoor": true,
            "asset_id": if f >= 5 { "ev-b-paid-main" } else { "ev-b-free-main" },
        });
        let mut ev_aux_extra = json!({
            "connector": "elevator",
            "step_free": true,
            "cost_m": 16.0,
            "width_m": 1.4,
            "indoor": true,
            "asset_id": if f >= 5 { "ev-b-paid-aux" } else { "ev-b-free-aux" },
        });
        if is_paid_b {
            for e in [&mut stairs_extra, &mut esc_up_extra, &mut esc_dn_extra, &mut ev_main_extra, &mut ev_aux_extra] {
                e["paid_zone"] = json!(true);
                e["fare_zone_id"] = json!("zone-beta");
            }
        }
        g.edge(bot_b, wing_b(f + 1, 1), stairs_extra);
        g.edge(bot_b, wing_b(f + 1, 1), esc_up_extra);
        // Leave out down-escalator on f==6 (3F->4F) so reverse routing from 4F -> B4F
        // MUST use stairs instead of reversing one-way UP `esc-up-b-6-7` (`REV-SAFE`).
        if f != 6 {
            g.edge(wing_b(f + 1, 1), bot_b, esc_dn_extra);
        }
        g.edge(bot_ev_main_b, wing_b(f + 1, 2), ev_main_extra);
        g.edge(bot_ev_aux_b, wing_b(f + 1, 3), ev_aux_extra);
    }

    // Step-free ramp between unpaid Wing A 1F (f=4) and 2F (f=5) as an extra ramp link.
    g.edge(
        wing_a(4, 0),
        wing_a(5, 0),
        json!({ "connector": "ramp", "step_free": true, "cost_m": 32.0, "width_m": 2.0, "indoor": true, "asset_id": "ramp-a-1f-2f" }),
    );

    // Cross-wing unpaid concourse links on B1F (f=3), 1F (f=4), and 2F (f=5).
    // On 1F:
    //  - Sheltered indoor concourse: Wing A -> 9010 -> 9011 -> Wing B (slightly longer, 90 m indoor)
    //  - Outdoor plaza shortcut: Wing A -> 9002 -> Wing B (shorter, 58 m, indoor: false)
    //  - Paid-zone trap shortcut: 9010 -> 9001 (zone-shortcut, paid_zone: true) -> 9011 (very short 20 m!)
    //    Unpaid-to-unpaid trips MUST NEVER enter 9001 (`unpaid -> paid -> unpaid` forbidden!).
    g.node(NODE_WING_A_UNPAID_EAST, 40.0, 0.0, level_of(4), "walk");
    g.node(NODE_WING_B_UNPAID_WEST, 80.0, 0.0, level_of(4), "walk");
    g.node(NODE_PAID_SHORTCUT_MID, 60.0, 2.0, level_of(4), "walk");
    g.node(NODE_OUTDOOR_BRIDGE_MID, 60.0, -25.0, level_of(4), "walk");

    g.edge(wing_a(4, 1), NODE_WING_A_UNPAID_EAST, wide_indoor.clone());
    g.edge(NODE_WING_B_UNPAID_WEST, wing_b(4, 1), wide_indoor.clone());
    // Sheltered indoor corridor around the paid island (cost_m = 65 m).
    g.edge(NODE_WING_A_UNPAID_EAST, NODE_WING_B_UNPAID_WEST, json!({ "width_m": 4.0, "indoor": true, "cost_m": 65.0 }));
    // Paid-zone shortcut between two unpaid nodes (much shorter: 10 + 10 = 20 m, but paid!).
    g.edge(
        NODE_WING_A_UNPAID_EAST,
        NODE_PAID_SHORTCUT_MID,
        json!({ "width_m": 3.0, "indoor": true, "paid_zone": true, "fare_zone_id": "zone-shortcut", "cost_m": 10.0 }),
    );
    g.edge(
        NODE_PAID_SHORTCUT_MID,
        NODE_WING_B_UNPAID_WEST,
        json!({ "width_m": 3.0, "indoor": true, "paid_zone": true, "fare_zone_id": "zone-shortcut", "cost_m": 10.0 }),
    );
    // Outdoor plaza bridge between Wing A and Wing B (shorter than indoor corridor: 24 + 24 = 48 m).
    g.edge(wing_a(4, 1), NODE_OUTDOOR_BRIDGE_MID, json!({ "width_m": 5.0, "indoor": false, "cost_m": 24.0, "key": "outdoor-bridge-w" }));
    g.edge(NODE_OUTDOOR_BRIDGE_MID, wing_b(4, 1), json!({ "width_m": 5.0, "indoor": false, "cost_m": 24.0, "key": "outdoor-bridge-e" }));

    // Unpaid cross-wing concourses on B1F and 2F (indoor, longer so 1F bridges are competitive).
    g.edge(wing_a(3, 0), wing_b(3, 0), json!({ "width_m": 4.0, "indoor": true, "cost_m": 110.0 }));
    g.edge(wing_a(5, 0), wing_b(5, 0), json!({ "width_m": 4.0, "indoor": true, "cost_m": 110.0 }));

    let l10n = |ja: &str, en: &str| json!({ "ja": ja, "en": en });
    let pois = vec![
        g.poi("poi-wing-a-b4f", l10n("A棟 B4F ホーム", "Wing A B4F Platform"), "platform", level_of(0), (0.0, 0.0), wing_a(0, 4)),
        g.poi("poi-wing-b-4f", l10n("B棟 4F ホーム", "Wing B 4F Platform"), "platform", level_of(7), (120.0, 0.0), wing_b(7, 4)),
        g.poi("poi-wing-a-1f-west", l10n("A棟 西口", "Wing A West Entrance"), "exit", level_of(4), (10.0, 0.0), wing_a(4, 0)),
        g.poi("poi-wing-b-1f-east", l10n("B棟 東口", "Wing B East Entrance"), "exit", level_of(4), (110.0, 0.0), wing_b(4, 0)),
    ];

    let floors: Vec<Value> = FLOOR_SPECS
        .iter()
        .map(|(id, ordinal, short, z)| {
            json!({
                "level_id": id,
                "ordinal": ordinal,
                "short_name": short,
                "name": { "ja": short, "en": short },
                "z_m": z,
                "glb_path": format!("3d/floors/{}.glb", short.to_lowercase()),
            })
        })
        .collect();

    let mut blobs = vec![("3d/circulation.glb".to_owned(), fake_glb(2048, 1))];
    for (i, (_, _, short, _)) in FLOOR_SPECS.iter().enumerate() {
        blobs.push((format!("3d/floors/{}.glb", short.to_lowercase()), fake_glb(512, (i + 2) as u8)));
    }

    let manifest = json!({
        "schema_version": "1.1",
        "station_id": STATION_ID,
        "name": { "ja": "合成メガハブ駅", "en": "Synthetic MegaHub" },
        "generated_at": rfc3339(NOW_MS - 60_000),
        "generator": { "tool": "kanizu", "version": "0.0.0-extreme-matrix" },
        "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
        "frame": "station-local-tp",
        "vertical_datum": "TP",
        "floors": floors,
        "entries": {
            "imdf_manifest": "imdf/manifest.json",
            "tileset_3d": "3d/tileset.json",
            "circulation_glb": "3d/circulation.glb",
            "network_graph": "network/graph.json",
            "poi_index": "network/poi_index.json",
        },
        "credits": ["Clean-room synthetic 8-floor mega-station for extreme_matrix integration tests"],
    });

    Fixture {
        manifest,
        graph: g.graph("1.1"),
        pois: json!({ "schema_version": "1.1", "pois": pois }),
        blobs,
        texts: vec![
            ("imdf/manifest.json".to_owned(), br#"{"version":"1.0.0","language":"ja"}"#.to_vec()),
            ("3d/tileset.json".to_owned(), br#"{"asset":{"version":"1.1"}}"#.to_vec()),
        ],
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    }
}

fn fresh_megahub_session(pkg: &Arc<LoadedPackage>, outages: &[&str]) -> NavSession {
    let mut session = NavSession::new(pkg.clone());
    let outage_list: Vec<Value> = outages.iter().map(|id| json!({ "asset_id": id, "status": "out_of_service" })).collect();
    let overlay = serde_json::to_vec(&json!({
        "station_id": STATION_ID,
        "generated_at": rfc3339(NOW_MS - 30_000),
        "valid_until": rfc3339(NOW_MS + 900_000),
        "outages": outage_list,
    }))
    .expect("overlay json");
    let report = session.apply_overlay_json(&overlay).expect("overlay applies");
    assert!(report.unknown_ids.is_empty(), "unexpected unknown asset ids: {:?}", report.unknown_ids);
    session
}

fn assert_step_free_invariants(pkg: &LoadedPackage, session: &NavSession, route: &Route) {
    let graph = pkg.graph();
    assert!(route.step_free, "StepFree route must report step_free=true");
    for hop in &route.hops {
        let edge = graph.edge(hop.edge);
        assert!(edge.step_free, "StepFree route used non-step-free edge {}", edge.id);
        assert_ne!(edge.connector, Some(ConnectorKind::Stairs), "StepFree route must never use stairs");
        assert_ne!(edge.connector, Some(ConnectorKind::Escalator), "StepFree route must never use escalators");
        assert!(!session.mask().is_blocked(edge.asset) || edge.asset == NO_ASSET, "StepFree route crossed a blocked asset");
        assert!(edge.width_m.is_none_or(|w| w >= DEFAULT_STEP_FREE_WIDTH_M), "StepFree route crossed narrow edge {}", edge.id);
    }
}

fn assert_hop_chain_and_monotonic_vertical(pkg: &LoadedPackage, route: &Route, ascending: bool) {
    let graph = pkg.graph();
    assert!(!route.hops.is_empty(), "cross-wing route must have hops");
    assert_eq!(route.hops.first().unwrap().from, route.origin);
    assert_eq!(route.hops.last().unwrap().to, route.destination);

    let mut physical_duration_sum = 0.0f64;
    let mut distance_sum = 0.0f64;
    for pair in route.hops.windows(2) {
        assert_eq!(pair[0].to, pair[1].from, "broken hop chain between {} and {}", pair[0].to, pair[1].from);
    }
    for hop in &route.hops {
        let z_from = graph.node_xyz(hop.from)[2];
        let z_to = graph.node_xyz(hop.to)[2];
        let dz = z_to - z_from;
        if dz.abs() > 0.1 {
            if ascending {
                assert!(dz > 0.0, "expected monotonic upward vertical hop, got dz={dz} from {} to {}", graph.node_id(hop.from), graph.node_id(hop.to));
            } else {
                assert!(dz < 0.0, "expected monotonic downward vertical hop, got dz={dz} from {} to {}", graph.node_id(hop.from), graph.node_id(hop.to));
            }
        }
        assert!(hop.duration_s.is_finite() && hop.duration_s >= 0.0);
        physical_duration_sum += f64::from(hop.duration_s);
        distance_sum += f64::from(graph.edge(hop.edge).cost_m);
    }
    assert!(route.duration_s.is_finite() && route.duration_s > 0.0, "honest duration_s must be positive");
    assert!(
        (route.duration_s - physical_duration_sum).abs() <= 1e-2 * route.duration_s.max(1.0),
        "reported duration_s ({}) must match honest sum of physical hop durations ({physical_duration_sum})",
        route.duration_s
    );
    assert!(
        (route.distance_m - distance_sum).abs() <= 1e-2 * route.distance_m.max(1.0),
        "reported distance_m ({}) must match sum of hop distances ({distance_sum})",
        route.distance_m
    );
}

#[test]
fn extreme_eight_floor_two_wing_matrix_all_profiles_and_rev_safe() {
    let pkg = open(&build_megahub_fixture());
    assert_eq!(pkg.levels().len(), 8, "synthetic mega-hub must have 8 storeys (B4F..4F)");

    let mut session = fresh_megahub_session(&pkg, &[]);
    let origin_b4f = node(&pkg, wing_a(0, 4) as u32);
    let dest_4f = node(&pkg, wing_b(7, 4) as u32);

    // 1. Fastest, StepFree, Shortest, and Indoor (prefer_indoor=true) from B4F Wing A -> 4F Wing B.
    let fastest = expect_route(session.route(&RouteRequest::new(origin_b4f, dest_4f, Profile::Fastest), NOW_MS).unwrap());
    assert_hop_chain_and_monotonic_vertical(&pkg, &fastest, true);
    let fastest_assets = assets_used(&pkg, &fastest);
    assert!(
        fastest_assets.iter().any(|a| a.starts_with("esc-up-")),
        "Fastest (MLIT 2026) must prefer adjacent escalators over stairs; assets={fastest_assets:?}"
    );
    assert!(
        !fastest_assets.iter().any(|a| a.starts_with("stairs-")),
        "Fastest must prefer parallel escalators over stairs on every ascent; assets={fastest_assets:?}"
    );
    assert!(fastest_assets.contains(&"gate-alpha-main".to_owned()), "must exit Wing A paid zone through gate-alpha-main");
    assert!(fastest_assets.contains(&"gate-beta-main".to_owned()), "must enter Wing B paid zone through gate-beta-main");

    let step_free = expect_route(session.route(&RouteRequest::new(origin_b4f, dest_4f, Profile::StepFree), NOW_MS).unwrap());
    assert_step_free_invariants(&pkg, &session, &step_free);
    assert_hop_chain_and_monotonic_vertical(&pkg, &step_free, true);
    let sf_assets = assets_used(&pkg, &step_free);
    assert!(sf_assets.iter().any(|a| a.starts_with("ev-a-")), "StepFree must use Wing A elevators; assets={sf_assets:?}");
    assert!(sf_assets.iter().any(|a| a.starts_with("ev-b-")), "StepFree must use Wing B elevators; assets={sf_assets:?}");

    let shortest = expect_route(session.route(&RouteRequest::new(origin_b4f, dest_4f, Profile::Shortest), NOW_MS).unwrap());
    assert_hop_chain_and_monotonic_vertical(&pkg, &shortest, true);
    assert!(shortest.distance_m <= fastest.distance_m + 1e-3, "Shortest must not exceed Fastest distance");

    let indoor_req = RouteRequest { prefer_indoor: true, ..RouteRequest::new(origin_b4f, dest_4f, Profile::Fastest) };
    let indoor = expect_route(session.route(&indoor_req, NOW_MS).unwrap());
    assert_hop_chain_and_monotonic_vertical(&pkg, &indoor, true);
    assert_eq!(indoor.outdoor_m, 0.0, "prefer_indoor=true must take sheltered indoor concourse (outdoor_m == 0)");

    // Guidance generation succeeds cleanly for the full 8-floor cross-wing trip.
    let guided = session.guide(&fastest, &Labels::default());
    assert!(guided.steps.len() >= 6, "8-floor cross-wing guidance must emit multiple steps, got {}", guided.steps.len());

    // 2. REV-SAFE reverse routing: 4F Wing B -> B4F Wing A under Fastest and StepFree.
    // Because `esc-up-b-6-7` and `esc-up-a-1-2` are one-way UP with no parallel down-escalator,
    // a safe reverse A* route MUST route via stairs on those storeys and NEVER reverse a one-way up escalator!
    let rev_fastest = expect_route(session.route(&RouteRequest::new(dest_4f, origin_b4f, Profile::Fastest), NOW_MS).unwrap());
    assert_hop_chain_and_monotonic_vertical(&pkg, &rev_fastest, false);
    let rev_assets = assets_used(&pkg, &rev_fastest);
    assert!(
        !rev_assets.iter().any(|a| a.starts_with("esc-up-")),
        "REV-SAFE reverse route must NEVER traverse a one-way UP escalator backward; assets={rev_assets:?}"
    );
    assert!(
        rev_assets.iter().any(|a| a == "stairs-b-6-7") && rev_assets.iter().any(|a| a == "stairs-a-1-2"),
        "REV-SAFE reverse route must fall back to stairs where only an UP escalator exists; assets={rev_assets:?}"
    );
    // Where a parallel DOWN escalator exists, MLIT 2026 Fastest still prefers it over stairs.
    assert!(rev_assets.iter().any(|a| a.starts_with("esc-dn-")), "REV-SAFE reverse Fastest must still prefer adjacent down-escalators; assets={rev_assets:?}");

    let rev_sf = expect_route(session.route(&RouteRequest::new(dest_4f, origin_b4f, Profile::StepFree), NOW_MS).unwrap());
    assert_step_free_invariants(&pkg, &session, &rev_sf);
    assert_hop_chain_and_monotonic_vertical(&pkg, &rev_sf, false);
}

#[test]
fn step_free_never_falls_back_under_elevator_outages_and_reports_blocking_assets() {
    let pkg = open(&build_megahub_fixture());
    let origin_b4f = node(&pkg, wing_a(0, 4) as u32);
    let dest_4f = node(&pkg, wing_b(7, 4) as u32);

    // Single elevator outage on Wing A paid main bank: StepFree cleanly detours to `ev-a-paid-aux`.
    let mut partial = fresh_megahub_session(&pkg, &["ev-a-paid-main"]);
    let detour = expect_route(partial.route(&RouteRequest::new(origin_b4f, dest_4f, Profile::StepFree), NOW_MS).unwrap());
    assert_step_free_invariants(&pkg, &partial, &detour);
    let detour_assets = assets_used(&pkg, &detour);
    assert!(!detour_assets.contains(&"ev-a-paid-main".to_owned()), "detour must avoid out-of-service ev-a-paid-main");
    assert!(detour_assets.contains(&"ev-a-paid-aux".to_owned()), "detour must switch to healthy ev-a-paid-aux; got {detour_assets:?}");

    // Outage of BOTH paid elevators in Wing A (while stairs + escalators remain open):
    // ADR-05 requires StepFreeBlockedByOutage with blocking_asset_ids, NEVER silent fallback to stairs/escalators!
    let mut all_down = fresh_megahub_session(&pkg, &["ev-a-paid-main", "ev-a-paid-aux"]);
    let outcome = all_down.route(&RouteRequest::new(origin_b4f, dest_4f, Profile::StepFree), NOW_MS).unwrap();
    let blocked: StepFreeBlocked = match outcome {
        RouteOutcome::StepFreeBlockedByOutage(b) => b,
        other => panic!("expected StepFreeBlockedByOutage when all Wing A paid lifts are down, got {other:?}"),
    };
    assert!(!blocked.blocking_asset_ids.is_empty(), "blocking_asset_ids must be non-empty");
    let expected_down: BTreeSet<&str> = ["ev-a-paid-main", "ev-a-paid-aux"].into_iter().collect();
    assert!(
        blocked.blocking_asset_ids.iter().all(|id| expected_down.contains(id.as_str())),
        "blocking_asset_ids must only name out-of-service elevators, got {:?}",
        blocked.blocking_asset_ids
    );
    assert!(blocked.non_step_free_alternative_available, "stairs/escalators exist so non_step_free_alternative_available must be true");
    assert!(blocked.unblocked_reference.duration_s > 0.0, "unblocked reference ETA must be positive");

    // Meanwhile Fastest still succeeds cleanly under the elevator outage.
    let fastest_still_ok = expect_route(all_down.route(&RouteRequest::new(origin_b4f, dest_4f, Profile::Fastest), NOW_MS).unwrap());
    assert!(!fastest_still_ok.step_free);
    assert!(fastest_still_ok.duration_s > 0.0);

    // Parallel ramp fallback: when both free Wing A elevators are out of service, StepFree 1F -> 2F
    // cleanly routes via `ramp-a-1f-2f` without touching stairs or escalators.
    let mut lifts_down_free = fresh_megahub_session(&pkg, &["ev-a-free-main", "ev-a-free-aux"]);
    let ramp_route = expect_route(
        lifts_down_free.route(&RouteRequest::new(node(&pkg, wing_a(4, 0) as u32), node(&pkg, wing_a(5, 0) as u32), Profile::StepFree), NOW_MS).unwrap(),
    );
    assert_step_free_invariants(&pkg, &lifts_down_free, &ramp_route);
    assert_eq!(assets_used(&pkg, &ramp_route), ["ramp-a-1f-2f"]);
}

#[test]
fn unpaid_to_unpaid_cross_wing_never_shortcuts_through_paid_zone_and_respects_indoor() {
    let pkg = open(&build_megahub_fixture());
    let mut session = fresh_megahub_session(&pkg, &[]);
    let graph = pkg.graph();

    let from_unpaid = node(&pkg, wing_a(4, 0) as u32);
    let to_unpaid = node(&pkg, wing_b(4, 0) as u32);
    let paid_shortcut_idx = node(&pkg, NODE_PAID_SHORTCUT_MID as u32);
    let outdoor_mid_idx = node(&pkg, NODE_OUTDOOR_BRIDGE_MID as u32);

    for (profile, prefer_indoor) in [
        (Profile::Fastest, false),
        (Profile::Fastest, true),
        (Profile::Shortest, false),
        (Profile::Shortest, true),
        (Profile::StepFree, false),
        (Profile::StepFree, true),
    ] {
        let req = RouteRequest { prefer_indoor, ..RouteRequest::new(from_unpaid, to_unpaid, profile) };
        let route = expect_route(session.route(&req, NOW_MS).unwrap());
        // ZERO `unpaid -> paid -> unpaid` shortcutting!
        for hop in &route.hops {
            let edge = graph.edge(hop.edge);
            assert!(
                edge.zone == 0 && hop.to != paid_shortcut_idx && hop.from != paid_shortcut_idx,
                "unpaid-to-unpaid route ({profile:?}, prefer_indoor={prefer_indoor}) illegally shortcut through paid zone via edge {}",
                edge.id
            );
        }
        if prefer_indoor {
            assert_eq!(route.outdoor_m, 0.0, "prefer_indoor=true must avoid outdoor plaza bridge ({profile:?})");
            assert!(route.hops.iter().all(|h| h.to != outdoor_mid_idx), "prefer_indoor=true must not cross outdoor bridge node");
        } else {
            assert!(route.hops.iter().any(|h| h.to == outdoor_mid_idx), "without prefer_indoor, shorter outdoor plaza bridge should win ({profile:?})");
            assert!(route.outdoor_m > 0.0);
        }
    }
}
