//! Bilingual POI search over synthetic packages: script and width folding,
//! romaji ↔ kana, kanji substrings, category vocabulary, filters, ranking.

mod common;

use std::collections::BTreeSet;

use common::{demo, fresh_session, node, open};
use knz_core::package::l10n::Lang;
use knz_core::package::LoadedPackage;
use knz_core::routing::spatial::LevelScope;
use knz_core::routing::{Profile, RouteRequest};
use knz_core::search::category::{stanavi_icon_of_poi, stanavi_icon_of_raw, summarize_categories, PoiCategory, QuickChip};
use knz_core::search::{Near, PaidFilter, SearchHit, SearchQuery};
use knz_core::testkit::{demo_station, DemoOptions, GraphAuthor, LEVEL_1F, LEVEL_B1};
use serde_json::json;

fn run(pkg: &LoadedPackage, query: &SearchQuery) -> Vec<SearchHit> {
    pkg.search_index().search(pkg.pois(), pkg.levels(), query)
}

fn ids(pkg: &LoadedPackage, hits: &[SearchHit]) -> Vec<String> {
    hits.iter().map(|hit| pkg.pois().get(hit.poi).id.clone()).collect()
}

fn find(pkg: &LoadedPackage, text: &str) -> Vec<String> {
    ids(pkg, &run(pkg, &SearchQuery::new(text)))
}

fn set(pkg: &LoadedPackage, text: &str) -> BTreeSet<String> {
    find(pkg, text).into_iter().collect()
}

fn top(pkg: &LoadedPackage, text: &str) -> String {
    find(pkg, text).into_iter().next().unwrap_or_else(|| panic!("{text:?} should match something"))
}

const RESTROOMS: [&str; 3] = ["poi-restroom-acc", "poi-restroom-f", "poi-restroom-m"];

#[test]
fn one_word_in_every_script_and_width() {
    let pkg = demo();
    let restrooms: BTreeSet<String> = RESTROOMS.iter().map(|s| s.to_string()).collect();
    for query in
        ["トイレ", "といれ", "ﾄｲﾚ", "ト イ レ", "toire", "TOIRE", "Ｔｏｉｒｅ", "toilet", "ＴＯＩＬＥＴ", "Restroom", "お手洗い", "化粧室", "wc", "bathroom"]
    {
        assert_eq!(set(&pkg, query), restrooms, "{query:?}");
    }
}

#[test]
fn romaji_and_kana_reach_each_other() {
    let pkg = demo();
    // Latin input → kana-only names.
    assert_eq!(top(&pkg, "esukareta"), "poi-escalator");
    assert_eq!(top(&pkg, "esukareetaa"), "poi-escalator");
    assert_eq!(top(&pkg, "kippu"), "poi-ticket-office");
    assert_eq!(top(&pkg, "kippuuriba"), "poi-ticket-office");
    assert_eq!(top(&pkg, "basunoriba"), "poi-bus");
    // Kana embedded in a kanji name is still reachable by its reading.
    assert_eq!(set(&pkg, "toire"), RESTROOMS.iter().map(|s| s.to_string()).collect());
    // Long-vowel spellings converge on the same reading.
    assert_eq!(top(&pkg, "kohi"), "poi-cafe");
    assert_eq!(top(&pkg, "koohii"), "poi-cafe");

    let mut fixture = demo_station(&DemoOptions::v1_1());
    let author = GraphAuthor::new();
    let pois = fixture.pois["pois"].as_array_mut().unwrap();
    pois.push(author.poi("poi-latin", json!("Sakura Lounge"), "waitingroom", LEVEL_1F, (5.0, 5.0), 100));
    pois.push(author.poi("poi-kana", json!({ "ja": "つつじしょくどう" }), "room", LEVEL_1F, (6.0, 5.0), 100));
    let pkg = open(&fixture);
    // Hepburn, Kunrei and mixed spellings of one reading.
    for query in ["tsutsuji", "tutuzi", "tsutsujishokudou", "tutuzisyokudo", "Tsutsuji Shokudō", "ツツジ", "ﾂﾂｼﾞ"] {
        assert_eq!(top(&pkg, query), "poi-kana", "{query:?}");
    }
    // Kana input → names that exist only in Latin script.
    for query in ["さくら", "サクラ", "ｻｸﾗ", "sakura", "SAKURA"] {
        assert_eq!(top(&pkg, query), "poi-latin", "{query:?}");
    }
    // Katakana ↔ hiragana on a mixed kanji/kana name.
    assert_eq!(top(&pkg, "ぱん"), "poi-bakery");
    assert_eq!(top(&pkg, "ﾊﾟﾝ工房"), "poi-bakery");
    assert_eq!(top(&pkg, "パン工房　こむぎ"), "poi-bakery");
    assert_eq!(top(&pkg, "コムギ"), "poi-bakery");
    assert_eq!(top(&pkg, "みどり"), "poi-cafe");
}

