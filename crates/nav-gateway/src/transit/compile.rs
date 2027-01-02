//! Pure compilation. The caller can replace a snapshot only after receiving an entire checked result.
use std::collections::{BTreeMap, BTreeSet};

use knz_core::time::parse_rfc3339;
use knz_transit::doc::{LiveSchema, Name, NetworkSchema};
use knz_transit::ids::{ServiceDate, StationRef};
use knz_transit::live::{LiveTrain, FUTURE_SKEW_MS};
use knz_transit::network::{Geometry, GeometryKind, NetworkDoc, Service, Stop};
use knz_transit::{DataMode, LiveDoc, Network, UnixMs};
use serde::Serialize;

use super::odpt::{timetable_number, Timetable, Train};
use super::source::{LiveBundle, StaticBundle};
use crate::{clock::rfc3339, signing::canonical_json};

const JST: i64 = 9 * 3_600_000;
const DAY: i64 = 86_400_000;
pub const NETWORK_TARGET_BYTES: usize = 150_000;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum CompileError {
    #[error("invalid GTFS service calendar")]
    Calendar,
    #[error("invalid timetable or station reference")]
    Timetable,
    #[error("compiled transit document did not pass validation")]
    InvalidDocument,
    #[error("live feed and network sources differ")]
    WrongFeed,
    #[error("refused live document: dropped {dropped} of {total} trains")]
    TooManyDropped { dropped: usize, total: usize },
}
use CompileError::{Calendar, InvalidDocument, Timetable as BadTrip};

#[derive(Debug)]
pub struct CompiledNetwork {
    pub network: Network,
    /// Canonical document, DEFLATE level 6 plus the 18-byte gzip header/trailer.
    pub compressed_bytes: usize,
}

#[derive(Debug)]
pub struct CompiledLive {
    pub doc: LiveDoc,
    pub dropped: usize,
}

fn canonical(doc: &impl Serialize) -> Result<Vec<u8>, CompileError> {
    canonical_json(&serde_json::to_value(doc).map_err(|_| InvalidDocument)?).map_err(|_| InvalidDocument)
}

pub(super) fn jst_date(ms: UnixMs) -> Option<ServiceDate> {
    let text = rfc3339(ms.checked_add(JST)?);
    ServiceDate::try_from(text.split_once('T')?.0.to_owned()).ok()
}

/// Three adjacent JST service days. Midnight is the origin for stop seconds, not the rollover.
pub fn compile_static(bundle: &StaticBundle, now: UnixMs) -> Result<Vec<CompiledNetwork>, CompileError> {
    jst_date(now).ok_or(Calendar)?;
    let rollover = i64::from(bundle.rollover_s) * 1000;
    let today = (now + JST - rollover).div_euclid(DAY) * DAY - JST;
    let days = [today - DAY, today, today + DAY].into_iter().map(|start| active_calendars(bundle, start)).collect::<Result<Vec<_>, _>>()?;
    let station_names = bundle.stations.values().flatten().map(|s| (&s.id, &s.name)).collect();
    let mut docs = Vec::new();
    for (railway, stations) in &bundle.stations {
        let indexes: BTreeMap<_, _> =
            stations.iter().enumerate().map(|(i, s)| Ok((&s.id, u16::try_from(i).map_err(|_| BadTrip)?))).collect::<Result<_, CompileError>>()?;
        let mut services = Vec::new();
        for trip in bundle.trips.iter().filter(|t| &t.line == railway) {
            services.push((&trip.calendar, service(trip, &station_names, &indexes, bundle.rollover_s as i32)?));
        }
        for (start, date, calendars) in &days {
            let doc = NetworkDoc {
                schema: NetworkSchema::V1,
                railway: railway.clone(),
                service_date: *date,
                service_day_start_unix_ms: *start,
                valid_until_unix_ms: start + DAY + rollover,
                source: bundle.source.clone(),
                geometry: Geometry { kind: GeometryKind::StationToStation, polyline_e7: None },
                stations: stations.clone(),
                services: services.iter().filter(|(calendar, _)| calendars.contains(*calendar)).map(|(_, s)| s.clone()).collect(),
            };
            let bytes = canonical(&doc)?;
            let network = Network::parse(&bytes, DataMode::Production).map_err(|_| InvalidDocument)?;
            let compressed_bytes = miniz_oxide::deflate::compress_to_vec(&bytes, 6).len() + 18;
            docs.push(CompiledNetwork { network, compressed_bytes });
        }
    }
    Ok(docs)
}

