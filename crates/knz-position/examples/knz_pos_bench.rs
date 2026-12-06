//! Replay benchmark for the positioning engine.
//!
//! ```text
//! cargo run --release -p knz-position --features sim --example knz_pos_bench -- \
//!     [--runs N] [--ticks N] [--train-every-ms N] [LABEL=]PACKAGE.knznav ...
//! ```
//!
//! Always measures the two synthetic stations (a 4-storey underground
//! station and a ~10 000-node 5-storey hub); each `.knznav` argument adds a
//! real package, opened read-only. Packages given without a label are named
//! `Pkg-S`, `Pkg-M`, `Pkg-L`… by node count. Nothing identifying a package
//! (its name, ids, coordinates or path) is printed.
//!
//! Per package it picks `--runs` deterministic multi-storey routes, walks
//! each as a ~`--ticks`-tick sensor stream (PDR steps with noise, a
//! barometer with sensor noise and ambient drift, rides on elevators and
//! escalators) with a train-piston wave every `--train-every-ms`, and
//! reports per-tick latency, false floor jumps, floor-lock accuracy and
//! position RMSE. The process exits non-zero when a tick's p95 exceeds
//! 5 ms, any false floor jump occurs or any storey change is missed.

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use knz_core::package::{OpenOptions, Verify};
use knz_core::routing::overlay::GraphOverlayMask;
use knz_core::routing::{Profile, Route, RouteOutcome, RouteRequest};
use knz_core::session::NavSession;
use knz_core::testkit::{random_station, Rng};
use knz_core::LoadedPackage;
use knz_position::sim::{self, replay_with_update_timer, SimConfig};
use knz_position::topology::{Motion, Topology};
use knz_position::{EngineConfig, PositionEngine};

const TICK_BUDGET_US: u128 = 5_000;
const DEFAULT_UPDATE_BUDGET_US: u128 = 200;

struct Args {
    runs: usize,
    ticks: usize,
    train_every_ms: i64,
    update_budget_us: u128,
    packages: Vec<(Option<String>, String)>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args { runs: 5, ticks: 300, train_every_ms: 9_000, update_budget_us: DEFAULT_UPDATE_BUDGET_US, packages: Vec::new() };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut number = |name: &str| -> Result<i64, String> { it.next().and_then(|v| v.parse().ok()).ok_or_else(|| format!("{name} needs a number")) };
        match arg.as_str() {
            "--runs" => args.runs = number("--runs")?.max(1) as usize,
            "--ticks" => args.ticks = number("--ticks")?.max(20) as usize,
            "--train-every-ms" => args.train_every_ms = number("--train-every-ms")?.max(2_000),
            "--update-budget-us" => args.update_budget_us = number("--update-budget-us")?.max(1) as u128,
            "-h" | "--help" => return Err(String::new()),
            _ => match arg.split_once('=') {
                Some((label, path)) if !label.is_empty() && !label.contains('/') => args.packages.push((Some(label.to_owned()), path.to_owned())),
                _ => args.packages.push((None, arg)),
            },
        }
    }
    Ok(args)
}

#[derive(Default)]
struct Totals {
    runs: usize,
    ticks_us: Vec<u128>,
    updates_us: Vec<u128>,
    false_jumps: u32,
    floor_changes: u32,
    missed: u32,
    latencies_ms: Vec<i64>,
    settled: usize,
    correct: f64,
    sq_error: f64,
    waves: usize,
    rejected: u32,
}

impl Totals {
    fn pct(sorted: &[u128], p: usize) -> u128 {
        sorted.get((sorted.len() * p / 100).min(sorted.len().saturating_sub(1))).copied().unwrap_or(0)
    }
}

