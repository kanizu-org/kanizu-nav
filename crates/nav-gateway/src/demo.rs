//! Synthetic stations for demo mode and the integration suites.
//!
//! Everything here is invented: the stations, their shops, their lines and
//! their coordinates (the `knz-core` testkit anchor). Each station is a
//! testkit `.knznav` package plus the matching [`MockStation`] feed, drawn
//! through a known "floor-plan error" so the Helmert solve has something
//! true to recover.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::SocketAddr;

use bytes::Bytes;
use knz_core::geo::Anchor;
use knz_core::testkit::{demo_station, random_station, DemoOptions, Fixture, Rng};
use serde_json::{json, Value};

use crate::config::{Secret, V0200Config};
use crate::gateway::{Gateway, GatewayError, NewOverride};
use crate::geo::EnuFrame;
use crate::helmert::HelmertParams;
use crate::model::{ControlPoint, L10n, OutageStatus, OverrideKind};
use crate::upstream::mock::{MockEntity, MockOperation, MockStation};
use crate::upstream::v0200::V0200Provider;

pub const SAKURAMACHI_CENTRAL: &str = "sakuramachi-central";
pub const AOBA_NORTH: &str = "aoba-north";

/// Caller id the in-process mock upstream expects. It authorises nothing.
pub const MOCK_API_USER_ID: &str = "MOCK-CALLER-0001";
/// Operator and token the server accepts in demo mode when none are configured.
pub const DEMO_OPERATOR: &str = "demo-operator";
pub const DEMO_ADMIN_TOKEN: &str = "stanavi-demo-ops-token";

pub struct DemoStation {
    pub id: &'static str,
    pub name: L10n,
    /// The `.knznav` archive.
    pub package: Vec<u8>,
    pub floor_map: BTreeMap<String, String>,
    pub fare_zone_map: BTreeMap<String, String>,
    pub control_points: Vec<ControlPoint>,
    pub upstream: MockStation,
    /// The error in the upstream's drawing: `canonical = drawing(upstream)`,
    /// both in package ENU metres. The solve should land close to it.
    pub drawing: HelmertParams,
}

/// Draws canonical positions the way the upstream's floor plan has them.
struct Draftsman {
    frame: EnuFrame,
    undo: HelmertParams,
    rng: Rng,
}

impl Draftsman {
    /// `enu`, off by up to `noise_m` per axis, in the upstream's `EPSG:3857`.
    fn mercator(&mut self, enu: [f64; 2], noise_m: f64) -> (f64, f64) {
        let mut jitter = || (self.rng.unit() * 2.0 - 1.0) * noise_m;
        let noisy = [enu[0] + jitter(), enu[1] + jitter()];
        self.frame.enu_to_mercator(self.undo.apply(noisy))
    }

    /// A centimetre-resolution `point`, as decimal strings.
    fn precise(&mut self, enu: [f64; 2]) -> Value {
        let (x, y) = self.mercator(enu, 0.05);
        json!([format!("{x:.2}"), format!("{y:.2}")])
    }

    /// A legacy record: whole metres, as JSON integers.
    fn coarse(&mut self, enu: [f64; 2]) -> Value {
        let (x, y) = self.mercator(enu, 0.0);
        json!([x.round() as i64, y.round() as i64])
    }
}

fn l10n(ja: &str, en: &str) -> L10n {
    L10n::new(ja, en)
}

/// The fixture's POI array, whichever of the two layouts it uses.
fn pois_mut(fixture: &mut Fixture) -> &mut Vec<Value> {
    let pois = if fixture.pois.is_array() { &mut fixture.pois } else { &mut fixture.pois["pois"] };
    pois.as_array_mut().expect("the testkit writes a POI array")
}

