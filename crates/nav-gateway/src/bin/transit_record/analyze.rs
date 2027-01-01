//! Streaming analysis: retain histograms and one state per dated service, not a week of raw JSON.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{BufRead, BufReader};

use knz_core::time::parse_rfc3339;
use serde_json::json;

use super::*;

#[derive(Default)]
struct Histogram(BTreeMap<i64, u64>);

impl Histogram {
    fn add(&mut self, value: i64) {
        *self.0.entry(value).or_default() += 1;
    }

    fn stats(&self, scale: f64) -> Value {
        let n: u64 = self.0.values().sum();
        let percentile = |p: u64| {
            let mut count = 0;
            self.0.iter().find_map(|(&v, &freq)| {
                count += freq;
                (count * 100 >= n * p).then_some(v as f64 / scale)
            })
        };
        json!({"n":n, "min":percentile(0), "p50":percentile(50), "p90":percentile(90), "p95":percentile(95), "p99":percentile(99), "max":percentile(100)})
    }

    fn ages(&self) -> Value {
        let mut out = self.stats(1000.0);
        for limit in [60, 150] {
            let count: u64 = self.0.range((limit * 1000 + 1)..).map(|(_, n)| n).sum();
            out[format!("over_{limit}s")] = json!(count);
        }
        out
    }
}

fn rate(count: u64, total: u64) -> Value {
    json!({"count":count, "total":total, "fraction":(total > 0).then(|| count as f64 / total as f64)})
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    railway: String,
    number: String,
    direction: String,
}

impl Key {
    fn read(row: &Value) -> Option<Self> {
        Some(Self {
            railway: row["odpt:railway"].as_str()?.into(),
            number: row["odpt:trainNumber"].as_str()?.into(),
            direction: row["odpt:railDirection"].as_str()?.into(),
        })
    }
}

struct Trip {
    calendar: String,
    stops: Vec<Value>,
}

// Toei's two small GTFS calendar tables have simple, comma-free fields. Read
// by header, not column order; reject other layouts rather than guessing dates.
type Row = HashMap<String, String>;
fn gtfs(path: &Path) -> Result<Vec<Row>> {
    let text = fs::read_to_string(path)?;
    let mut lines = text.trim_start_matches('\u{feff}').lines().filter(|s| !s.trim().is_empty());
    let fields = |s: &str| s.split(',').map(|v| v.trim().trim_matches('"').to_owned()).collect::<Vec<_>>();
    let header = fields(lines.next().ok_or("empty GTFS calendar")?);
    lines
        .map(|s| {
            let values = fields(s);
            if values.len() != header.len() {
                return Err("invalid GTFS calendar columns".into());
            }
            Ok(header.iter().cloned().zip(values).collect())
        })
        .collect()
}

struct Calendar {
    regular: Vec<Row>,
    exceptions: Vec<Row>,
}

impl Calendar {
    fn load(dir: &Path) -> Result<Option<Self>> {
        let regular = dir.join("calendar.txt");
        let exceptions = dir.join("calendar_dates.txt");
        if !regular.try_exists()? && !exceptions.try_exists()? {
            return Ok(None);
        }
        let calendar = Self { regular: gtfs(&regular)?, exceptions: gtfs(&exceptions)? };
        for (rows, fields) in [
            (&calendar.regular, "service_id monday tuesday wednesday thursday friday saturday sunday start_date end_date"),
            (&calendar.exceptions, "service_id date exception_type"),
        ] {
            if rows.iter().any(|r| fields.split_whitespace().any(|k| !r.contains_key(k))) {
                return Err("missing GTFS calendar field".into());
            }
        }
        Ok(Some(calendar))
    }

    fn active(&self, day: i64) -> BTreeSet<&'static str> {
        const DAYS: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
        let date = rfc3339(day * 86_400_000)[..10].replace('-', "");
        let weekday = DAYS[(day + 3).rem_euclid(7) as usize];
        let mut active = BTreeSet::new();
        for row in &self.regular {
            let exception = self.exceptions.iter().find(|e| e["date"] == date && e["service_id"] == row["service_id"]);
            let regular = row["start_date"] <= date && date <= row["end_date"] && row[weekday] == "1";
            if !exception.map_or(regular, |e| e["exception_type"] == "1") {
                continue;
            }
            // Map the regular weekly pattern, not today's weekday: an exception
            // can activate holiday service in the middle of the week.
            match DAYS.map(|d| row[d].as_str()) {
                ["1", "1", "1", "1", "1", "0", "0"] => active.extend(["odpt.Calendar:Weekday"]),
                ["0", "0", "0", "0", "0", "1", "0"] => active.extend(["odpt.Calendar:Saturday", "odpt.Calendar:SaturdayHoliday"]),
                ["0", "0", "0", "0", "0", "0", "1"] => active.extend(["odpt.Calendar:Holiday", "odpt.Calendar:SaturdayHoliday"]),
                ["0", "0", "0", "0", "0", "1", "1"] => active.extend(["odpt.Calendar:SaturdayHoliday"]),
                _ => (),
            }
        }
        active
    }
}