/// Deterministic multi-storey routes short enough to walk in the tick budget.
fn pick_routes(pkg: &Arc<LoadedPackage>, topo: &Topology, wanted: usize, max_duration_s: f64) -> Vec<Route> {
    let graph = pkg.graph();
    let n = graph.node_count() as u64;
    let mut session = NavSession::new(pkg.clone());
    let mut rng = Rng::new(0x5eed);
    let mut found: Vec<(usize, Route)> = Vec::new();
    for _ in 0..4_000 {
        if found.len() >= wanted * 4 {
            break;
        }
        let (a, b) = (rng.below(n) as u32, rng.below(n) as u32);
        if sim::group_of(pkg, a) == sim::group_of(pkg, b) {
            continue;
        }
        let Ok(RouteOutcome::Route(route)) = session.route(&RouteRequest::new(a, b, Profile::Fastest), 0) else { continue };
        if route.duration_s > max_duration_s || route.duration_s < 20.0 {
            continue;
        }
        // Storey changes the walk will make, and every hop must be one the simulator can walk.
        let storeys = route.hops.iter().filter(|h| sim::group_of(pkg, h.from) != sim::group_of(pkg, h.to)).count();
        let vertical_ok = route.hops.iter().all(|h| topo.motion(h.edge) != Motion::Ride || graph.edge(h.edge).connector.is_some());
        if storeys > 0 && vertical_ok {
            found.push((storeys, route));
        }
    }
    // Prefer the walks with the most storey changes; ties keep discovery order.
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found.into_iter().take(wanted).map(|(_, r)| r).collect()
}