#[test]
fn kanji_prefix_and_substring() {
    let pkg = demo();
    assert_eq!(find(&pkg, "東口書店"), ["poi-books"]);
    assert_eq!(find(&pkg, "東口"), ["poi-books"]);
    assert_eq!(find(&pkg, "書店"), ["poi-books"]);
    assert_eq!(find(&pkg, "授乳"), ["poi-nursing"]);
    assert_eq!(find(&pkg, "救護"), ["poi-firstaid"]);
    assert_eq!(top(&pkg, "改札"), "poi-gate");
    assert_eq!(top(&pkg, "中央"), "poi-gate");
    // Full-width and half-width digits are the same digit.
    assert_eq!(find(&pkg, "1番線"), ["poi-platform-1"]);
    assert_eq!(find(&pkg, "１番線ホーム"), ["poi-platform-1"]);
    // A prefix outranks a mid-name hit of the same text.
    let hits = run(&pkg, &SearchQuery::new("多機能"));
    assert_eq!(ids(&pkg, &hits), ["poi-restroom-acc"]);
    assert!(find(&pkg, "存在しない施設").is_empty());
}

#[test]
fn english_names_and_keywords() {
    let pkg = demo();
    assert_eq!(top(&pkg, "coin locker"), "poi-locker");
    assert_eq!(top(&pkg, "Lockers"), "poi-locker");
    assert_eq!(top(&pkg, "ticket office"), "poi-ticket-office");
    assert_eq!(top(&pkg, "nursing"), "poi-nursing");
    assert_eq!(top(&pkg, "bakery"), "poi-bakery");
    assert_eq!(top(&pkg, "Platform 1"), "poi-platform-1");
    assert_eq!(top(&pkg, "annex"), "poi-annex-kiosk");
    assert_eq!(top(&pkg, "information"), "poi-info");
    // Search-only keywords.
    assert_eq!(find(&pkg, "coffee"), ["poi-cafe"]);
    assert_eq!(find(&pkg, "コーヒー"), ["poi-cafe"]);
    // Typo tolerance: a dropped letter still lands.
    assert_eq!(top(&pkg, "elevtor"), "poi-elevator-a");
    assert_eq!(set(&pkg, "restrom"), RESTROOMS.iter().map(|s| s.to_string()).collect());
    assert!(find(&pkg, "zzzz").is_empty());
    assert!(find(&pkg, "qx").is_empty());
}

#[test]
fn category_vocabulary_finds_pois_whose_names_do_not_say_it() {
    let pkg = demo();
    // Category words the POI names never contain.
    assert_eq!(find(&pkg, "lift"), ["poi-elevator-a"]);
    assert_eq!(find(&pkg, "荷物預かり"), ["poi-locker"]);
    assert_eq!(find(&pkg, "cash machine"), ["poi-atm"]);
    assert_eq!(find(&pkg, "ベビールーム"), ["poi-nursing"]);
    assert_eq!(find(&pkg, "medical"), ["poi-firstaid"]);
    assert_eq!(find(&pkg, "窓口"), ["poi-ticket-office"]);
    assert_eq!(find(&pkg, "バス停"), ["poi-bus"]);
    // Accessibility vocabulary selects POIs that assert wheelchair access.
    let accessible: BTreeSet<String> = ["poi-restroom-acc", "poi-elevator-a"].iter().map(|s| s.to_string()).collect();
    for query in ["車いす", "車椅子", "バリアフリー", "wheelchair", "barrier free"] {
        assert_eq!(set(&pkg, query), accessible, "{query:?}");
    }
    assert_eq!(top(&pkg, "多目的トイレ"), "poi-restroom-acc");
    assert_eq!(top(&pkg, "バリアフリートイレ"), "poi-restroom-acc");
    assert_eq!(top(&pkg, "車いすトイレ"), "poi-restroom-acc");
    assert_eq!(find(&pkg, "おむつ替え"), ["poi-nursing"]);
    assert_eq!(find(&pkg, "ベビーシート"), ["poi-nursing"]);
    assert!(find(&pkg, "オストメイト").is_empty(), "generic wheelchair restroom must not falsely match オストメイト");

    // Raw category strings normalise to the closed set.
    let category = |id: &str| pkg.pois().get(pkg.pois().index_of(id).unwrap()).category;
    assert_eq!(category("poi-locker"), PoiCategory::Locker);
    assert_eq!(category("poi-restroom-m"), PoiCategory::Restroom);
    assert_eq!(category("poi-restroom-acc"), PoiCategory::Restroom);
    assert_eq!(category("poi-nursing"), PoiCategory::NursingRoom);
    assert_eq!(category("poi-ticket-office"), PoiCategory::Ticketing);
    assert_eq!(category("poi-atm"), PoiCategory::Atm);
    assert_eq!(category("poi-bus"), PoiCategory::Bus);
    assert_eq!(category("poi-firstaid"), PoiCategory::FirstAid);
    assert_eq!(category("poi-elevator-a"), PoiCategory::Elevator);
    assert_eq!(category("poi-escalator"), PoiCategory::Escalator);
    assert_eq!(category("poi-cafe"), PoiCategory::Room);
    assert_eq!(category("poi-gate"), PoiCategory::Gate);
    let accessible_restroom = pkg.pois().get(pkg.pois().index_of("poi-restroom-acc").unwrap());
    assert!(accessible_restroom.accessible && accessible_restroom.category_raw == "restroom.wheelchair");
    assert!(!pkg.pois().get(pkg.pois().index_of("poi-restroom-m").unwrap()).accessible);
    assert_eq!(pkg.pois().staff_desks().len(), 3);
}