type Index = HashMap<Key, Vec<Trip>>;

fn index(rows: Vec<Value>) -> Index {
    let mut table = Index::new();
    for mut row in rows {
        if let Some(key) = Key::read(&row) {
            let calendar = row["odpt:calendar"].as_str().unwrap_or("unspecified").to_owned();
            let stops = row["odpt:trainTimetableObject"].as_array_mut().map(std::mem::take).unwrap_or_default();
            table.entry(key).or_default().push(Trip { calendar, stops });
        }
    }
    table
}

fn candidates<'a>(table: &'a Index, key: &Key) -> Vec<&'a Trip> {
    if let Some(exact) = table.get(key) {
        return exact.iter().collect();
    }
    if key.railway != "odpt.Railway:Toei.Oedo" {
        return vec![];
    }
    // Only Oedo: one feed can omit the final 1 or 2. Do not collapse two full numbers.
    let mut result = vec![];
    let mut alt = key.clone();
    if let Some(short) = key.number.strip_suffix(['1', '2']) {
        alt.number = short.to_owned();
        result.extend(table.get(&alt).into_iter().flatten());
    }
    for suffix in ['1', '2'] {
        alt.number = format!("{}{suffix}", key.number);
        result.extend(table.get(&alt).into_iter().flatten());
    }
    result
}

fn seconds(s: &Value) -> Option<i64> {
    let (h, m) = s.as_str()?.split_once(':')?;
    Some(h.parse::<i64>().ok()? * 3600 + m.parse::<i64>().ok()? * 60)
}

impl Trip {
    // Oedo can call at the same hub twice. Resolve each sighting independently,
    // using its own delay. Circular clock distance handles both 00:xx and 24:xx.
    fn call(&self, station: &str, observed_ms: i64, delay_s: i64) -> Option<usize> {
        let scheduled_ms = observed_ms + JST - delay_s * 1000;
        let mut nearest = i64::MAX;
        let mut index = None;
        for (i, stop) in self.stops.iter().enumerate() {
            if stop["odpt:arrivalStation"] != station && stop["odpt:departureStation"] != station {
                continue;
            }
            let distance = [&stop["odpt:arrivalTime"], &stop["odpt:departureTime"]]
                .into_iter()
                .filter_map(seconds)
                .map(|s| ((scheduled_ms - s * 1000 + 43_200_000).rem_euclid(86_400_000) - 43_200_000).abs())
                .min()?;
            if distance < nearest {
                nearest = distance;
                index = Some(i);
            } else if distance == nearest {
                index = None; // indistinguishable visits
            }
        }
        index
    }

    // Departure from next to arrival at a genuinely later call, never the same dwell.
    fn run(&self, next: usize, later: usize) -> Option<i64> {
        if later <= next {
            return None;
        }
        let departure = seconds(&self.stops[next]["odpt:departureTime"])?;
        let end = &self.stops[later];
        let arrival = seconds(&end["odpt:arrivalTime"]).or_else(|| seconds(&end["odpt:departureTime"]))?;
        let run = (arrival - departure).rem_euclid(86400);
        (run > 0).then_some(run)
    }
}

#[derive(Default)]
struct Service {
    last: Option<i64>,
    delayed: Option<(i64, i64, Option<usize>)>, // peak positive delay, observation time, fresh next call
    followed: bool,
    recovered: i64,
    fastest: Option<i64>, // fraction of scheduled seconds saved, in parts per million
}

#[derive(Default)]
struct Recovery {
    services: HashMap<(i64, Key), Service>,
    cadence: Histogram,
    elapsed_ratio: Histogram,
    below_85: u64,
    below_bound: u64,
    comparisons: u64,
}