fn bench(pkg: &Arc<LoadedPackage>, args: &Args) -> (Totals, f64) {
    let started = Instant::now();
    let mut engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    let build_ms = started.elapsed().as_secs_f64() * 1_000.0;
    let topo = Topology::build(pkg.graph(), pkg.levels());
    let lead_in_ms = 6_000;
    // Ticks are 500 ms; leave room for the lead-in, rides and the final wait.
    let max_duration_s = (args.ticks as f64 * 0.5 - 15.0).max(20.0);
    let mut totals = Totals::default();
    for (k, route) in pick_routes(pkg, &topo, args.runs, max_duration_s).iter().enumerate() {
        let config = SimConfig { seed: 1 + k as u64, ..SimConfig::default() };
        let scenario = sim::route_walk(pkg, &topo, route, config, lead_in_ms, args.train_every_ms);
        let tick_ms = (scenario.duration_ms / args.ticks as i64).max(100);
        engine.reset();
        let rejected_before = engine.stats().spikes_rejected;
        let mask = GraphOverlayMask::new(pkg.graph());
        let m = replay_with_update_timer(
            &mut engine,
            &mask,
            &scenario,
            tick_ms,
            |work| {
                let start = Instant::now();
                let out = work();
                totals.ticks_us.push(start.elapsed().as_micros());
                out
            },
            |work| {
                let start = Instant::now();
                let out = work();
                totals.updates_us.push(start.elapsed().as_micros());
                out
            },
            |_, _| {},
        );
        totals.runs += 1;
        totals.false_jumps += m.false_floor_jumps;
        totals.floor_changes += m.true_floor_changes;
        totals.missed += m.missed_transitions;
        totals.latencies_ms.extend(&m.transition_latency_ms);
        totals.settled += m.settled_ticks;
        totals.correct += f64::from(m.floor_accuracy) * m.settled_ticks as f64;
        totals.sq_error += f64::from(m.rmse_m).powi(2) * m.settled_ticks as f64;
        totals.waves += m.spikes_injected;
        totals.rejected += m.spikes_rejected - rejected_before;
    }
    totals.ticks_us.sort_unstable();
    totals.updates_us.sort_unstable();
    totals.latencies_ms.sort_unstable();
    (totals, build_ms)
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            if !message.is_empty() {
                eprintln!("{message}");
            }
            eprintln!("usage: knz_pos_bench [--runs N] [--ticks N] [--train-every-ms N] [--update-budget-us N] [LABEL=]PACKAGE.knznav ...");
            return ExitCode::from(2);
        }
    };

    let mut packages: Vec<(String, Arc<LoadedPackage>)> =
        vec![("Synthetic-4F".to_owned(), sim::load(&sim::synthetic_station())), ("Synthetic-hub-10k".to_owned(), sim::load(&random_station(7, 5, 45, 45)))];
    let mut unlabelled = Vec::new();
    for (i, (label, path)) in args.packages.iter().enumerate() {
        // Read-only: the archive is copied into memory, the file is never written.
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!("package #{}: cannot read ({})", i + 1, error.kind());
                return ExitCode::from(2);
            }
        };
        let options = OpenOptions { verify: Verify::Full, ..OpenOptions::default() };
        let pkg = match LoadedPackage::from_vec(bytes, &options) {
            Ok(pkg) => Arc::new(pkg),
            Err(error) => {
                eprintln!("package #{}: does not open ({})", i + 1, error.code());
                return ExitCode::from(2);
            }
        };
        match label {
            Some(label) => packages.push((label.clone(), pkg)),
            None => unlabelled.push(pkg),
        }
    }
    unlabelled.sort_by_key(|pkg| pkg.graph().node_count());
    let names = ["Pkg-S", "Pkg-M", "Pkg-L"];
    for (i, pkg) in unlabelled.into_iter().enumerate() {
        let label = names.get(i).map_or_else(|| format!("Pkg-{}", i + 1), |s| (*s).to_owned());
        packages.push((label, pkg));
    }

    println!(
        "{} runs per package, ~{} ticks per run, a train every {} ms, update p95 budget {} µs",
        args.runs, args.ticks, args.train_every_ms, args.update_budget_us
    );
    println!();
    println!("| package | nodes | storeys | engine build ms | runs | ticks | upd p50/p95/max µs | tick p50/p95/max µs | storey changes | false floor jumps | missed | change latency p50/max ms | floor-lock accuracy % | RMSE m | waves rejected |");
    println!("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|");
    let mut ok = true;
    for (label, pkg) in &packages {
        let (t, build_ms) = bench(pkg, &args);
        let storeys = pkg.levels().groups().len();
        if t.runs == 0 {
            println!("| {label} | {} | {storeys} | {build_ms:.1} | 0 | — | — | — | — | — | — | — | — | — | — |", pkg.graph().node_count());
            continue;
        }
        let (p50, p95, max) = (Totals::pct(&t.ticks_us, 50), Totals::pct(&t.ticks_us, 95), t.ticks_us.last().copied().unwrap_or(0));
        let (up50, up95, umax) = (Totals::pct(&t.updates_us, 50), Totals::pct(&t.updates_us, 95), t.updates_us.last().copied().unwrap_or(0));
        let accuracy = if t.settled > 0 { 100.0 * t.correct / t.settled as f64 } else { 100.0 };
        let rmse = if t.settled > 0 { (t.sq_error / t.settled as f64).sqrt() } else { 0.0 };
        let latency = match (t.latencies_ms.get(t.latencies_ms.len() / 2), t.latencies_ms.last()) {
            (Some(mid), Some(last)) => format!("{mid}/{last}"),
            _ => "—".to_owned(),
        };
        println!(
            "| {label} | {} | {storeys} | {build_ms:.1} | {} | {} | {up50}/{up95}/{umax} | {p50}/{p95}/{max} | {} | {} | {} | {latency} | {accuracy:.1} | {rmse:.2} | {}/{} |",
            pkg.graph().node_count(),
            t.runs,
            t.ticks_us.len(),
            t.floor_changes,
            t.false_jumps,
            t.missed,
            t.rejected,
            t.waves,
        );
        ok &= p95 < TICK_BUDGET_US && up95 < args.update_budget_us && t.false_jumps == 0 && t.missed == 0;
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        eprintln!(
            "gate failed: tick p95 must stay under {TICK_BUDGET_US} µs and update p95 under {} µs with zero false floor jumps and zero missed storey changes",
            args.update_budget_us
        );
        ExitCode::FAILURE
    }
}