#[test]
fn ranking_puts_name_matches_above_category_matches() {
    let pkg = demo();
    // The elevator is named exactly this; the accessible restroom only shares the category boost of nothing.
    let hits = run(&pkg, &SearchQuery::new("エレベーター"));
    assert_eq!(ids(&pkg, &hits)[0], "poi-elevator-a");
    assert!(hits[0].score > 90.0);

    // "ATM" is a name prefix and a category word: one POI, scored by the better of the two.
    let hits = run(&pkg, &SearchQuery::new("ATM"));
    assert_eq!(ids(&pkg, &hits), ["poi-atm"]);

    // Scores never increase down the list within the default (no-distance) ordering's tiers.
    let hits = run(&pkg, &SearchQuery::new("ト"));
    assert!(hits.len() >= 3);
    let tiers: Vec<i32> = hits.iter().map(|h| (h.score / 12.0).round() as i32).collect();
    assert!(tiers.windows(2).all(|w| w[0] >= w[1]), "{tiers:?}");
}

#[test]
fn filters_narrow_results() {
    let pkg = demo();
    let levels = pkg.levels();
    let (f1, f2, annex) = (levels.index_of("level-1f").unwrap(), levels.index_of("level-2f").unwrap(), levels.index_of("level-1f-annex").unwrap());

    let on_2f = SearchQuery { level: Some(f2), ..SearchQuery::new("トイレ") };
    assert_eq!(ids(&pkg, &run(&pkg, &on_2f)), ["poi-restroom-acc"]);
    let accessible = SearchQuery { accessible_only: true, ..SearchQuery::new("toilet") };
    assert_eq!(ids(&pkg, &run(&pkg, &accessible)), ["poi-restroom-acc"]);

    // Browsing: no text, just filters.
    let browse = |query: SearchQuery| ids(&pkg, &run(&pkg, &query)).into_iter().collect::<BTreeSet<_>>();
    assert_eq!(browse(SearchQuery { category: Some(PoiCategory::Restroom), ..SearchQuery::new("") }), RESTROOMS.iter().map(|s| s.to_string()).collect());
    assert_eq!(browse(SearchQuery { category: Some(PoiCategory::Restroom), level: Some(f1), ..SearchQuery::new("  ") }).len(), 2);
    assert_eq!(browse(SearchQuery { category: PoiCategory::parse("mothersroom"), ..SearchQuery::new("") }), ["poi-nursing".to_owned()].into());
    assert!(run(&pkg, &SearchQuery::new("")).is_empty(), "no text and no filter lists nothing");

    // Buildings sharing a storey are one floor to the traveller, unless asked for exactly.
    let floor = browse(SearchQuery { level: Some(annex), ..SearchQuery::new("") });
    assert!(floor.contains("poi-annex-kiosk") && floor.contains("poi-locker"));
    assert_eq!(browse(SearchQuery { level: Some(annex), level_scope: LevelScope::Exact, ..SearchQuery::new("") }), ["poi-annex-kiosk".to_owned()].into());

    // Fare zone: what is inside the paid area of zone A.
    let zone_a = pkg.graph().zone_index("zone-a").unwrap();
    assert_eq!(browse(SearchQuery { zone: Some(zone_a), ..SearchQuery::new("") }), ["poi-gate".to_owned(), "poi-platform-1".to_owned()].into());
    assert!(run(&pkg, &SearchQuery { zone: Some(zone_a), ..SearchQuery::new("トイレ") }).is_empty());

    // Voids and staff-only areas are not destinations.
    assert!(find(&pkg, "吹き抜け").is_empty());
    assert_eq!(ids(&pkg, &run(&pkg, &SearchQuery { include_hidden: true, ..SearchQuery::new("吹き抜け") })), ["poi-void"]);

    assert_eq!(run(&pkg, &SearchQuery { limit: 2, ..SearchQuery::new("トイレ") }).len(), 2);
    assert!(run(&pkg, &SearchQuery { limit: 0, ..SearchQuery::new("トイレ") }).is_empty());
}

#[test]
fn step_free_filter_follows_the_graph() {
    // Cut B1F off from every step-free link: its POIs drop out of step-free results.
    let mut fixture = demo_station(&DemoOptions::v1_1());
    for edge in fixture.graph["edges"].as_array_mut().unwrap() {
        if edge["from"] == json!(305) && edge["to"] == json!(310) {
            edge["step_free"] = json!(false);
        }
    }
    let pkg = open(&fixture);
    let all = SearchQuery { level: pkg.levels().index_of("level-b1f"), ..SearchQuery::new("") };
    assert_eq!(ids(&pkg, &run(&pkg, &all)).len(), 2);
    assert!(run(&pkg, &SearchQuery { step_free_only: true, ..all.clone() }).is_empty());

    let connected = demo();
    let all = SearchQuery { level: connected.levels().index_of("level-b1f"), step_free_only: true, ..SearchQuery::new("") };
    assert_eq!(run(&connected, &all).len(), 2);
}