/// Gives a testkit fixture a synthetic identity, and moves it `lon_shift`
/// degrees east. A shift in longitude alone is a rotation about the Earth's
/// axis, so every local distance in the package is unchanged.
fn rebrand(fixture: &mut Fixture, id: &str, name: &L10n, lon_shift: f64) {
    fixture.manifest["station_id"] = json!(id);
    fixture.manifest["name"] = json!({ "ja": name.ja, "en": name.en });
    fixture.manifest["credits"] = json!(["Synthetic station generated for the nav-gateway demo"]);
    // `get_mut`, not `[...]`: indexing a missing key mutably would create it as `null`.
    let shift = |value: Option<&mut Value>| {
        if let Some(value) = value {
            if let Some(lon) = value.as_f64() {
                *value = json!(lon + lon_shift);
            }
        }
    };
    fn items(value: Option<&mut Value>) -> impl Iterator<Item = &mut Value> {
        value.and_then(Value::as_array_mut).into_iter().flatten()
    }
    shift(fixture.manifest.pointer_mut("/anchor/lon"));
    for portal in items(fixture.manifest.get_mut("portals")) {
        shift(portal.get_mut("lon"));
        portal["target_station_id"] = json!(if id == AOBA_NORTH { SAKURAMACHI_CENTRAL } else { AOBA_NORTH });
    }
    for node in items(fixture.graph.get_mut("nodes")) {
        shift(node.get_mut("lon"));
    }
    for edge in items(fixture.graph.get_mut("edges")) {
        for via in items(edge.get_mut("via")) {
            shift(via.get_mut(0));
        }
    }
    for poi in pois_mut(fixture) {
        shift(poi.get_mut("lon"));
    }
}

fn anchor_of(fixture: &Fixture) -> Anchor {
    let anchor = &fixture.manifest["anchor"];
    let part = |key: &str| anchor[key].as_f64().expect("the testkit writes a numeric anchor");
    Anchor { lon: part("lon"), lat: part("lat"), elev_m: part("elev_m") }
}

/// `v0200` facility category of a package POI category; `None` for a shop
/// and `Some("")` for something the upstream does not list.
fn upstream_category(poi_category: &str) -> Option<&'static str> {
    Some(match poi_category {
        "elevator" | "escalator" => "mv",
        "faregate" => "gate",
        "platform" => "home",
        "coinlocker" => "locker",
        "bus" => "bus",
        "information" | "ticketing" => "info",
        "atm" => "atm",
        "firstaid" => "hospital",
        "mothersroom" => "rest",
        "room" => return None,
        other if other.starts_with("restroom") => "toilet",
        _ => "",
    })
}

const STORE_FLAGS: [&[&str]; 4] = [&["category_restaurant"], &["category_shopping"], &["category_bento", "category_souvenir"], &["category_service"]];

/// The upstream's view of every POI the package has, drawn through `draftsman`.
fn feed_from_pois(fixture: &mut Fixture, draftsman: &mut Draftsman, floor_codes: &[(&str, &str)]) -> MockStation {
    let nodes: HashSet<u64> = fixture.graph["nodes"].as_array().into_iter().flatten().filter_map(|node| node["id"].as_u64()).collect();
    let mut station = MockStation::default();
    for poi in pois_mut(fixture).iter() {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let Some(floor) = floor_codes.iter().find(|(level_id, _)| poi["level_id"] == *level_id).map(|(_, code)| *code) else {
            continue;
        };
        let category = upstream_category(poi["category"].as_str().unwrap_or_default());
        // A POI the package itself would drop has no place in the feed either.
        if category == Some("") || !poi["nearest_node_id"].as_u64().is_some_and(|node| nodes.contains(&node)) {
            continue;
        }
        let ja = text(&poi["name"]["ja"]);
        let en = Some(text(&poi["name"]["en"])).filter(|en| !en.is_empty()).unwrap_or_else(|| ja.clone());
        let enu = draftsman.frame.to_enu(poi["lon"].as_f64().unwrap_or_default(), poi["lat"].as_f64().unwrap_or_default());
        let mut entity = MockEntity { name: l10n(&ja, &en), floor: floor.to_owned(), point: draftsman.precise(enu), ..MockEntity::default() };
        match category {
            Some(category) => {
                entity.id = format!("FAC-{:04}", station.facilities.len() + 1);
                entity.category = category.to_owned();
                entity.rflag = Some(match category {
                    "home" => 1,
                    "gate" => 9,
                    _ => 0,
                });
                if category == "info" {
                    entity.hours = vec![(l10n("平日", "Weekdays"), "9:00".to_owned(), "18:00".to_owned())];
                }
                station.facilities.push(entity);
            }
            None => {
                let index = station.stores.len();
                entity.id = format!("SHP-{:04}", index + 1);
                entity.store_flags = STORE_FLAGS[index % STORE_FLAGS.len()].to_vec();
                entity.rflag = Some(0);
                entity.area = (index % 2 == 0).then(|| l10n("東口モール", "East Mall"));
                entity.hours = vec![
                    (l10n("平日", "Weekdays"), "7:00".to_owned(), "22:00".to_owned()),
                    (l10n("土日祝", "Sat, Sun & Holidays"), "8:00".to_owned(), "21:00".to_owned()),
                ];
                entity.website = Some(format!("https://shops.example.invalid/{}", entity.id.to_ascii_lowercase()));
                station.stores.push(entity);
            }
        }
    }
    station.operations = vec![
        MockOperation {
            line_code: "AB".to_owned(),
            line_name: l10n("青葉線", "Aoba Line"),
            status: l10n("平常運転", "Normal"),
            message: l10n("平常どおり運転しています", "Trains are running normally"),
            updated_at: "2030-01-01 08:55".to_owned(),
        },
        MockOperation {
            line_code: "MD".to_owned(),
            line_name: l10n("緑が丘線", "Midorigaoka Line"),
            status: l10n("遅延", "Delayed"),
            message: l10n("信号確認のため<br>10分程度の遅れが出ています", "Delays of about 10 minutes due to a signal check"),
            updated_at: "2030-01-01 08:55".to_owned(),
        },
    ];
    station
}

