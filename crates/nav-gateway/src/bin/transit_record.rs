//! Offline study, not a gateway route. Never supply an ODPT key.
//! `cargo run -p nav-gateway --bin transit_record -- --help`

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, UNIX_EPOCH};

use nav_gateway::clock::{rfc3339, Clock, SystemClock};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::time::{sleep, Instant};

#[path = "transit_record/analyze.rs"]
mod analyze;
#[cfg(test)]
#[path = "transit_record/tests.rs"]
mod tests;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const USAGE: &str = "transit_record record --out-dir EMPTY_EXTERNAL_DIR [--interval 20s] [--duration 7d] [--samples N] [--gtfs-url PUBLIC_TOEI_ZIP]
transit_record analyze --in-dir DIR
Times: positive integer seconds or s/m/h/d. A sample is one Train + TrainInformation round.
Without a limit, record until Ctrl-C or SIGTERM. Optional GTFS extraction needs unzip.
Only direct public Toei ZIPs are accepted; signed storage redirects are refused.
Analyze streams the daily files and prints JSON offline. To resolve active service,
include Toei calendar.txt and calendar_dates.txt alongside the recordings.";
const API: &str = "https://api-public.odpt.org/api/v4";
const TOEI: &str = "odpt.Operator:Toei";
const JST: i64 = 9 * 3_600_000;

struct Options {
    dir: PathBuf,
    interval: Duration,
    duration: Option<Duration>,
    samples: Option<u64>,
    gtfs: Option<Url>,
}

fn positive(s: &str) -> Result<u64> {
    s.parse().ok().filter(|n| *n > 0).ok_or("expected a positive integer".into())
}

fn duration(s: &str) -> Result<Duration> {
    let (n, scale) = match s.as_bytes().last() {
        Some(b's') => (&s[..s.len() - 1], 1),
        Some(b'm') => (&s[..s.len() - 1], 60),
        Some(b'h') => (&s[..s.len() - 1], 3600),
        Some(b'd') => (&s[..s.len() - 1], 86400),
        _ => (s, 1),
    };
    Ok(Duration::from_secs(positive(n)?.checked_mul(scale).ok_or("duration too large")?))
}

fn public_zip(s: &str) -> Result<Url> {
    let error = "expected a public HTTPS Toei .zip on api-public.odpt.org, without credentials, query or fragment";
    let path = s.strip_prefix(&format!("{API}/files/Toei/")).ok_or(error)?;
    if !path.ends_with(".zip") || path.contains("..") || !path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/_-.".contains(&b)) {
        return Err(error.into());
    }
    Url::parse(s).map_err(|_| error.into())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("analyze") if args.next().as_deref() == Some("--in-dir") => {
            let dir = args.next().ok_or(USAGE)?;
            if args.next().is_some() {
                return Err(USAGE.into());
            }
            println!("{}", serde_json::to_string_pretty(&analyze::report(Path::new(&dir))?)?);
            return Ok(());
        }
        Some("record") => (),
        Some("--help" | "-h") => {
            println!("{USAGE}");
            return Ok(());
        }
        _ => return Err(USAGE.into()),
    }
    let mut dir = None;
    let mut opts = Options { dir: PathBuf::new(), interval: Duration::from_secs(20), duration: None, samples: None, gtfs: None };
    while let Some(flag) = args.next() {
        let value = args.next().ok_or(USAGE)?;
        match flag.as_str() {
            "--out-dir" => dir = Some(PathBuf::from(value)),
            "--interval" => opts.interval = duration(&value)?,
            "--duration" => opts.duration = Some(duration(&value)?),
            "--samples" => opts.samples = Some(positive(&value)?),
            "--gtfs-url" => opts.gtfs = Some(public_zip(&value)?),
            _ => return Err(USAGE.into()),
        }
    }
    opts.dir = external_dir(&dir.ok_or(USAGE)?)?;
    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?.recv().await;
        Ok(())
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<Result<()>>();
    tokio::select! {
        result = record(&opts) => result,
        result = tokio::signal::ctrl_c() => Ok(result?),
        result = terminate => result,
        _ = sleep(opts.duration.unwrap_or(Duration::MAX)), if opts.duration.is_some() => Ok(()),
    }
}