#[test]
fn proximity_ranks_by_straight_line_or_by_walking_cost() {
    let pkg = demo();
    let origin = node(&pkg, 100);
    let here = pkg.graph().node_xyz(origin);

    // Straight-line: nearest restroom first, each hit carrying its distance.
    let near = SearchQuery { near: Some(Near { xyz: here, radius_m: None }), ..SearchQuery::new("トイレ") };
    let hits = run(&pkg, &near);
    assert_eq!(ids(&pkg, &hits), ["poi-restroom-m", "poi-restroom-f", "poi-restroom-acc"]);
    let distances: Vec<f32> = hits.iter().map(|h| h.distance.unwrap()).collect();
    assert!(distances.windows(2).all(|w| w[0] <= w[1]));
    assert!((distances[0] - (60.0f32 * 60.0 + 9.0).sqrt()).abs() < 0.1);

    // Radius cut.
    let close_by = SearchQuery { near: Some(Near { xyz: here, radius_m: Some(61.0) }), ..SearchQuery::new("トイレ") };
    assert_eq!(ids(&pkg, &run(&pkg, &close_by)), ["poi-restroom-m"]);
    // The radius is a sphere: the café one storey up is 6 m away.
    let nearby = SearchQuery { near: Some(Near { xyz: here, radius_m: Some(25.0) }), ..SearchQuery::new("") };
    assert_eq!(ids(&pkg, &run(&pkg, &nearby)), ["poi-books", "poi-cafe", "poi-ticket-office", "poi-info", "poi-bakery"]);
    let same_floor = SearchQuery { level: pkg.levels().index_of("level-1f"), ..nearby };
    assert_eq!(ids(&pkg, &run(&pkg, &same_floor)), ["poi-books", "poi-ticket-office"]);

    // Walking cost: directly overhead is far away on foot. From B1F the café
    // at (0, 3) on 2F is closer in a straight line than the first-aid room,
    // but two elevator rides further.
    let mut session = fresh_session(&pkg);
    let from = node(&pkg, 301);
    let costs = session.costs_from(&RouteRequest::new(from, from, Profile::StepFree)).unwrap();
    let ranked = SearchQuery { node_costs: Some(&costs), category: Some(PoiCategory::Room), ..SearchQuery::new("") };
    let hits = run(&pkg, &ranked);
    assert_eq!(ids(&pkg, &hits)[0], "poi-bakery");
    assert!(hits.windows(2).all(|w| w[0].distance.unwrap() <= w[1].distance.unwrap()));
    assert_eq!(hits[0].distance, Some(0.0));
}

#[test]
fn match_ranges_index_the_displayed_name_in_utf16() {
    let pkg = demo();
    let hit = |query: SearchQuery, id: &str| run(&pkg, &query).into_iter().find(|h| pkg.pois().get(h.poi).id == id).expect("hit");

    assert_eq!(hit(SearchQuery::new("トイレ"), "poi-restroom-m").match_range_utf16, Some((2, 5)));
    assert_eq!(hit(SearchQuery { lang: Lang::En, ..SearchQuery::new("lock") }, "poi-locker").match_range_utf16, Some((5, 9)));
    // Matched through romaji: there is no literal span to highlight.
    assert_eq!(hit(SearchQuery::new("toire"), "poi-restroom-m").match_range_utf16, None);
    // The English name is shown, the query was Japanese.
    assert_eq!(hit(SearchQuery { lang: Lang::En, ..SearchQuery::new("コインロッカー") }, "poi-locker").match_range_utf16, None);
}

#[test]
fn search_stays_fast_on_a_large_synthetic_index() {
    // Not a benchmark (debug builds, shared CI): a guard against accidental
    // quadratic behaviour. Release-mode numbers come from `knz_bench`.
    let mut fixture = demo_station(&DemoOptions::v1_1());
    let author = GraphAuthor::new();
    let stems = ["カフェ", "書店", "ベーカリー", "薬局", "コンビニ", "Bakery", "Books", "Pharmacy", "Gallery", "Kiosk"];
    let pois = fixture.pois["pois"].as_array_mut().unwrap();
    for i in 0..5_000 {
        let name = json!({ "ja": format!("{}{}号店", stems[i % 5], i), "en": format!("{} No. {}", stems[5 + i % 5], i) });
        pois.push(author.poi(
            &format!("poi-bulk-{i}"),
            name,
            ["room", "restroom", "coinlocker", "atm"][i % 4],
            LEVEL_1F,
            ((i % 80) as f64, (i % 7) as f64),
            100 + (i % 5) as u64,
        ));
    }
    let pkg = open(&fixture);
    assert!(pkg.pois().len() > 5_000);

    let queries = ["トイレ", "toire", "カフェ12", "bakery no. 4", "ｺﾝﾋﾞﾆ", "yakkyoku", "書店", "locker", "zzzzzz", "か"];
    let started = std::time::Instant::now();
    let mut total_hits = 0;
    for _ in 0..5 {
        for query in queries {
            total_hits += run(&pkg, &SearchQuery::new(query)).len();
        }
    }
    let per_query = started.elapsed() / 50;
    assert!(total_hits > 0);
    assert!(per_query.as_millis() < 100, "search took {per_query:?} per query on 5k POIs (debug build)");
    assert_eq!(top(&pkg, "カフェ1230号店"), "poi-bulk-1230");
    assert_eq!(top(&pkg, "pharmacy no 4242"), "poi-bulk-4242");
}