impl Recovery {
    fn observe(&mut self, id: (i64, Key), row: &Value, observed: i64, fresh: bool, trip: Option<&Trip>) {
        let service = self.services.entry(id).or_default();
        if let Some(last) = service.last {
            if observed <= last {
                return; // repeated polls of one sighting are not evidence of recovery
            }
            self.cadence.add(observed - last);
        }
        service.last = Some(observed);
        let Some(delay) = row["odpt:delay"].as_i64() else { return };
        service.followed |= service.delayed.is_some();
        if delay > service.delayed.as_ref().map_or(0, |d| d.0) {
            let next = row["odpt:toStation"].as_str().or_else(|| row["odpt:fromStation"].as_str());
            let call = trip.filter(|_| fresh).and_then(|t| t.call(next?, observed, delay));
            service.delayed = Some((delay, observed, call));
            return;
        }
        let Some((initial, start, next)) = service.delayed else { return };
        let gain = initial - delay;
        service.recovered = service.recovered.max(gain);
        let Some(run) = trip.and_then(|t| {
            let later = t.call(row["odpt:fromStation"].as_str()?, observed, delay)?;
            t.run(next?, later)
        }) else {
            return;
        };
        let elapsed_ms = observed - start;
        self.comparisons += 1;
        self.below_85 += u64::from(elapsed_ms < 850 * run);
        self.below_bound += u64::from(elapsed_ms < 850 * run - 60_000);
        self.elapsed_ratio.add(elapsed_ms * 1000 / run);
        if gain > 0 {
            service.fastest = Some(service.fastest.unwrap_or(0).max(gain * 1_000_000 / run));
        }
    }

    fn summary(&self) -> Value {
        let (mut delayed, mut followed, mut recovered) = (0, 0, 0);
        let mut gain = Histogram::default();
        let mut fraction = Histogram::default();
        for s in self.services.values() {
            delayed += u64::from(s.delayed.is_some());
            followed += u64::from(s.followed);
            if s.recovered > 0 {
                recovered += 1;
                gain.add(s.recovered);
            }
            if let Some(ratio) = s.fastest {
                fraction.add(ratio);
            }
        }
        json!({
            "delayed_services":delayed, "made_up_time":rate(recovered,followed), "max_gain_s":gain.stats(1.0),
            "max_gain_over_scheduled_run":fraction.stats(1e6), "elapsed_over_scheduled_run":self.elapsed_ratio.stats(1e6),
            "below_0.85_run":rate(self.below_85,self.comparisons), "below_0.85_run_minus_60s":rate(self.below_bound,self.comparisons),
            "basis":"Running peak delay vs later distinct known delays per dated service. Run ratios need a fresh start and a unique trip: next departure to later from arrival (departure proxy if absent). Sightings near a stop are not measured arrivals."
        })
    }
}

#[derive(Default)]
struct Study {
    polls: BTreeMap<String, BTreeMap<u16, u64>>,
    offsets: Histogram,
    first_offset: Option<i64>,
    last_offset: Option<i64>,
    ages: Histogram,
    hourly: BTreeMap<i64, Histogram>,
    validity: Histogram,
    delays: Histogram,
    recovery: Recovery,
    total: u64,
    cars: u64,
    near: u64,
    matched: u64,
    ambiguous: u64,
    daily: BTreeMap<String, (u64, u64)>,
    calendar: BTreeMap<String, u64>,
    dates: Option<Calendar>,
    active: BTreeMap<i64, BTreeSet<&'static str>>,
    delayed: (u64, u64),
    by_line: BTreeMap<String, (u64, u64)>,
}

