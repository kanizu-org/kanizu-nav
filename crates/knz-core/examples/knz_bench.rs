//! `knz_bench` — read-only benchmark and verification harness for `.knznav` packages.
//!
//! ```text
//! cargo run --release -p knz-core --features testkit --example knz_bench -- [LABEL=]PATH...
//! KNZ_BENCH_PACKAGES="Pkg-S=/path/a.knznav:Pkg-M=/path/b.knznav" cargo run --release … --example knz_bench
//! ```
//!
//! With no package given it runs against synthetic stations built in memory.
//! Packages are opened read-only and reported under the label you pass
//! (`Pkg-1`, `Pkg-2`, … by default): the harness never prints a path, a
//! station id, a name or a coordinate from inside a package.
//!
//! Exit status is non-zero if any verification fails or a latency gate is missed.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Instant;

use knz_core::guidance::Labels;
use knz_core::package::l10n::Lang;
use knz_core::package::{LoadedPackage, OpenOptions, Verify};
use knz_core::routing::graph::{ConnectorKind, NodeIdx, NO_ASSET};
use knz_core::routing::overlay::Freshness;
use knz_core::routing::walk::WalkTier;
use knz_core::routing::{CostQuery, Profile, Route, RouteOutcome, RouteRequest};
use knz_core::search::category::QuickChip;
use knz_core::search::SearchQuery;
use knz_core::session::NavSession;
use knz_core::testkit::{demo_station, gated_station, random_station, rfc3339, DemoOptions, Rng};

/// ADR gates.
const ROUTE_GATE_US: f64 = 5_000.0;
const SEARCH_GATE_US: f64 = 2_000.0;
/// SPEC §13: `route.costs` with 10 targets. `ToEach` within 2× one route, `FromEach` within 10×.
const TO_EACH_GATE: f64 = 2.0;
const FROM_EACH_GATE: f64 = 10.0;
const COST_TARGETS: usize = 10;

const PAIRS: usize = 200;
const ROUNDS: usize = 5;
const NOW_MS: i64 = 1_893_456_000_000;

/// Words travellers type, in every script the index folds. Generic vocabulary only.
const GENERIC_QUERIES: &[&str] = &[
    "トイレ",
    "といれ",
    "ﾄｲﾚ",
    "toire",
    "toilet",
    "restroom",
    "多機能トイレ",
    "車いす",
    "wheelchair",
    "コインロッカー",
    "ロッカー",
    "coin locker",
    "rokka",
    "エレベーター",
    "erebeta",
    "elevator",
    "lift",
    "エスカレーター",
    "escalator",
    "階段",
    "改札",
    "kaisatsu",
    "gate",
    "きっぷ",
    "kippu",
    "ticket",
    "案内所",
    "information",
    "ATM",
    "atm",
    "バス",
    "basu",
    "bus",
    "タクシー",
    "taxi",
    "授乳室",
    "nursing",
    "救護",
    "first aid",
    "AED",
    "出口",
    "exit",
    "ホーム",
    "platform",
    "カフェ",
    "cafe",
    "店",
    "口",
    "の",
    "a",
    "sh",
    "ka",
    "zzzzqq",
    // 5-language Han-fold, Hangul Jamo & Choseong, and soft floor facets
    "廁所",
    "洗手间",
    "電梯",
    "储物柜",
    "화장실",
    "ㅎㅈㅅ",
    "ㅇㄹㅂㅇㅌ",
    "화장ㅅ",
    "toilet b1",
    "#plat:1",
];

/// Typo-tolerant OSA-1 queries (gated for latency alongside generic search).
const TYPO_QUERIES: &[&str] = &["toielt", "toilat", "toillet", "elevtor", "restrom", "koinkoka", "koinroka", "esukareta", "とれい", "화장살"];

struct Source {
    label: String,
    path: Option<String>,
    synthetic: Option<Vec<u8>>,
}

#[derive(Default)]
struct Stats {
    samples: Vec<f64>,
}

impl Stats {
    fn push(&mut self, micros: f64) {
        self.samples.push(micros);
    }

    fn percentile(&self, p: f64) -> f64 {
        if self.samples.is_empty() {
            return 0.0;
        }
        let mut sorted = self.samples.clone();
        sorted.sort_by(f64::total_cmp);
        sorted[(((sorted.len() - 1) as f64) * p).round() as usize]
    }