fn service(t: &Timetable, station_names: &BTreeMap<&StationRef, &Name>, indexes: &BTreeMap<&StationRef, u16>, rollover: i32) -> Result<Service, CompileError> {
    let mut stops = Vec::new();
    let mut previous = rollover;
    for s in &t.stops {
        if matches!((&s.arrival,&s.departure),(Some(a),Some(d)) if a != d) {
            return Err(BadTrip);
        }
        let id = s.arrival.as_ref().or(s.departure.as_ref()).ok_or(BadTrip)?;
        let station = *indexes.get(id).ok_or(BadTrip)?;
        let mut next = |time: &str| {
            let (hour, minute) = time.split_once(':').ok_or(BadTrip)?;
            if hour.len() != 2 || minute.len() != 2 || !hour.bytes().chain(minute.bytes()).all(|b| b.is_ascii_digit()) {
                return Err(BadTrip);
            }
            let h = hour.parse::<i32>().map_err(|_| BadTrip)?;
            let m = minute.parse::<i32>().map_err(|_| BadTrip)?;
            if m >= 60 {
                return Err(BadTrip);
            }
            let mut seconds = h * 3600 + m * 60;
            if seconds < previous && seconds < 86_400 {
                seconds += 86_400;
            }
            // A backward daytime jump isn't another midnight. A train may cross midnight only once.
            if seconds < previous || seconds >= 86_400 + rollover {
                return Err(BadTrip);
            }
            previous = seconds;
            Ok(seconds)
        };
        stops.push(Stop {
            station,
            arrival_s: s.arrival_time.as_deref().map(&mut next).transpose()?,
            departure_s: s.departure_time.as_deref().map(next).transpose()?,
        });
    }
    // The end of this operator's timetable may be a handoff, not the destination on the train.
    let destination = match t.destination.first() {
        Some(id) => station_names.get(id).copied().cloned().unwrap_or_else(|| through_destination(id.as_str())),
        None => bilingual(UNKNOWN),
    };
    Ok(Service {
        train_number: t.number.clone(),
        direction: t.direction.clone(),
        train_type: train_type(&t.train_type),
        destination,
        cars: t.cars,
        reverses_after: Vec::new(),
        stops,
    })
}

const UNKNOWN: (&str, &str) = ("不明", "Unknown");

fn bilingual((ja, en): (&str, &str)) -> Name {
    Name { ja: ja.into(), en: Some(en.into()) }
}

// Local is also the label recognised by knz-ffi's local/express renderer.
fn train_type(id: &str) -> Name {
    bilingual(match id.rsplit(['.', ':']).next().unwrap_or_default() {
        "Local" => ("各停", "Local"),
        "Express" => ("急行", "Express"),
        "Rapid" => ("快速", "Rapid"),
        "LimitedExpress" => ("特急", "Limited Express"),
        "AccessExpress" => ("アクセス特急", "Access Express"),
        "AirportLimitedExpress" | "AirportKaitoku" => ("エアポート快特", "Airport Limited Express"),
        "AirportRapidLimitedExpress" => ("エアポート快特", "Airport Rapid Limited Express"),
        "CommuterLimitedExpress" => ("通勤特急", "Commuter Limited Express"),
        "SemiExpress" => ("準急", "Semi-Express"),
        "RapidLimitedExpress" | "Kaitoku" => ("快特", "Rapid Limited Express"),
        "RapidExpress" => ("快速急行", "Rapid Express"),
        "AirportExpress" => ("エアポート急行", "Airport Express"),
        "CommuterExpress" => ("通勤急行", "Commuter Express"),
        "CommuterRapid" => ("通勤快速", "Commuter Rapid"),
        "SectionExpress" => ("区間急行", "Section Express"),
        "SpecialExpress" => ("特急", "Special Express"),
        _ => UNKNOWN,
    })
}