/// Control points at walking-graph nodes: the package's own coordinate on
/// one side, a survey of the upstream drawing (good to `noise_m`) on the other.
fn control_points(fixture: &Fixture, draftsman: &mut Draftsman, picks: &[(u64, &str)], noise_m: f64) -> Vec<ControlPoint> {
    picks
        .iter()
        .enumerate()
        .map(|(index, (node_id, label))| {
            let node = fixture.graph["nodes"].as_array().into_iter().flatten().find(|node| node["id"] == *node_id).expect("control point names a fixture node");
            let (lon, lat) = (node["lon"].as_f64().expect("lon"), node["lat"].as_f64().expect("lat"));
            let (x, y) = draftsman.mercator(draftsman.frame.to_enu(lon, lat), noise_m);
            ControlPoint {
                id: format!("cp-{:02}", index + 1),
                label: Some((*label).to_owned()),
                source_x: (x * 100.0).round() / 100.0,
                source_y: (y * 100.0).round() / 100.0,
                target_lon: lon,
                target_lat: lat,
                enabled: true,
            }
        })
        .collect()
}

fn string_map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect()
}

/// 桜町中央 / Sakuramachi Central: the three-storey testkit station, with a
/// feed that carries every awkward kind of legacy record.
fn sakuramachi_central() -> DemoStation {
    let name = l10n("桜町中央", "Sakuramachi Central");
    let mut fixture = demo_station(&DemoOptions::v1_1());
    rebrand(&mut fixture, SAKURAMACHI_CENTRAL, &name, 0.0);
    // Shops name their IMDF unit, which makes each one a snap target.
    for poi in pois_mut(&mut fixture) {
        if poi["category"] == "room" {
            poi["unit_id"] = json!(format!("unit-{}", poi["poi_id"].as_str().unwrap_or_default().trim_start_matches("poi-")));
        }
    }

    let drawing = HelmertParams { tx_m: 3.4, ty_m: -2.1, scale: 1.0008, rotation_rad: 0.6_f64.to_radians() };
    let mut draftsman = Draftsman { frame: EnuFrame::new(anchor_of(&fixture)), undo: drawing.inverse(), rng: Rng::new(41) };
    let floor_codes = [("level-1f", "F1"), ("level-1f-annex", "F1"), ("level-2f", "F2"), ("level-b1f", "B1")];
    let mut upstream = feed_from_pois(&mut fixture, &mut draftsman, &floor_codes);

    let facility = |id: &str, name: L10n, category: &str, floor: &str, point: Value, rflag: i32| MockEntity {
        id: id.to_owned(),
        name,
        category: category.to_owned(),
        floor: floor.to_owned(),
        point,
        rflag: Some(rflag),
        ..MockEntity::default()
    };
    let store = |id: &str, name: L10n, floor: &str, point: Value, rflag: i32| MockEntity {
        id: id.to_owned(),
        name,
        store_flags: vec!["category_shopping"],
        floor: floor.to_owned(),
        point,
        rflag: Some(rflag),
        ..MockEntity::default()
    };
    // Whole-metre records sitting on the elevator shaft, which exists on
    // every floor: the snap must pick the B1F stop, never the nearer 1F one.
    upstream.facilities.push(facility(
        "FAC-9001",
        l10n("コインロッカー(旧台帳)", "Coin Lockers (legacy record)"),
        "locker",
        "B1",
        draftsman.coarse([41.0, 24.0]),
        0,
    ));
    // Nothing on B1F within reach: reported, and left where the transform puts it.
    upstream.facilities.push(facility(
        "FAC-9002",
        l10n("臨時案内カウンター", "Temporary Information Counter"),
        "info",
        "B1",
        draftsman.coarse([120.0, 0.0]),
        0,
    ));
    // A floor code the station does not have.
    upstream.facilities.push(facility("FAC-9003", l10n("待合コーナー", "Waiting Corner"), "rest", "M9", draftsman.precise([10.0, 2.0]), 0));
    // Markup in a label.
    upstream.facilities.push(facility(
        "FAC-9004",
        l10n("北口<br>ベビー休憩室", "North Exit<br>Baby Care Room"),
        "rest",
        "F2",
        draftsman.precise([60.0, -5.0]),
        0,
    ));
    // Inside the second operator's paid concourse: locked to that fare zone.
    upstream.stores.push(store("SHP-9001", l10n("構内デリ", "Concourse Deli"), "F1", draftsman.coarse([61.0, 21.5]), 2));
    // Next to the annex kiosk's unit.
    upstream.stores.push(store("SHP-9002", l10n("アネックス文具店", "Annex Stationery"), "F1", draftsman.coarse([119.0, 3.0]), 0));
    let (lon, lat) = draftsman.frame.from_enu([260.0, 140.0]);
    upstream.stores.push(MockEntity { external: Some([lon, lat]), ..store("SHP-9003", l10n("駅前ギャラリー", "Ekimae Gallery"), "", Value::Null, 0) });
    upstream.stores.push(MockEntity { deleted: true, ..store("SHP-9004", l10n("閉店した店", "Closed Shop"), "F1", draftsman.precise([5.0, 3.0]), 0) });

    let picks = [
        (100, "West entrance threshold"),
        (104, "Concourse, east end"),
        (108, "South entrance"),
        (151, "Annex kiosk corner"),
        (110, "Elevator A door, 1F"),
        (241, "Platform 1 centre line"),
        (222, "East stairs, upper landing"),
    ];
    let mut points = control_points(&fixture, &mut draftsman, &picks, 0.22);
    // Kept on record but excluded: enabling it fails the gate.
    let mut outlier = control_points(&fixture, &mut draftsman, &[(220, "Pillar C-4 (mis-surveyed, excluded)")], 0.0).remove(0);
    outlier.id = "cp-08".to_owned();
    outlier.source_x += 6.4;
    outlier.source_y -= 3.1;
    outlier.enabled = false;
    points.push(outlier);

    DemoStation {
        id: SAKURAMACHI_CENTRAL,
        name,
        package: fixture.build(),
        floor_map: string_map(&[("F1", "level-1f"), ("F2", "level-2f"), ("B1", "level-b1f")]),
        fare_zone_map: string_map(&[("2", "zone-b")]),
        control_points: points,
        upstream,
        drawing,
    }
}