fn reject_git(path: &Path) -> Result<()> {
    for parent in path.ancestors() {
        // A linked worktree has a .git file. Fail closed on inaccessible ancestors.
        match parent.join(".git").symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            _ => return Err("recordings must be outside a Git checkout".into()),
        }
    }
    Ok(())
}

fn external_dir(path: &Path) -> Result<PathBuf> {
    let path = std::path::absolute(path)?;
    reject_git(&path)?;
    for ancestor in path.ancestors() {
        if ancestor.try_exists()? {
            reject_git(&ancestor.canonicalize()?)?;
            break;
        }
    }
    fs::create_dir_all(&path)?;
    let dir = path.canonicalize()?;
    reject_git(&dir)?;
    if dir.read_dir()?.next().is_some() {
        return Err("choose an empty output directory outside Git".into());
    }
    Ok(dir)
}

#[derive(Debug, Serialize, Deserialize)]
struct Sample {
    feed: String,
    req_unix_ms: i64,
    resp_unix_ms: i64,
    server_date_unix_ms: Option<i64>,
    clock_offset_ms: Option<i64>,
    clock_uncertainty_ms: Option<i64>,
    status: Option<u16>,
    bytes: usize,
    body: Value,
}

fn clock(req: i64, resp: i64, date: i64) -> (i64, i64) {
    let half = (resp - req) / 2;
    (date + 500 - (req + half), (resp - req - half) + 500)
}

fn backoff(status: Option<u16>, previous: Duration, interval: Duration) -> Duration {
    match status {
        None | Some(429 | 500..=599) => previous.max(interval).saturating_mul(2).min(Duration::from_secs(300)),
        _ => Duration::ZERO,
    }
}

async fn live(client: &Client, feed: &str) -> Sample {
    let req = SystemClock.now_ms();
    let mut status = None;
    let mut date = None;
    let mut raw = bytes::Bytes::new();
    // Never propagate a reqwest error (it can carry the complete request URL).
    if let Ok(response) = client.get(format!("{API}/odpt:{feed}")).query(&[("odpt:operator", TOEI)]).send().await {
        status = Some(response.status().as_u16());
        date = response
            .headers()
            .get(reqwest::header::DATE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| httpdate::parse_http_date(v).ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64);
        match response.bytes().await {
            Ok(data) => raw = data,
            Err(_) => status = None,
        }
    }
    let resp = SystemClock.now_ms();
    let bytes = raw.len();
    let body = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    let (clock_offset_ms, clock_uncertainty_ms) = date.filter(|_| resp >= req).map(|d| clock(req, resp, d)).unzip();
    Sample { feed: feed.into(), req_unix_ms: req, resp_unix_ms: resp, server_date_unix_ms: date, clock_offset_ms, clock_uncertainty_ms, status, bytes, body }
}

async fn download(client: &Client, url: Url, name: &str) -> Result<Option<bytes::Bytes>> {
    let mut delay = Duration::ZERO;
    loop {
        let response = client.get(url.clone()).send().await;
        let status = response.as_ref().ok().map(|r| r.status().as_u16());
        delay = backoff(status, delay, Duration::from_secs(20));
        if delay.is_zero() {
            let response = response.map_err(|_| "static request failed")?;
            if response.status().is_redirection() {
                return Ok(None); // never follow a signed storage URL
            }
            if !response.status().is_success() {
                return Err(format!("{name}: HTTP {}", response.status().as_u16()).into());
            }
            return Ok(Some(response.bytes().await.map_err(|_| "static download interrupted")?));
        }
        eprintln!("{name}: HTTP {status:?} (None = network error); retry in {}s", delay.as_secs());
        sleep(delay).await;
    }
}