// Bilingual terminal labels only, not inferred stops. Scope aliases to their operator:
// several railways can name a junction but an unrelated station can share the suffix.
fn through_destination(id: &str) -> Name {
    let Some((operator, route)) = id.strip_prefix("odpt.Station:").and_then(|s| s.split_once('.')) else {
        return bilingual(UNKNOWN);
    };
    let terminal = route.rsplit('.').next().unwrap_or_default();
    bilingual(match (operator, terminal) {
        ("Keikyu", "HanedaAirportTerminal1and2" | "HanedaAirportTerminal1And2" | "HanedaAirportDomesticTerminal") => {
            ("羽田空港第1・第2ターミナル", "Haneda Airport Terminal 1 & 2")
        }
        ("Keikyu", "Misakiguchi") => ("三崎口", "Misakiguchi"),
        ("Keikyu", "KeikyuKurihama") => ("京急久里浜", "Keikyu Kurihama"),
        ("Keikyu", "Uraga") => ("浦賀", "Uraga"),
        ("Keikyu", "KanazawaBunko" | "Kanazawabunko") => ("金沢文庫", "Kanazawa-bunko"),
        ("Keikyu", "KanazawaHakkei" | "Kanazawahakkei") => ("金沢八景", "Kanazawa-hakkei"),
        ("Keikyu", "ShinZushi" | "Shinzushi" | "ZushiHayama") => ("逗子・葉山", "Zushi-Hayama"),
        ("Keikyu", "KeikyuKawasaki") => ("京急川崎", "Keikyu Kawasaki"),
        ("Keikyu", "Shinagawa") => ("品川", "Shinagawa"),
        ("Keisei", "NaritaAirport" | "NaritaAirportTerminal1") => ("成田空港", "Narita Airport Terminal 1"),
        ("Keisei" | "Hokuso", "InbaNihonIdai" | "ImbaNihonIdai") => ("印旛日本医大", "Imba-Nihon-Idai"),
        ("Hokuso", "InzaiMakinohara") => ("印西牧の原", "Inzai-Makinohara"),
        ("Keisei" | "Hokuso", "KeiseiTakasago") => ("京成高砂", "Keisei Takasago"),
        ("Keisei", "KeiseiSakura") => ("京成佐倉", "Keisei Sakura"),
        ("Keisei", "KeiseiNarita") => ("京成成田", "Keisei Narita"),
        ("Keisei", "KeiseiTsudanuma") => ("京成津田沼", "Keisei Tsudanuma"),
        ("Keisei", "KeiseiUsui") => ("京成臼井", "Keisei Usui"),
        ("Keisei", "Aoto") => ("青砥", "Aoto"),
        ("Keisei", "Sogosando") => ("宗吾参道", "Sogosando"),
        ("Shibayama" | "ShibayamaRailway", "ShibayamaChiyoda") => ("芝山千代田", "Shibayama-Chiyoda"),
        ("Keio", "Hashimoto") => ("橋本", "Hashimoto"),
        ("Keio", "Takaosanguchi" | "TakaoSanguchi") => ("高尾山口", "Takaosanguchi"),
        ("Keio", "KeioHachioji") => ("京王八王子", "Keio-Hachioji"),
        ("Keio", "Sakurajosui" | "SakuraJosui") => ("桜上水", "Sakurajosui"),
        ("Keio", "Sasazuka") => ("笹塚", "Sasazuka"),
        ("Keio", "Chofu") => ("調布", "Chofu"),
        ("Keio", "Wakabadai") => ("若葉台", "Wakabadai"),
        ("Keio", "KeioTamaCenter") => ("京王多摩センター", "Keio Tama Center"),
        ("Keio", "Takahatafudo") => ("高幡不動", "Takahatafudo"),
        ("Tokyu", "Hiyoshi") => ("日吉", "Hiyoshi"),
        ("Tokyu", "MusashiKosugi") => ("武蔵小杉", "Musashi-Kosugi"),
        ("Tokyu", "Okusawa") => ("奥沢", "Okusawa"),
        ("Tokyu" | "Sotetsu", "ShinYokohama") => ("新横浜", "Shin-Yokohama"),
        ("Sotetsu", "Ebina") => ("海老名", "Ebina"),
        ("Sotetsu", "Shonandai") => ("湘南台", "Shonandai"),
        ("Sotetsu", "Yamato") => ("大和", "Yamato"),
        ("SaitamaRailway" | "SR", "UrawaMisono") => ("浦和美園", "Urawa-Misono"),
        ("SaitamaRailway" | "SR", "Hatogaya") => ("鳩ヶ谷", "Hatogaya"),
        ("SaitamaRailway" | "SR" | "TokyoMetro", "AkabaneIwabuchi") => ("赤羽岩淵", "Akabane-Iwabuchi"),
        ("Toei", "NishiTakashimadaira") => ("西高島平", "Nishi-Takashimadaira"),
        _ => UNKNOWN,
    })
}