#[test]
fn quick_chips_and_paid_filter_match_package_zones_and_counts() {
    // 1. Zoned package (demo_station defines zone-a and zone-b).
    let pkg = demo();
    let summary = summarize_categories(pkg.pois());
    assert!(summary.has_zones);
    assert_eq!(summary.chips.len(), QuickChip::ALL.len());
    assert_eq!(summary.chips.len(), 9);

    let count_of = |id: &str| summary.chips.iter().find(|c| c.id == id).expect("chip").count;
    assert_eq!(count_of("restroom"), 3);
    assert_eq!(count_of("locker"), 1);
    assert_eq!(count_of("ticket_office"), 1);
    assert_eq!(count_of("atm"), 1);
    assert_eq!(count_of("reserved_seat"), 0);
    assert_eq!(count_of("souvenir_bento"), 0);
    assert_eq!(count_of("convenience"), 1); // poi-annex-kiosk
    assert_eq!(count_of("cafe"), 1); // poi-cafe
    assert_eq!(count_of("takeout"), 1); // poi-bakery

    // Every quick-chip count must match the exact number of hits from SearchQuery.
    for chip in QuickChip::ALL {
        let hits = run(&pkg, &SearchQuery { chip: Some(chip), limit: 200, ..SearchQuery::new("") });
        assert_eq!(hits.len() as u32, count_of(chip.id()), "chip {}", chip.id());
    }

    // Paid filter on a zoned package separates paid vs free POIs.
    let paid_only = run(&pkg, &SearchQuery { paid: PaidFilter::Paid, limit: 200, ..SearchQuery::new("") });
    let free_only = run(&pkg, &SearchQuery { paid: PaidFilter::Free, limit: 200, ..SearchQuery::new("") });
    assert_eq!(ids(&pkg, &paid_only), ["poi-platform-1", "poi-gate"]);
    assert!(!free_only.is_empty());
    assert!(!ids(&pkg, &free_only).iter().any(|id| id == "poi-platform-1"));

    // 2. Zoneless package: strip all fare zones; has_zones is false and paid filter is a no-op.
    let mut zoneless_fixture = demo_station(&DemoOptions::v1_1());
    for edge in zoneless_fixture.graph["edges"].as_array_mut().unwrap() {
        let obj = edge.as_object_mut().unwrap();
        obj.remove("fare_zone_id");
        obj["paid_zone"] = json!(false);
    }
    let zoneless = open(&zoneless_fixture);
    let zoneless_summary = summarize_categories(zoneless.pois());
    assert!(!zoneless_summary.has_zones);
    let all_restrooms = run(&zoneless, &SearchQuery { chip: Some(QuickChip::Restroom), ..SearchQuery::new("") });
    let paid_restrooms = run(&zoneless, &SearchQuery { chip: Some(QuickChip::Restroom), paid: PaidFilter::Paid, ..SearchQuery::new("") });
    let free_restrooms = run(&zoneless, &SearchQuery { chip: Some(QuickChip::Restroom), paid: PaidFilter::Free, ..SearchQuery::new("") });
    assert_eq!(all_restrooms.len(), 3);
    assert_eq!(paid_restrooms.len(), 3, "paid filter is a no-op when package has no zones");
    assert_eq!(free_restrooms.len(), 3, "free filter is a no-op when package has no zones");
    // Empty text + paid filter on an unzoned station must stay empty instead of dumping every POI.
    assert!(run(&zoneless, &SearchQuery { paid: PaidFilter::Paid, ..SearchQuery::new("") }).is_empty());
    assert!(run(&zoneless, &SearchQuery { paid: PaidFilter::Free, ..SearchQuery::new("") }).is_empty());

    // 3. Canonical Sta.Navi icon mapping matches Kanizu's Icon::of conventions.
    assert_eq!(stanavi_icon_of_raw("restroom.wheelchair"), Some("multipurpose_toilet"));
    assert_eq!(stanavi_icon_of_raw("coinlocker"), Some("locker"));
    assert_eq!(stanavi_icon_of_raw("mothersroom"), Some("baby"));
    assert_eq!(stanavi_icon_of_raw("vendingmachine.trainticket"), Some("ticket"));
    assert_eq!(stanavi_icon_of_raw("mv"), Some("ticket"));
    assert_eq!(stanavi_icon_of_raw("elevator_up"), Some("elevator_up"));
    assert_eq!(stanavi_icon_of_raw("stairs_down"), Some("stair"));
    let cafe_poi = pkg.pois().get(pkg.pois().index_of("poi-cafe").unwrap());
    assert_eq!(stanavi_icon_of_poi(cafe_poi), "shop");
}