    fn summary(&self) -> String {
        format!("{:.0} / {:.0} / {:.0}", self.percentile(0.5), self.percentile(0.95), self.percentile(1.0))
    }
}

fn micros(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1e6
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

#[derive(Default)]
struct Report {
    label: String,
    size_mib: f64,
    schema: String,
    counts: String,
    connectors: String,
    load_full_ms: f64,
    load_index_ms: f64,
    load_none_ms: f64,
    glb: String,
    dedup: String,
    route: Vec<(Profile, Stats, usize, usize)>,
    guide_us: Stats,
    search_names: Stats,
    search_generic: Stats,
    search_typo: Stats,
    search_recall: String,
    nearest_cold: Stats,
    nearest_warm: Stats,
    nearest_hits: String,
    reroute_us: Stats,
    walk_costs: String,
    safety: String,
    failures: Vec<String>,
}

fn open(source: &Source, verify: Verify) -> Result<LoadedPackage, String> {
    let options = OpenOptions { verify, ..OpenOptions::default() };
    match (&source.path, &source.synthetic) {
        (Some(path), _) => LoadedPackage::open_mmap(path, &options).map_err(|e| format!("{} ({})", e, e.code())),
        (None, Some(bytes)) => LoadedPackage::from_slice(bytes, &options).map_err(|e| e.to_string()),
        (None, None) => Err("no source".into()),
    }
}

fn time_open(source: &Source, verify: Verify, runs: usize) -> Result<f64, String> {
    let mut times = Vec::new();
    for _ in 0..runs {
        let started = Instant::now();
        let pkg = open(source, verify)?;
        times.push(micros(started) / 1e3);
        drop(pkg);
    }
    Ok(median(times))
}

/// Every mesh the manifest references must be a slice of the archive
/// memory, a valid GLB, and byte-identical to the file at its reported offset.
fn verify_meshes(pkg: &LoadedPackage, source: &Source, report: &mut Report) {
    let manifest = pkg.manifest();
    let mut paths: BTreeSet<&str> = pkg.levels().groups().iter().map(|g| g.glb_path.as_str()).filter(|p| !p.is_empty()).collect();
    paths.extend(manifest.entries.circulation_glb.as_deref());
    paths.extend(manifest.entries.context_glb.as_deref());

    let file = source.path.as_ref().and_then(|path| std::fs::read(path).ok());
    let backing = pkg.bytes().expect("a package opened from a file or bytes is in memory").as_ptr_range();
    let (mut total, mut aligned, mut checked) = (0u64, 0usize, 0usize);
    for (index, path) in paths.iter().enumerate() {
        let glb = match pkg.glb(path) {
            Ok(glb) => glb,
            Err(error) => {
                report.failures.push(format!("mesh #{index}: {}", error.code()));
                continue;
            }
        };
        let range = glb.bytes.as_ptr_range();
        let inside = backing.start <= range.start && range.end <= backing.end;
        let offset_matches = glb.file_offset == range.start as u64 - backing.start as u64;
        let header_ok = &glb.bytes[..4] == b"glTF" && glb.declared_len as usize <= glb.bytes.len();
        let file_matches = file
            .as_ref()
            .is_none_or(|file| file.get(glb.file_offset as usize..glb.file_offset as usize + glb.bytes.len()).is_some_and(|expected| expected == &*glb.bytes));
        if !(inside && offset_matches && header_ok && file_matches) {
            report
                .failures
                .push(format!("mesh #{index}: zero-copy check failed (inside={inside} offset={offset_matches} header={header_ok} file={file_matches})"));
        }
        checked += 1;
        total += glb.bytes.len() as u64;
        aligned += usize::from(glb.aligned);
    }
    let circulation = if manifest.entries.circulation_glb.is_some() { "yes" } else { "no" };
    let context = if manifest.entries.context_glb.is_some() { "yes" } else { "no" };
    report.glb = format!(
        "{checked}/{} slices verified in-place ({:.1} MiB, {aligned} on 64-byte offsets, mmap={}, circulation={circulation}, context={context})",
        paths.len(),
        total as f64 / (1 << 20) as f64,
        pkg.is_memory_mapped()
    );
    report.dedup = format!("{} manifest floors → {} distinct floor GLBs", manifest.floors.len(), pkg.levels().distinct_floor_glbs());
}

/// Random origin/destination pairs on different storeys that a walker can connect.
fn multi_floor_pairs(pkg: &Arc<LoadedPackage>, rng: &mut Rng) -> Vec<(NodeIdx, NodeIdx)> {
    let graph = pkg.graph();
    let levels = pkg.levels();
    let mut session = NavSession::new(pkg.clone());
    let mut pairs = Vec::new();
    let mut attempts = 0;
    while pairs.len() < PAIRS && attempts < PAIRS * 200 {
        attempts += 1;
        let (a, b) = (rng.below(graph.node_count() as u64) as NodeIdx, rng.below(graph.node_count() as u64) as NodeIdx);
        if levels.same_floor(graph.node_level(a), graph.node_level(b)) {
            continue;
        }
        if session.route(&RouteRequest::new(a, b, Profile::Shortest), NOW_MS).is_ok_and(|o| o.route().is_some()) {
            pairs.push((a, b));
        }
    }
    pairs
}

fn route_is_step_free(pkg: &LoadedPackage, session: &NavSession, route: &Route) -> Result<(), String> {
    let graph = pkg.graph();
    for hop in &route.hops {
        let edge = graph.edge(hop.edge);
        if !edge.step_free || matches!(edge.connector, Some(ConnectorKind::Stairs | ConnectorKind::Escalator)) {
            return Err("a step_free route crosses a stepped edge".into());
        }
        if edge.asset != NO_ASSET && session.mask().is_blocked(edge.asset) {
            return Err("a route crosses a blocked asset".into());
        }
    }
    if !route.step_free {
        return Err("route.step_free is false on a StepFree route".into());
    }
    Ok(())
}

fn bench_routing(pkg: &Arc<LoadedPackage>, pairs: &[(NodeIdx, NodeIdx)], report: &mut Report) {
    let mut session = NavSession::new(pkg.clone());
    for profile in [Profile::Shortest, Profile::Fastest, Profile::StepFree] {
        let mut per_pair = vec![Vec::with_capacity(ROUNDS); pairs.len()];
        let (mut found, mut refused) = (0, 0);
        for round in 0..=ROUNDS {
            for (index, &(from, to)) in pairs.iter().enumerate() {
                let request = RouteRequest::new(from, to, profile);
                let started = Instant::now();
                let outcome = session.route(&request, NOW_MS);
                let elapsed = micros(started);
                // Round 0 warms caches and the scratch buffer.
                if round == 0 {
                    match outcome {
                        Ok(RouteOutcome::Route(route)) => {
                            found += 1;
                            if profile == Profile::StepFree {
                                if let Err(why) = route_is_step_free(pkg, &session, &route) {
                                    report.failures.push(format!("pair #{index}: {why}"));
                                }
                            }
                        }
                        Ok(_) => refused += 1,
                        Err(error) => report.failures.push(format!("pair #{index}: {error}")),
                    }
                } else {
                    per_pair[index].push(elapsed);
                }
            }
        }
        let mut stats = Stats::default();
        per_pair.into_iter().for_each(|times| stats.push(median(times)));
        if stats.percentile(1.0) > ROUTE_GATE_US {
            report.failures.push(format!("{profile:?} routing max {:.0} µs exceeds the {ROUTE_GATE_US:.0} µs gate", stats.percentile(1.0)));
        }
        report.route.push((profile, stats, found, refused));
    }

    // Turn-by-turn construction on top of a planned route.
    for &(from, to) in pairs {
        if let Ok(RouteOutcome::Route(route)) = session.route(&RouteRequest::new(from, to, Profile::Fastest), NOW_MS) {
            let started = Instant::now();
            let guided = session.guide(&route, &Labels::default());
            report.guide_us.push(micros(started));
            if guided.steps.len() < 2 {
                report.failures.push("guidance produced no steps".into());
            }
        }
    }
}

fn bench_search(pkg: &Arc<LoadedPackage>, report: &mut Report) {
    let (index, pois, levels) = (pkg.search_index(), pkg.pois(), pkg.levels());
    let run = |text: &str, lang: Lang| {
        let started = Instant::now();
        let hits = index.search(pois, levels, &SearchQuery { lang, limit: 20, ..SearchQuery::new(text) });
        (micros(started), hits)
    };

    // Every POI, by its own name in each language it has, typed in full and as a 2-character prefix.
    let (mut asked, mut answered) = (0usize, 0usize);
    for (poi_index, poi) in pois.all().iter().enumerate() {
        if poi.hidden {
            continue;
        }
        let mut names = vec![(poi.name.ja(), Lang::Ja)];
        if poi.name.en() != poi.name.ja() {
            names.push((poi.name.en(), Lang::En));
        }
        for (name, locale) in names {
            let (elapsed, hits) = run(name, locale);
            report.search_names.push(elapsed);
            asked += 1;
            // Found itself, or a POI sharing the same name (chains, numbered facilities).
            answered += usize::from(hits.iter().any(|h| h.poi as usize == poi_index || pois.get(h.poi).name.get(locale) == name));
            let prefix: String = name.chars().take(2).collect();
            report.search_names.push(run(&prefix, locale).0);
        }
    }
    for _ in 0..20 {
        for query in GENERIC_QUERIES {
            report.search_generic.push(run(query, Lang::Ja).0);
        }
        for query in TYPO_QUERIES {
            report.search_typo.push(run(query, Lang::Ja).0);
        }
    }
    report.search_recall = format!("{answered}/{asked} name queries return the POI in the top 20");
    if answered * 100 < asked * 99 {
        report.failures.push(format!("search recall too low: {answered}/{asked}"));
    }
    for (name, stats) in [("name", &report.search_names), ("generic", &report.search_generic), ("typo", &report.search_typo)] {
        if stats.percentile(1.0) > SEARCH_GATE_US {
            report.failures.push(format!("{name} search max {:.0} µs exceeds the {SEARCH_GATE_US:.0} µs gate", stats.percentile(1.0)));
        }
    }
}

/// "Nearest X" from where the traveller stands: the gate-frontier flood
/// plus a walking-ranked chip query. Cold moves the origin every call (a
/// fresh flood); warm repeats the last origin (the per-POI cost cache).
fn bench_nearest(pkg: &Arc<LoadedPackage>, origins: &[NodeIdx], report: &mut Report) {
    let mut session = NavSession::new(pkg.clone());
    let chips: Vec<QuickChip> = QuickChip::ALL.iter().copied().filter(|chip| pkg.pois().all().iter().any(|p| !p.hidden && chip.matches(p))).collect();
    let (mut queries, mut empty, mut same_zone_first) = (0usize, 0usize, 0usize);
    for (round, &origin) in origins.iter().enumerate() {
        let request = RouteRequest::new(origin, origin, Profile::Fastest);
        for warm in [false, true] {
            let chip = chips[round % chips.len().max(1)];
            let started = Instant::now();
            let at = session.node_origin(origin);
            let walks = match session.poi_walks(at, &request) {
                Ok(walks) => walks.to_vec(),
                Err(error) => {
                    report.failures.push(format!("nearest: walks failed: {error:?}"));
                    return;
                }
            };
            let hits = session.search(&SearchQuery { chip: Some(chip), walks: Some(&walks), limit: 20, ..SearchQuery::new("") });
            let elapsed = micros(started);
            if warm { &mut report.nearest_warm } else { &mut report.nearest_cold }.push(elapsed);
            queries += 1;
            let reachable: Vec<_> = hits.iter().filter(|h| h.walk.is_some_and(|w| w.reachable())).collect();
            if reachable.is_empty() {
                empty += 1;
            } else if reachable[0].walk.is_some_and(|w| w.tier == WalkTier::SameZone) {
                same_zone_first += 1;
            }
        }
    }
    report.nearest_hits = format!("{} of {queries} chip queries reach a place, {same_zone_first} with a same-zone #1", queries - empty);
    if chips.is_empty() || empty * 4 > queries {
        report.failures.push(format!("nearest: too many empty answers ({empty}/{queries}, {} chips)", chips.len()));
    }
    for (name, stats) in [("cold", &report.nearest_cold), ("warm", &report.nearest_warm)] {
        if stats.percentile(0.95) > SEARCH_GATE_US {
            report.failures.push(format!("nearest ({name}) p95 {:.0} µs exceeds the {SEARCH_GATE_US:.0} µs gate", stats.percentile(0.95)));
        }
    }
}

/// Fastest of `runs` timings of `f`, in µs: the cost of the work, not of the machine's other load.
fn best_of(runs: usize, mut f: impl FnMut()) -> f64 {
    (0..runs)
        .map(|_| {
            let started = Instant::now();
            f();
            micros(started)
        })
        .fold(f64::INFINITY, f64::min)
}

/// `walk_costs` as car choice uses it: the access points of one platform,
/// here the [`COST_TARGETS`] nodes of one zone nearest a random node. Each
/// row must equal `route()` for its pair. `ToEach` is timed against the route
/// to its farthest target (the one its search must reach), `FromEach`
/// against the mean route back.
fn bench_walk_costs(pkg: &Arc<LoadedPackage>, origins: &[NodeIdx], rng: &mut Rng, report: &mut Report) {
    let graph = pkg.graph();
    let mut session = NavSession::new(pkg.clone());
    let (mut to_each, mut from_each, mut mismatches) = (Vec::new(), Vec::new(), 0usize);
    for &from in origins.iter().take(20) {
        let centre = graph.node_xyz(rng.below(graph.node_count() as u64) as NodeIdx);
        let zone = graph.node_zone(from);
        let distance = |n: NodeIdx| graph.node_xyz(n).iter().zip(centre).map(|(a, b)| (a - b) * (a - b)).sum::<f32>();
        let mut targets: Vec<NodeIdx> = (0..graph.node_count() as NodeIdx).filter(|&n| graph.node_zone(n) == zone && n != from).collect();
        targets.sort_by(|&a, &b| distance(a).total_cmp(&distance(b)));
        targets.truncate(COST_TARGETS);
        if targets.len() < COST_TARGETS {
            continue;
        }
        let request = RouteRequest::new(from, from, Profile::StepFree);
        let Ok(table) = session.walk_costs(CostQuery::ToEach { from, targets: &targets }, &request, 0) else {
            report.failures.push("walk_costs refused a same-zone query".into());
            return;
        };
        let back = session.walk_costs(CostQuery::FromEach { origins: &targets, to: from }, &request, 0).expect("known nodes");
        for (row, &target) in table.rows.iter().zip(&targets) {
            for (cost, pair) in [(row.cost, (from, target)), (back.rows[table.rows.iter().position(|r| r.node == target).unwrap()].cost, (target, from))] {
                let route = session.route(&RouteRequest { from: pair.0, to: pair.1, ..request }, 0).ok();
                let expected = route.as_ref().and_then(RouteOutcome::route).map(|r| (r.duration_s, r.distance_m));
                if cost.map(|c| (c.duration_s, c.distance_m)) != expected {
                    mismatches += 1;
                }
            }
        }
        let reached: Vec<NodeIdx> = table.rows.iter().filter(|r| r.cost.is_some()).map(|r| r.node).collect();
        if reached.is_empty() {
            continue;
        }
        let out = |to: NodeIdx| RouteRequest { to, ..request };
        let farthest = reached.iter().map(|&t| best_of(5, || drop(session.route(&out(t), 0)))).fold(0.0, f64::max);
        to_each.push(best_of(5, || drop(session.walk_costs(CostQuery::ToEach { from, targets: &targets }, &request, 0))) / farthest);
        // The same routes in the same order, so both sides pay the same cache misses.
        let routes_back = best_of(5, || {
            for &o in &targets {
                drop(session.route(&RouteRequest { from: o, to: from, ..request }, 0));
            }
        });
        let back_mean = routes_back / targets.len() as f64;
        from_each.push(best_of(5, || drop(session.walk_costs(CostQuery::FromEach { origins: &targets, to: from }, &request, 0))) / back_mean);
    }
    if to_each.is_empty() {
        report.walk_costs = "no zone with enough reachable targets".into();
        return;
    }
    let (to_each, from_each) = (median(to_each), median(from_each));
    report.walk_costs = format!(
        "StepFree, {COST_TARGETS} clustered targets: ToEach {to_each:.2}× the farthest route, FromEach {from_each:.2}× the mean route (medians); {mismatches} rows differ from route()"
    );
    if mismatches > 0 {
        report.failures.push(format!("walk_costs: {mismatches} rows differ from route()"));
    }
    if to_each > TO_EACH_GATE || from_each > FROM_EACH_GATE {
        report.failures.push(format!("walk_costs: ToEach {to_each:.2}× / FromEach {from_each:.2}× miss the {TO_EACH_GATE}× / {FROM_EACH_GATE}× gates"));
    }
}

/// ADR-05 on real topology: block the elevators a step-free route uses, one
/// tap at a time, until none is left. Every answer on the way must be a
/// step-free route or a typed refusal.
fn verify_step_free_safety(pkg: &Arc<LoadedPackage>, pairs: &[(NodeIdx, NodeIdx)], report: &mut Report) {
    let graph = pkg.graph();
    let overlay = |age_ms: i64, outages: &[String]| {
        serde_json::to_vec(&serde_json::json!({
            "generated_at": rfc3339(NOW_MS - age_ms), "valid_until": rfc3339(NOW_MS - age_ms + 3_600_000),
            "outages": outages.iter().map(|id| serde_json::json!({ "asset_id": id })).collect::<Vec<_>>(),
        }))
        .expect("overlay json")
    };

    let (mut trips, mut detours, mut refusals, mut checks, mut stale_checks) = (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut violations: Vec<String> = Vec::new();
    for (index, &(from, to)) in pairs.iter().enumerate() {
        let request = RouteRequest::new(from, to, Profile::StepFree);
        let mut session = NavSession::new(pkg.clone());
        session.apply_overlay_json(&overlay(60_000, &[])).expect("fresh overlay applies");
        let Ok(RouteOutcome::Route(mut route)) = session.route(&request, NOW_MS) else { continue };
        trips += 1;
        let mut taps: Vec<String> = Vec::new();
        loop {
            checks += 1;
            if let Err(why) = route_is_step_free(pkg, &session, &route) {
                violations.push(format!("pair #{index}: {why}"));
                break;
            }
            let guided = session.guide(&route, &Labels::default());
            let Some(step) = guided.steps.iter().position(|s| s.asset_id.is_some() && s.floor_change.is_some()) else { break };
            let asset_id = guided.steps[step].asset_id.clone().expect("checked");
            taps.push(asset_id.clone());

            let started = Instant::now();
            let outcome = session.reroute_avoiding_step(&guided, step, &request, NOW_MS);
            report.reroute_us.push(micros(started));
            match outcome {
                Ok(RouteOutcome::Route(next)) => {
                    detours += 1;
                    let uses_blocked = next.hops.iter().any(|h| {
                        let asset = graph.edge(h.edge).asset;
                        asset != NO_ASSET && *graph.asset(asset).key == *asset_id
                    });
                    if uses_blocked {
                        violations.push(format!("pair #{index}: the detour still uses the blocked asset"));
                        break;
                    }
                    // The detour starts where the tapped step began; continue from there.
                    route = next;
                }
                Ok(RouteOutcome::StepFreeBlockedByOutage(blocked)) => {
                    refusals += 1;
                    checks += 1;
                    if blocked.blocking_asset_ids.is_empty() || !blocked.blocking_asset_ids.iter().all(|id| taps.contains(id)) {
                        violations.push(format!("pair #{index}: refusal blames assets that are not blocked"));
                    }
                    if blocked.stale_overlay_warning {
                        violations.push(format!("pair #{index}: fresh overlay reported as stale"));
                    }
                    break;
                }
                Ok(RouteOutcome::NoRoute(_)) => {
                    violations.push(format!("pair #{index}: outage reported as a plain no-route"));
                    break;
                }
                Err(error) => {
                    violations.push(format!("pair #{index}: {error}"));
                    break;
                }
            }
        }

        // The same outages arriving from the server, eleven minutes stale:
        // still masked, and every outcome carries the warning.
        if !taps.is_empty() && index % 4 == 0 {
            let mut session = NavSession::new(pkg.clone());
            session.apply_overlay_json(&overlay(11 * 60_000, &taps)).expect("stale overlay applies");
            stale_checks += 1;
            match session.route(&request, NOW_MS) {
                Ok(outcome) => {
                    if !outcome.stale_overlay_warning() || session.overlay_status(NOW_MS).freshness != Freshness::TooOld {
                        violations.push(format!("pair #{index}: stale overlay did not raise stale_overlay_warning"));
                    }
                    match outcome {
                        RouteOutcome::Route(route) => {
                            if let Err(why) = route_is_step_free(pkg, &session, &route) {
                                violations.push(format!("pair #{index} (server outage): {why}"));
                            }
                        }
                        RouteOutcome::StepFreeBlockedByOutage(blocked) => {
                            if !blocked.blocking_asset_ids.iter().all(|id| taps.contains(id)) {
                                violations.push(format!("pair #{index} (server outage): refusal blames unblocked assets"));
                            }
                        }
                        RouteOutcome::NoRoute(_) => violations.push(format!("pair #{index} (server outage): plain no-route")),
                    }
                }
                Err(error) => violations.push(format!("pair #{index}: {error}")),
            }
        }
    }
    report.safety = format!(
        "{} — {trips} step-free trips, {detours} one-tap detours, {refusals} StepFreeBlockedByOutage, {checks} route checks, {stale_checks} stale-overlay checks, {} violations",
        if violations.is_empty() { "PASS" } else { "FAIL" },
        violations.len()
    );
    report.failures.extend(violations.into_iter().take(5));
}

fn bench(source: &Source) -> Report {
    let mut report = Report { label: source.label.clone(), ..Report::default() };
    let size = match (&source.path, &source.synthetic) {
        (Some(path), _) => std::fs::metadata(path).map(|m| m.len()).unwrap_or(0),
        (None, Some(bytes)) => bytes.len() as u64,
        _ => 0,
    };
    report.size_mib = size as f64 / (1 << 20) as f64;

    // Warm the page cache once so the three modes are compared like for like.
    let pkg = match open(source, Verify::Full) {
        Ok(pkg) => Arc::new(pkg),
        Err(error) => {
            report.failures.push(format!("open failed: {error}"));
            return report;
        }
    };
    for (verify, slot) in [(Verify::Full, &mut report.load_full_ms), (Verify::Index, &mut report.load_index_ms), (Verify::None, &mut report.load_none_ms)] {
        match time_open(source, verify, 5) {
            Ok(ms) => *slot = ms,
            Err(error) => report.failures.push(format!("open ({verify:?}) failed: {error}")),
        }
    }

    let manifest = pkg.manifest();
    report.schema = format!(
        "{}.{} (content_hash {:?}, frame {:?}{})",
        manifest.schema_version.major,
        manifest.schema_version.minor,
        pkg.verification().content_hash,
        manifest.frame,
        if manifest.frame_declared.is_some() { "" } else { " by default" }
    );
    let graph = pkg.graph();
    report.counts = format!(
        "{} nodes, {} edges, {} levels, {} POIs, {} connector assets",
        graph.node_count(),
        graph.edge_count(),
        pkg.levels().len(),
        pkg.pois().len(),
        graph.assets().iter().filter(|a| a.connector.is_some()).count()
    );

    let anonymous = graph.anonymous_connectors();
    let elevators = || graph.assets().iter().enumerate().filter(|(_, a)| a.connector == Some(ConnectorKind::Elevator));
    report.connectors = format!(
        "{} elevators, {} of them with more than one segment (one wait per ride); {} connector/gate edges ({} elevator) in {} assets have no id a server overlay can target",
        elevators().count(),
        elevators().filter(|&(asset, _)| graph.asset_edges(asset as u32).len() > 1).count(),
        anonymous.edges,
        anonymous.elevator_edges,
        anonymous.assets
    );

    verify_meshes(&pkg, source, &mut report);
    let mut rng = Rng::new(0x5EED ^ graph.node_count() as u64);
    let pairs = multi_floor_pairs(&pkg, &mut rng);
    if pairs.len() < 50 && pkg.levels().len() > 1 {
        report.failures.push(format!("only {} multi-floor pairs found; need at least 50", pairs.len()));
    }
    bench_routing(&pkg, &pairs, &mut report);
    bench_search(&pkg, &mut report);
    let origins: Vec<NodeIdx> = (0..PAIRS).map(|_| rng.below(graph.node_count() as u64) as NodeIdx).collect();
    bench_nearest(&pkg, &origins, &mut report);
    bench_walk_costs(&pkg, &origins, &mut rng, &mut report);
    verify_step_free_safety(&pkg, &pairs, &mut report);
    report
}

fn sources() -> Vec<Source> {
    let mut specs: Vec<String> = std::env::args().skip(1).collect();
    if specs.is_empty() {
        specs = std::env::var("KNZ_BENCH_PACKAGES").map(|list| list.split(':').filter(|s| !s.is_empty()).map(str::to_owned).collect()).unwrap_or_default();
    }
    if specs.is_empty() {
        return vec![
            Source { label: "Synthetic demo".into(), path: None, synthetic: Some(demo_station(&DemoOptions::v1_1()).build()) },
            Source { label: "Synthetic grid (6 storeys)".into(), path: None, synthetic: Some(random_station(42, 6, 40, 30).build()) },
            Source { label: "Synthetic fare gates".into(), path: None, synthetic: Some(gated_station(42).build()) },
        ];
    }
    specs
        .iter()
        .enumerate()
        .map(|(index, spec)| match spec.split_once('=') {
            Some((label, path)) => Source { label: label.to_owned(), path: Some(path.to_owned()), synthetic: None },
            None => Source { label: format!("Pkg-{}", index + 1), path: Some(spec.clone()), synthetic: None },
        })
        .collect()
}

fn main() {
    let reports: Vec<Report> = sources().iter().map(bench).collect();

    for report in &reports {
        println!("## {} ({:.0} MiB)", report.label, report.size_mib);
        println!("- schema: {}", report.schema);
        println!("- graph: {}", report.counts);
        println!("- connectors: {}", report.connectors);
        println!(
            "- open + index: {:.1} ms full verify, {:.1} ms index verify (trusted reopen), {:.1} ms no hashing",
            report.load_full_ms, report.load_index_ms, report.load_none_ms
        );
        println!("- meshes: {}", report.glb);
        println!("- dedup: {}", report.dedup);
        for (profile, stats, found, refused) in &report.route {
            println!("- A* {profile:?}: p50/p95/max {} µs over {} multi-floor pairs ({found} routed, {refused} refused)", stats.summary(), stats.samples.len());
        }
        println!("- guidance build: p50/p95/max {} µs", report.guide_us.summary());
        println!(
            "- search by POI name (full + 2-char prefix, ja/en): p50/p95/max {} µs over {} queries",
            report.search_names.summary(),
            report.search_names.samples.len()
        );
        println!("- search generic vocabulary: p50/p95/max {} µs over {} queries", report.search_generic.summary(), report.search_generic.samples.len());
        println!("- search typo (OSA-1): p50/p95/max {} µs over {} queries", report.search_typo.summary(), report.search_typo.samples.len());
        println!("- search recall: {}", report.search_recall);
        println!(
            "- nearest (flood + walking-ranked chip): cold p50/p95/max {} µs, warm {} µs; {}",
            report.nearest_cold.summary(),
            report.nearest_warm.summary(),
            report.nearest_hits
        );
        println!("- one-tap block + reroute: p50/p95/max {} µs over {} taps", report.reroute_us.summary(), report.reroute_us.samples.len());
        println!("- walk costs: {}", report.walk_costs);
        println!("- StepFree safety: {}", report.safety);
        for failure in &report.failures {
            println!("- FAILURE: {failure}");
        }
        println!();
    }

    println!(
        "| Package | Load full / index (ms) | A* Shortest p50/p95/max (µs) | A* Fastest (µs) | A* StepFree (µs) | Search p50/p95/max (µs) | StepFree safety |"
    );
    println!("|---|---|---|---|---|---|---|");
    for report in &reports {
        let route = |profile: Profile| report.route.iter().find(|r| r.0 == profile).map_or_else(|| "—".to_owned(), |r| r.1.summary());
        println!(
            "| {} ({:.0} MiB) | {:.1} / {:.1} | {} | {} | {} | {} | {} |",
            report.label,
            report.size_mib,
            report.load_full_ms,
            report.load_index_ms,
            route(Profile::Shortest),
            route(Profile::Fastest),
            route(Profile::StepFree),
            report.search_names.summary(),
            report.safety.split(" — ").next().unwrap_or("?"),
        );
    }

    if reports.iter().any(|report| !report.failures.is_empty()) {
        std::process::exit(1);
    }
}