async fn snapshot(client: &Client, feed: &str, lines: &[Value]) -> Result<Vec<Value>> {
    let dump = Url::parse(&format!("{API}/odpt:{feed}.json"))?;
    if let Some(raw) = download(client, dump, feed).await? {
        let mut rows: Vec<Value> = serde_json::from_slice(&raw)?;
        rows.retain(|r| r["odpt:operator"] == TOEI);
        return Ok(rows);
    }
    // Dumps currently redirect to signed blob URLs. The public query alternative
    // caps results at 1,000: even one railway can exceed that for TrainTimetable.
    let base = format!("{API}/odpt:{feed}");
    let mut queries = vec![];
    if feed == "TrainTimetable" {
        for line in lines {
            for field in ["odpt:ascendingRailDirection", "odpt:descendingRailDirection"] {
                let railway = line["owl:sameAs"].as_str().ok_or("missing railway ID")?;
                let direction = line[field].as_str().ok_or("missing direction")?;
                queries.push(Url::parse_with_params(&base, [("odpt:railway", railway), ("odpt:railDirection", direction)])?);
            }
        }
    } else {
        queries.push(Url::parse_with_params(&base, [("odpt:operator", TOEI)])?);
    }
    let mut rows = Vec::new();
    for url in queries {
        let raw = download(client, url, feed).await?.ok_or("unexpected public query redirect")?;
        let page: Vec<Value> = serde_json::from_slice(&raw)?;
        if page.len() >= 1000 || page.iter().any(|r| r["odpt:operator"] != TOEI) {
            return Err(format!("{feed}: truncated or unfiltered public query").into());
        }
        rows.extend(page);
    }
    Ok(rows)
}

async fn record(opts: &Options) -> Result<()> {
    let client = Client::builder().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(60)).build().map_err(|_| "HTTP setup failed")?;
    let mut lines = vec![];
    for feed in ["Railway", "Station", "TrainTimetable"] {
        let name = format!("odpt:{feed}.json");
        let rows = snapshot(&client, feed, &lines).await?;
        if rows.is_empty() {
            return Err(format!("{feed}: no Toei rows").into());
        }
        eprintln!("{feed}: {} rows", rows.len());
        File::create_new(opts.dir.join(name))?.write_all(&serde_json::to_vec(&rows)?)?;
        if feed == "Railway" {
            lines = rows;
        }
    }
    if let Some(url) = &opts.gtfs {
        let zip = opts.dir.join("toei.zip");
        let archive = download(&client, url.clone(), "GTFS").await?.ok_or("GTFS redirect refused: use a direct public archive without credentials")?;
        File::create_new(&zip)?.write_all(&archive)?;
        // Pipe only the two named entries; never extract arbitrary archive paths.
        for name in ["calendar.txt", "calendar_dates.txt"] {
            let output = Command::new("unzip").arg("-p").arg(&zip).arg(name).output()?;
            if !output.status.success() {
                return Err(format!("GTFS: could not read {name}").into());
            }
            File::create_new(opts.dir.join(name))?.write_all(&output.stdout)?;
        }
    }
    let mut day = String::new();
    let mut file = None;
    let mut delay = Duration::ZERO;
    for round in 1..=opts.samples.unwrap_or(u64::MAX) {
        let start = Instant::now();
        let mut retry = Duration::ZERO;
        for feed in ["Train", "TrainInformation"] {
            let sample = live(&client, feed).await;
            let today = rfc3339(sample.resp_unix_ms + JST)[..10].to_owned();
            if day != today {
                day = today;
                file = Some(File::create_new(opts.dir.join(format!("live-{day}.ndjson")))?);
            }
            let mut line = serde_json::to_vec(&sample)?;
            line.push(b'\n');
            file.as_mut().unwrap().write_all(&line)?;
            retry = backoff(sample.status, delay, opts.interval);
            if sample.status != Some(200) || !sample.body.is_array() {
                eprintln!("{feed}: HTTP {:?}, {} bytes (None = network error)", sample.status, sample.bytes);
            }
            if !retry.is_zero() {
                break; // throttle the entire operator, not just this endpoint
            }
        }
        if Some(round) == opts.samples {
            break;
        }
        delay = retry;
        if delay.is_zero() {
            let jitter = getrandom::u32().map_err(|_| "jitter unavailable")? % 101;
            sleep(opts.interval.mul_f64((950 + jitter) as f64 / 1000.0).saturating_sub(start.elapsed())).await;
        } else {
            sleep(delay).await;
        }
    }
    Ok(())
}