#[test]
fn an_mv_place_is_a_ticket_office_not_a_lift() {
    let mut fixture = demo_station(&DemoOptions::v1_1());
    let author = GraphAuthor::new();
    let pois = fixture.pois["pois"].as_array_mut().unwrap();
    pois.push(author.poi("poi-mv", json!({ "ja": "北窓口" }), "mv", LEVEL_1F, (5.0, 5.0), 100));
    pois.push(author.poi("poi-mv-upper", json!({ "ja": "南窓口" }), "MV", LEVEL_1F, (6.0, 5.0), 100));
    let mut stated = author.poi("poi-mv-accessible", json!({ "ja": "東窓口" }), "mv", LEVEL_1F, (7.0, 5.0), 100);
    stated["accessible"] = json!(true);
    pois.push(stated);
    let pkg = open(&fixture);

    for (id, accessible) in [("poi-mv", false), ("poi-mv-upper", false), ("poi-mv-accessible", true)] {
        let index = pkg.pois().index_of(id).unwrap();
        let poi = pkg.pois().get(index);
        assert_eq!((poi.category, poi.accessible, stanavi_icon_of_poi(poi)), (PoiCategory::Ticketing, accessible, "ticket"), "{id}");
        assert!(pkg.pois().staff_desks().contains(&index), "{id}");
    }
    assert_eq!(find(&pkg, "lift"), ["poi-elevator-a"]);
}

#[test]
fn authored_facility_icons_refine_generic_categories() {
    let mut fixture = demo_station(&DemoOptions::v1_1());
    let pois = fixture.pois["pois"].as_array_mut().unwrap();
    let restroom = pois.iter_mut().find(|p| p["poi_id"] == "poi-restroom-m").unwrap();
    restroom["category"] = json!("restroom");
    restroom["icon_id"] = json!("icon/map_elements/map/facility/map_facility_toilet_man.svg");
    let ticket = pois.iter_mut().find(|p| p["poi_id"] == "poi-ticket-office").unwrap();
    ticket["icon_id"] = json!(null);
    ticket["marker"] = json!("map_facility_midori_no_madoguchi");
    let pkg = open(&fixture);
    let poi = |id| pkg.pois().get(pkg.pois().index_of(id).unwrap());
    assert_eq!(stanavi_icon_of_poi(poi("poi-restroom-m")), "toilet_man");
    assert_eq!(stanavi_icon_of_poi(poi("poi-ticket-office")), "midori_no_madoguchi");
    assert_eq!(poi("poi-restroom-m").category, PoiCategory::Restroom);
    assert_eq!(poi("poi-ticket-office").category, PoiCategory::Ticketing);
}