const AOBA_SHOPS: [(&str, &str); 5] = [
    ("あおばベーカリー", "Aoba Bakery"),
    ("北口ブックス", "North Gate Books"),
    ("ホーム珈琲", "Platform Coffee"),
    ("駅前薬局", "Station Pharmacy"),
    ("駅弁コーナー", "Bento Corner"),
];

/// 青葉北 / Aoba North: a two-storey grid station 1.6 km east, whose floor
/// codes resolve by name alone.
fn aoba_north() -> DemoStation {
    let name = l10n("青葉北", "Aoba North");
    let mut fixture = random_station(7, 2, 5, 4);
    rebrand(&mut fixture, AOBA_NORTH, &name, 0.02);
    let mut shops = 0;
    for poi in pois_mut(&mut fixture) {
        let (ja, en) = match poi["category"].as_str().unwrap_or_default() {
            "room" => {
                shops += 1;
                AOBA_SHOPS[(shops - 1) % AOBA_SHOPS.len()]
            }
            "restroom" => ("トイレ", "Restroom"),
            "coinlocker" => ("コインロッカー", "Coin Lockers"),
            "atm" => ("ATMコーナー", "ATM"),
            "ticketing" => ("きっぷうりば", "Ticket Office"),
            _ => ("案内所", "Information Desk"),
        };
        poi["name"] = json!({ "ja": ja, "en": en });
    }

    let drawing = HelmertParams { tx_m: -1.2, ty_m: 4.6, scale: 0.9991, rotation_rad: (-1.3_f64).to_radians() };
    let mut draftsman = Draftsman { frame: EnuFrame::new(anchor_of(&fixture)), undo: drawing.inverse(), rng: Rng::new(73) };
    let upstream = feed_from_pois(&mut fixture, &mut draftsman, &[("level-0", "F1"), ("level-1", "F2")]);

    // Grid corners of both storeys: `(storey * 10_000 + row * 100 + col) * 2 + 1`.
    let node = |storey: u64, col: u64, row: u64| (storey * 10_000 + row * 100 + col) * 2 + 1;
    let picks = [
        (node(0, 0, 0), "South-west corner, 1F"),
        (node(0, 4, 0), "South-east corner, 1F"),
        (node(0, 0, 3), "North-west corner, 1F"),
        (node(0, 4, 3), "North-east corner, 1F"),
        (node(1, 2, 1), "Concourse centre, 2F"),
        (node(1, 4, 3), "North-east corner, 2F"),
    ];
    let control_points = control_points(&fixture, &mut draftsman, &picks, 0.7);

    DemoStation {
        id: AOBA_NORTH,
        name,
        package: fixture.build(),
        floor_map: BTreeMap::new(),
        fare_zone_map: BTreeMap::new(),
        control_points,
        upstream,
        drawing,
    }
}