// GTFS calendar fields are single-line identifiers, dates and flags. Accept quoted identifiers,
// including embedded commas and doubled quotes, without imposing a particular column order.
fn fields(mut line: &str) -> Result<Vec<String>, CompileError> {
    let mut result = Vec::new();
    loop {
        if let Some(rest) = line.strip_prefix('"') {
            line = rest;
            let mut value = String::new();
            loop {
                let (part, tail) = line.split_once('"').ok_or(Calendar)?;
                value.push_str(part);
                if let Some(escaped) = tail.strip_prefix('"') {
                    value.push('"');
                    line = escaped;
                } else {
                    line = tail;
                    break;
                }
            }
            result.push(value);
        } else {
            let end = line.find(',').unwrap_or(line.len());
            result.push(line[..end].to_owned());
            line = &line[end..];
        }
        if line.is_empty() {
            return Ok(result);
        }
        line = line.strip_prefix(',').ok_or(Calendar)?;
    }
}

fn rows<const N: usize>(text: &str, names: [&str; N]) -> Result<Vec<[String; N]>, CompileError> {
    let mut lines = text.trim_start_matches('\u{feff}').lines().filter(|s| !s.is_empty());
    let header = fields(lines.next().ok_or(Calendar)?)?;
    let mut indexes = [0; N];
    for (index, name) in indexes.iter_mut().zip(names) {
        *index = header.iter().position(|s| s == name).ok_or(Calendar)?;
    }
    lines
        .map(|line| {
            let row = fields(line)?;
            if row.len() != header.len() {
                return Err(Calendar);
            }
            Ok(indexes.map(|i| row[i].clone()))
        })
        .collect()
}

fn gtfs_date(s: &str) -> Result<ServiceDate, CompileError> {
    if s.len() != 8 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Calendar);
    }
    ServiceDate::try_from(format!("{}-{}-{}", &s[..4], &s[4..6], &s[6..])).map_err(|_| Calendar)
}