#[test]
fn five_language_han_fold_dual_romaji_hangul_osa_facets_designators_and_natural_sort() {
    let mut fixture = demo_station(&DemoOptions::v1_1());
    let author = GraphAuthor::new();
    let pois = fixture.pois["pois"].as_array_mut().unwrap();

    // 1. Digit boundary & platform designators: "3・4番線" vs "34番線", plus "2番線" vs "10番線".
    pois.push(author.poi("poi-plat-34-pair", json!({ "ja": "3・4番線", "en": "Platforms 3 & 4" }), "platform", LEVEL_1F, (10.0, 2.0), 100));
    pois.push(author.poi("poi-plat-34-single", json!({ "ja": "34番線", "en": "Platform 34" }), "platform", LEVEL_1F, (11.0, 2.0), 100));
    pois.push(author.poi("poi-plat-2", json!({ "ja": "2番線", "en": "Platform 2", "ja-Hira": "2ばんせん" }), "platform", LEVEL_1F, (12.0, 2.0), 100));
    pois.push(author.poi("poi-plat-10", json!({ "ja": "10番線", "en": "Platform 10", "ja-Hira": "10ばんせん" }), "platform", LEVEL_1F, (13.0, 2.0), 100));

    // 2. Exit designator + soft floor facet non-hiding: "Exit B1" lives on 1F!
    let mut exit_b1 = author.poi("poi-exit-b1", json!({ "ja": "B1出口", "en": "Exit B1" }), "exit", LEVEL_1F, (14.0, 2.0), 100);
    exit_b1["signage_code"] = json!("B1");
    pois.push(exit_b1);
    let mut exit_a1 = author.poi("poi-exit-a1", json!({ "ja": "A1出口", "en": "Exit A1" }), "exit", LEVEL_1F, (15.0, 2.0), 100);
    exit_a1["signage_code"] = json!("A1");
    pois.push(exit_a1);

    // 3. Restroom on B1F for soft floor facet `"toilet b1"`.
    pois.push(author.poi("poi-restroom-b1", json!({ "ja": "地下トイレ", "en": "Basement Restroom" }), "restroom", LEVEL_B1, (10.0, 3.0), 301));

    // 4. Dual romaji gemination guard (`きって` vs `きて`) and English `"access"` non-mangling.
    pois.push(author.poi("poi-kitte", json!({ "ja": "きって売場", "en": "Stamp Counter" }), "shop", LEVEL_1F, (16.0, 2.0), 100));
    pois.push(author.poi("poi-kite", json!({ "ja": "きてカフェ", "en": "Kite Cafe" }), "food", LEVEL_1F, (17.0, 2.0), 100));
    pois.push(author.poi("poi-access", json!({ "ja": "アクセス案内", "en": "Access Desk" }), "information", LEVEL_1F, (18.0, 2.0), 100));

    // 5. Korean POI with compound vowel/coda & 5-language station facility.
    pois.push(author.poi(
        "poi-pharmacy",
        json!({ "ja": "東口薬局", "en": "East Pharmacy", "zh-Hant": "東口藥局", "zh-Hans": "东口药局", "ko": "동쪽 약국" }),
        "shop",
        LEVEL_1F,
        (19.0, 2.0),
        100,
    ));
    pois.push(author.poi("poi-gallery", json!({ "ja": "ギャラリー", "en": "Station Gallery", "ko": "관람실" }), "room", LEVEL_1F, (20.0, 2.0), 100));

    // 6. `ja-Hira` natural Gojūon sort: 桜 (U+685C) < 青 (U+9752) by codepoint,
    //    but あおい < さくら by `ja-Hira` reading!
    pois.push(author.poi("poi-sort-sakura", json!({ "ja": "桜書店", "en": "Sakura Books", "ja-Hira": "さくらしょてん" }), "shop", LEVEL_1F, (21.0, 2.0), 100));
    pois.push(author.poi("poi-sort-aoi", json!({ "ja": "青い書店", "en": "Aoi Books", "ja-Hira": "あおいしょてん" }), "shop", LEVEL_1F, (22.0, 2.0), 100));

    let pkg = open(&fixture);

    // Traditional ↔ Simplified ↔ Shinjitai cross-script Han folding
    for q in ["東口薬局", "東口藥局", "东口药局", "东口書店", "東口書店", "东口书店"] {
        assert!(!find(&pkg, q).is_empty(), "han_fold query {q:?} must match");
    }
    assert_eq!(top(&pkg, "东口药局"), "poi-pharmacy");
    assert_eq!(top(&pkg, "東口藥局"), "poi-pharmacy");
    assert_eq!(top(&pkg, "东口书店"), "poi-books");
    // 5-language category synonyms
    assert!(set(&pkg, "廁所").contains("poi-restroom-m"));
    assert!(set(&pkg, "洗手间").contains("poi-restroom-m"));
    assert!(set(&pkg, "電梯").contains("poi-elevator-a"));
    assert!(set(&pkg, "电梯").contains("poi-elevator-a"));
    assert!(set(&pkg, "儲物櫃").contains("poi-locker"));
    assert!(set(&pkg, "储物柜").contains("poi-locker"));
    assert!(set(&pkg, "화장실").contains("poi-restroom-m"));
    assert!(set(&pkg, "엘리베이터").contains("poi-elevator-a"));
    assert!(set(&pkg, "물품보관함").contains("poi-locker"));

    // Dual romaji streams + OSA-1 typo recovery
    assert_eq!(top(&pkg, "koinroka"), "poi-locker", "degeminated skeleton matches コインロッカー");
    assert_eq!(top(&pkg, "koinkoka"), "poi-locker", "skeleton + OSA-1 matches コインロッカー");
    assert_eq!(top(&pkg, "kitte"), "poi-kitte", "primary romaji ranks きって above きて");
    assert_eq!(top(&pkg, "access"), "poi-access");
    assert!(!find(&pkg, "aces").contains(&"poi-access".to_owned()), "ASCII 'access' must not mangle into 'aces'");
    assert!(set(&pkg, "toielt").contains("poi-restroom-m"), "OSA-1 transposition");
    assert!(set(&pkg, "toilat").contains("poi-restroom-m"), "OSA-1 substitution");
    assert!(set(&pkg, "toillet").contains("poi-restroom-m"), "OSA-1 insertion");
    assert!(set(&pkg, "とれい").contains("poi-restroom-m"), "OSA-1 Japanese kana transposition");

    // Digit-boundary & designators
    let plat3 = set(&pkg, "#plat:3");
    assert!(plat3.contains("poi-plat-34-pair"), "#plat:3 must find 3・4番線");
    assert!(!plat3.contains("poi-plat-34-single"), "#plat:3 must NOT match 34番線");
    assert_eq!(set(&pkg, "#PLAT:3"), plat3, "explicit #PLAT: designator is case-insensitive");
    assert!(find(&pkg, "#PLAT:999").is_empty(), "unknown #PLAT: must not leak into plain-text scans");
    let plat4 = set(&pkg, "#plat:4");
    assert!(plat4.contains("poi-plat-34-pair"), "#plat:4 must find 3・4番線");
    let plat34 = set(&pkg, "#plat:34");
    assert!(plat34.contains("poi-plat-34-single"));
    assert!(!plat34.contains("poi-plat-34-pair"), "3・4番線 must NOT index #plat:34!");
    assert!(!set(&pkg, "34番線").contains("poi-plat-34-pair"), "34番線 must NOT match 3・4番線");
    assert!(set(&pkg, "3番線").contains("poi-plat-34-pair"), "3番線 matches 3・4番線 via #plat:3");
    assert_eq!(top(&pkg, "#exit:a1"), "poi-exit-a1");
    assert_eq!(set(&pkg, "#EXIT:A1"), set(&pkg, "#exit:a1"), "explicit #EXIT: designator is case-insensitive");
    assert_eq!(top(&pkg, "#exit:b1"), "poi-exit-b1");

    // Korean Hangul Jamo + Choseong
    assert!(set(&pkg, "ㅎㅈㅅ").contains("poi-restroom-m"), "Choseong ㅎㅈㅅ -> 화장실");
    assert!(set(&pkg, "ㅇㄹㅂㅇㅌ").contains("poi-elevator-a"), "Choseong ㅇㄹㅂㅇㅌ -> 엘리베이터");
    assert!(set(&pkg, "화장ㅅ").contains("poi-restroom-m"), "partial IME Jamo prefix matches 화장실");
    assert!(set(&pkg, "엘리ㅂ").contains("poi-elevator-a"), "partial IME Jamo prefix matches 엘리베이터");
    assert_eq!(top(&pkg, "ㄱㄹㅅ"), "poi-gallery", "Choseong matches Korean POI name 관람실");
    assert_eq!(top(&pkg, "관람ㅅ"), "poi-gallery", "Jamo matches Korean POI with compound vowel ㅘ");

    // Multi-token soft floor facets: "toilet b1" boosts B1F without hiding "Exit B1" on 1F!
    let toilet_b1 = find(&pkg, "toilet b1");
    assert_eq!(toilet_b1[0], "poi-restroom-b1", "B1F restroom must rank #1 for 'toilet b1'");
    assert!(toilet_b1.len() >= 4, "other floors stay visible below boosted B1F restroom");
    let exit_b1_hits = find(&pkg, "exit b1");
    assert_eq!(exit_b1_hits[0], "poi-exit-b1", "'exit b1' must still find Exit B1 on 1F!");

    // `ja-Hira` natural-numeric no-position sort
    let plats = ids(&pkg, &run(&pkg, &SearchQuery { category: Some(PoiCategory::Platform), lang: Lang::Ja, ..SearchQuery::new("") }));
    let pos2 = plats.iter().position(|id| id == "poi-plat-2").unwrap();
    let pos10 = plats.iter().position(|id| id == "poi-plat-10").unwrap();
    assert!(pos2 < pos10, "2番線 must sort before 10番線 when no position is known: {plats:?}");

    let shops = ids(&pkg, &run(&pkg, &SearchQuery { category: Some(PoiCategory::Shop), lang: Lang::Ja, ..SearchQuery::new("") }));
    let pos_aoi = shops.iter().position(|id| id == "poi-sort-aoi").unwrap();
    let pos_sakura = shops.iter().position(|id| id == "poi-sort-sakura").unwrap();
    assert!(pos_aoi < pos_sakura, "ja-Hira あおいしょてん must sort before さくらしょてん: {shops:?}");
}