impl Study {
    fn sample(&mut self, sample: Sample, table: &Index) {
        *self.polls.entry(sample.feed.clone()).or_default().entry(sample.status.unwrap_or(0)).or_default() += 1;
        if let Some(offset) = sample.clock_offset_ms {
            self.offsets.add(offset);
            self.first_offset.get_or_insert(offset);
            self.last_offset = Some(offset);
        }
        if sample.feed != "Train" || sample.status != Some(200) {
            return;
        }
        let now = sample.clock_offset_ms.map(|offset| sample.resp_unix_ms + offset);
        for row in sample.body.as_array().into_iter().flatten() {
            self.total += 1;
            self.cars += u64::from(!row["odpt:carComposition"].is_null());
            self.near += u64::from(row.get("odpt:toStation").is_some_and(Value::is_null));
            if let Some(delay) = row["odpt:delay"].as_i64() {
                self.delays.add(delay);
            }
            let observed = row["dc:date"].as_str().and_then(parse_rfc3339);
            let valid = row["dct:valid"].as_str().and_then(parse_rfc3339);
            if let (Some(obs), Some(end)) = (observed, valid) {
                self.validity.add(end - obs);
            }
            let age = now.zip(observed).map(|(t, o)| t - o);
            if let (Some(age), Some(t)) = (age, now) {
                self.ages.add(age);
                self.hourly.entry((t + JST).div_euclid(3_600_000).rem_euclid(24)).or_default().add(age);
            }
            // Toei overnight trips belong to the previous service day until 03:00 JST.
            let day = (observed.or(now).unwrap_or(sample.resp_unix_ms) + JST - 3 * 3_600_000).div_euclid(86_400_000);
            let counts = self.daily.entry(rfc3339(day * 86_400_000)[..10].into()).or_default();
            counts.1 += 1;
            let Some(key) = Key::read(row) else { continue };
            let mut trips = candidates(table, &key);
            let mut by_calendar = HashMap::new();
            for trip in &trips {
                *by_calendar.entry(&trip.calendar).or_insert(0) += 1;
            }
            for (name, n) in by_calendar {
                *self.calendar.entry(name.clone()).or_default() += u64::from(n == 1);
            }
            if let Some(dates) = &self.dates {
                let active = self.active.entry(day).or_insert_with(|| dates.active(day));
                trips.retain(|trip| active.contains(trip.calendar.as_str()));
            }
            let line = self.by_line.entry(key.railway.clone()).or_default();
            line.0 += u64::from(trips.len() == 1);
            line.1 += 1;
            if row["odpt:delay"].as_i64().is_some_and(|s| s > 0) {
                self.delayed.0 += u64::from(trips.len() == 1);
                self.delayed.1 += 1;
            }
            let unique = match trips.as_slice() {
                [only] => {
                    self.matched += 1;
                    counts.0 += 1;
                    Some(*only)
                }
                [] => None,
                _ => {
                    self.ambiguous += 1;
                    None
                }
            };
            if let Some(obs) = observed {
                let fresh = age.is_some_and(|ms| (-30_000..=90_000).contains(&ms)) && valid.is_none_or(|end| now <= Some(end));
                self.recovery.observe((day, key), row, obs, fresh, unique);
            }
        }
    }

    fn summary(self) -> Value {
        let hourly: BTreeMap<_, _> = self.hourly.iter().map(|(hour, h)| (*hour, h.ages())).collect();
        let daily: BTreeMap<_, _> = self.daily.iter().map(|(day, &(n, total))| (day, rate(n, total))).collect();
        let calendar: BTreeMap<_, _> = self.calendar.iter().map(|(name, &n)| (name, rate(n, self.total))).collect();
        let lines: BTreeMap<_, _> = self.by_line.iter().map(|(name, &(n, total))| (name, rate(n, total))).collect();
        let active: BTreeMap<_, _> = self.active.iter().map(|(day, names)| (rfc3339(day * 86_400_000)[..10].to_owned(), names)).collect();
        let basis = if self.dates.is_some() {
            "GTFS service dates, 03:00 JST rollover"
        } else {
            "All calendars; not proof of active service. Multiple candidates treated as unmatched."
        };
        let drift = self.last_offset.zip(self.first_offset).map(|(end, start)| end - start);
        json!({
            "polls_by_http_status":self.polls, "train_observations":self.total,
            "recovery":self.recovery.summary(), "distinct_sighting_gap_s":self.recovery.cadence.stats(1000.0),
            "age_s":self.ages.ages(), "age_s_by_hour_jst":hourly, "validity_s":self.validity.stats(1000.0),
            "car_composition_present":rate(self.cars,self.total), "to_station_null":rate(self.near,self.total),
            "match": {"unique":rate(self.matched,self.total), "ambiguous":self.ambiguous, "by_service_day":daily,
                "at_least_one_candidate":rate(self.matched+self.ambiguous,self.total),
                "by_railway":lines, "when_delayed":rate(self.delayed.0,self.delayed.1), "active_calendars":active,
                "unique_within_each_calendar":calendar, "basis":basis},
            "delay_s_histogram":self.delays.0, "clock_offset_ms":self.offsets.stats(1.0), "clock_drift_last_minus_first_ms":drift
        })
    }
}

pub(super) fn report(dir: &Path) -> Result<Value> {
    let rows = serde_json::from_slice(&fs::read(dir.join("odpt:TrainTimetable.json"))?)?;
    let table = index(rows);
    let mut files = Vec::new();
    for entry in dir.read_dir()? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("live-") && name.ends_with(".ndjson") {
            files.push(entry.path());
        }
    }
    if files.is_empty() {
        return Err("no live recordings".into());
    }
    files.sort();
    let mut study = Study { dates: Calendar::load(dir)?, ..Default::default() };
    for file in files {
        for line in BufReader::new(File::open(file)?).lines() {
            study.sample(serde_json::from_str(&line?)?, &table);
        }
    }
    Ok(study.summary())
}