/// The demo stations. Deterministic: every call builds byte-identical packages.
pub fn stations() -> Vec<DemoStation> {
    vec![sakuramachi_central(), aoba_north()]
}

/// The feeds of `stations`, keyed the way the mock upstream serves them.
pub fn feeds(stations: &[DemoStation]) -> HashMap<String, MockStation> {
    stations.iter().map(|station| (station.id.to_owned(), station.upstream.clone())).collect()
}

/// A `v0200` provider aimed at one station of a mock upstream listening on `mock`.
pub fn provider(mock: SocketAddr, station_id: &str, api_user_id: &str) -> V0200Provider {
    V0200Provider::new(V0200Config::new(Secret::new(format!("http://{mock}/{station_id}")), Secret::new(api_user_id)))
}

/// Takes one station from nothing to published: package, maps, alignment, publish.
pub async fn roll_out(gateway: &Gateway, station: &DemoStation, actor: &str) -> Result<(), GatewayError> {
    gateway.ingest_package(station.id, Some(station.name.clone()), Bytes::from(station.package.clone()), actor).await?;
    if !station.floor_map.is_empty() || !station.fare_zone_map.is_empty() {
        gateway.set_station_maps(station.id, Some(station.floor_map.clone()), Some(station.fare_zone_map.clone()), actor).await?;
    }
    gateway.save_alignment(station.id, station.control_points.clone(), actor).await?;
    gateway.publish(station.id, actor).await?;
    Ok(())
}

/// Rolls out every station the repository does not already hold, and puts
/// one elevator out of service so the overlay has something to say.
pub async fn seed(gateway: &Gateway, stations: &[DemoStation], actor: &str) -> Result<(), GatewayError> {
    let existing: HashSet<String> = gateway.rollouts().await?.into_iter().map(|rollout| rollout.station.id).collect();
    for station in stations.iter().filter(|station| !existing.contains(station.id)) {
        roll_out(gateway, station, actor).await?;
        if station.id == SAKURAMACHI_CENTRAL {
            let outage = NewOverride {
                kind: OverrideKind::Outage { asset_id: "ev-b".to_owned(), status: OutageStatus::OutOfService },
                reason: "Door sensor fault reported by station staff".to_owned(),
                ttl_seconds: Some(6 * 3_600),
            };
            gateway.create_override(station.id, outage, actor).await?;
        }
    }
    Ok(())
}