fn active_calendars(b: &StaticBundle, start: UnixMs) -> Result<(UnixMs, ServiceDate, BTreeSet<String>), CompileError> {
    const DAYS: [&str; 7] = ["thursday", "friday", "saturday", "sunday", "monday", "tuesday", "wednesday"];
    let weekday = DAYS[((start + JST).div_euclid(DAY)).rem_euclid(7) as usize];
    let date = jst_date(start).ok_or(Calendar)?;
    let mut active = BTreeSet::new();
    for [id, first, last, runs] in rows(&b.calendar, ["service_id", "start_date", "end_date", weekday])? {
        if !matches!(runs.as_str(), "0" | "1") {
            return Err(Calendar);
        }
        if (gtfs_date(&first)?..=gtfs_date(&last)?).contains(&date) && runs == "1" {
            active.insert(id);
        }
    }
    for [id, day, kind] in rows(&b.dates, ["service_id", "date", "exception_type"])? {
        if gtfs_date(&day)? != date {
            continue;
        }
        match kind.as_str() {
            "1" => {
                active.insert(id);
            }
            "2" => {
                active.remove(&id);
            }
            _ => return Err(Calendar),
        }
    }
    let calendars: BTreeSet<_> = active
        .into_iter()
        .map(|id| b.calendar_ids.get(&id).cloned().unwrap_or_else(|| if id.starts_with("odpt.Calendar:") { id } else { format!("odpt.Calendar:{id}") }))
        .collect();
    // A service_id mapping mistake must not replace a whole operator's timetable with empty files.
    if !calendars.is_empty() && !b.trips.iter().any(|trip| calendars.contains(&trip.calendar)) {
        return Err(Calendar);
    }
    Ok((start, date, calendars))
}

/// Compile just this railway, so another line's good rows cannot mask a bad poll.
pub fn compile_live(bundle: &LiveBundle, n: &Network, live_seq: u64, now: UnixMs) -> Result<CompiledLive, CompileError> {
    if n.doc().source.host_tier != bundle.tier.into() || n.doc().source.attribution_id != bundle.attribution_id {
        return Err(CompileError::WrongFeed);
    }
    let mut total = 0;
    let mut trains = Vec::new();
    for t in bundle.trains.iter().filter(|t| &t.line == n.railway()) {
        total += 1;
        if let Some(train) = observation(t, n, now) {
            trains.push(train);
        }
    }
    let dropped = total - trains.len();
    if dropped > total / 2 {
        return Err(CompileError::TooManyDropped { dropped, total });
    }
    let notices = bundle
        .notices
        .iter()
        .filter(|(line, _)| line.as_ref().is_none_or(|l| l == n.railway()))
        .map(|(_, notice)| {
            let mut notice = notice.clone();
            notice.train_number = notice.train_number.map(|number| timetable_number(n, &number, None));
            notice
        })
        .collect();
    let doc = LiveDoc { schema: LiveSchema::V1, railway: n.railway().clone(), live_seq, generated_at_unix_ms: now, upstream: bundle.upstream, notices, trains };
    let doc = LiveDoc::parse(&canonical(&doc)?).map_err(|_| InvalidDocument)?;
    Ok(CompiledLive { doc, dropped })
}

fn observation(t: &Train, n: &Network, now: UnixMs) -> Option<LiveTrain> {
    let from = n.station_index(t.from.as_ref()?)?;
    let to = match &t.to {
        Some(id) => Some(n.station_index(id)?),
        None => None,
    };
    let observed_at_unix_ms = parse_rfc3339(&t.observed)?;
    let valid_until_unix_ms = parse_rfc3339(&t.valid)?;
    if Some(from) == to || observed_at_unix_ms > now.saturating_add(FUTURE_SKEW_MS) || valid_until_unix_ms < observed_at_unix_ms || t.cars == Some(0) {
        return None;
    }
    Some(LiveTrain {
        train_number: timetable_number(n, &t.number, Some(&t.direction)),
        direction: t.direction.clone(),
        from,
        to,
        delay_s: t.delay,
        cars: t.cars,
        observed_at_unix_ms,
        valid_until_unix_ms,
    })
}