#[test]
fn osa_typo_recovery_sets_name_match_for_named_pois_only() {
    let pkg = demo();

    // 4+ char OSA-1 transposition of a named POI (`"Bakery"` -> `"bakrey"`):
    // must keep `name_match == true` so `search.complete` does not drop it.
    let hits = run(&pkg, &SearchQuery::new("bakrey"));
    let bakery = hits.iter().find(|h| pkg.pois().get(h.poi).id == "poi-bakery").expect("OSA-1 recovers poi-bakery");
    assert!(bakery.name_match, "typo-recovered named POI must have name_match = true");

    // Category-only OSA-1 typo (`"toilet"` -> `"toielt"`): recovers restrooms
    // whose own names do not contain `"toilet"`, keeping `name_match == false`.
    let hits = run(&pkg, &SearchQuery::new("toielt"));
    let restroom = hits.iter().find(|h| pkg.pois().get(h.poi).id == "poi-restroom-m").expect("OSA-1 recovers restroom category");
    assert!(!restroom.name_match, "category-only typo recovery must keep name_match = false");
}

#[test]
fn accessibility_boost_requires_prefix_not_stray_substring() {
    let pkg = demo();
    for query in ["wheelchair", "wheel", "accessible"] {
        let hits = set(&pkg, query);
        assert!(hits.contains("poi-restroom-acc") && hits.contains("poi-elevator-a"), "{query:?} must boost accessible POIs: {hits:?}");
    }
    // `"chair"` is only a substring of `"wheelchair"` (quality 60 < SCORE_PREFIX * WEIGHT_ROMAJI = 72)
    // and must not light up every accessible POI in the station.
    assert!(find(&pkg, "chair").is_empty(), "'chair' must not trigger the wheelchair accessibility boost");
}

#[test]
fn bilingual_station_search_synonyms_resolve_expected_categories() {
    let pkg = demo();
    let cases: &[(&[&str], &str)] = &[
        (
            &[
                "精算機",
                "のりこし精算",
                "乗り越し精算",
                "ICチャージ",
                "チャージ",
                "定期券うりば",
                "定期券",
                "fare adjustment",
                "ic top up",
                "top up",
                "recharge",
                "paper ticket",
                "commuter pass",
                "补票机",
                "充值",
                "정산기",
                "충전",
            ],
            "poi-ticket-office",
        ),
        (&["乗り換え改札", "乗換改札", "連絡改札", "IC専用改札", "transfer gate", "interchange gate", "换乘闸机", "轉乘閘門", "환승 개찰구"], "poi-gate"),
        (&["手荷物預かり", "手荷物", "クローク", "cloakroom", "baggage storage", "left luggage", "行李寄放", "수하물 보관", "물품 보관"], "poi-locker"),
        (&["観光案内所", "遺失物", "忘れ物", "lost and found", "concierge", "失物招领", "분실물"], "poi-info"),
        (&["おむつ交換", "ベビーチェア", "baby changing", "changing table", "換尿布", "기저귀"], "poi-nursing"),
    ];
    for &(queries, expected_poi) in cases {
        for &query in queries {
            let hits = set(&pkg, query);
            assert!(hits.contains(expected_poi), "query {query:?} must match {expected_poi}, got {hits:?}");
        }
    }
}
