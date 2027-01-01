//! An invented Pacific island. Only the two Demo Line stops A and B have indoor maps.
use std::collections::BTreeMap;

use knz_core::testkit::{rfc3339, sha256_tag, Fixture, Geo, GraphAuthor, NOW_MS};
use serde_json::{json, Value};

use super::{corners, synthetic_station, StationOptions, LEVEL_B1, VENUE};
use crate::buildings::{encode_radius_m, encode_sqrt_height, pack_chunk_centroid};
use crate::math::{vec3, Mat4};
use crate::mesh::{MaterialClass, TriSoup};

const RAILWAY: &str = "odpt.Railway:Synthetic.Demo";
const A: [i32; 2] = [1_500_100_000, 300_000_000];
const B: [i32; 2] = [1_500_255_500, 300_000_000]; // 1.5 km east of A
const PLATFORM: [u32; 6] = [411, 434, 433, 432, 431, 412];

#[derive(Debug, Clone, Copy)]
pub enum TransitFixture {
    A,
    B,
}

impl TransitFixture {
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::A => "synthetic-transit-a",
            Self::B => "synthetic-transit-b",
        }
    }

    pub(super) fn name(self) -> Value {
        match self {
            Self::A => json!({"ja":"架空A", "en":"Demo A"}),
            Self::B => json!({"ja":"架空B", "en":"Demo B"}),
        }
    }

    fn center(self) -> [i32; 2] {
        match self {
            Self::A => A,
            Self::B => B,
        }
    }

    pub(super) fn geo(self) -> Geo {
        let [lon, lat] = self.center();
        Geo::at(f64::from(lon) / 1e7, f64::from(lat) / 1e7)
    }

    fn index_entry(self, fixture: &Fixture) -> Value {
        let mut exits = Vec::new();
        let mut facilities = Vec::new();
        for p in fixture.pois["pois"].as_array().unwrap() {
            if p["category"] == "exit" {
                exits.push(json!({"node_id":p["nearest_node_id"], "name":p["name"]}));
            } else {
                facilities.push(json!({"poi_id":p["poi_id"], "category":p["category"], "level_id":p["level_id"], "name":p["name"]}));
            }
        }
        let (aliases, code) = match self {
            Self::A => (["かくうえー", "kakuu a"], "X02"),
            Self::B => (["かくうびー", "kakuu b"], "X03"),
        };
        let geo = self.geo();
        let ring = corners(VENUE).map(|[x, y]| {
            let (lon, lat) = geo.lon_lat(f64::from(x), f64::from(y));
            [lon, lat].map(|v| (v * 1e7).round() as i32)
        });
        json!({
            "station_id":fixture.manifest["station_id"], "name":fixture.manifest["name"], "aliases":aliases,
            "center_e7":self.center(), "line_ids":["synthetic-demo"], "station_codes":[code],
            "footprint_e7":[ring], "shell":[{"ring":0,"bottom_mm":-6000,"top_mm":0},{"ring":0,"bottom_mm":0,"top_mm":11000}],
            "exits":exits, "facilities":facilities, "indoor":true, "car_advice":true
        })
    }

    fn calibration(self, archive: &[u8]) -> Value {
        let (face, station) = match self {
            Self::A => ("a-b1-1", "odpt.Station:Synthetic.Demo.A"),
            Self::B => ("b-b1-1", "odpt.Station:Synthetic.Demo.B"),
        };
        let access: Vec<_> = PLATFORM
            .iter()
            .enumerate()
            .map(|(i, node)| {
                let s = 25_000 + 20_000 * i;
                json!({"node_id":node,"s_mm":s,"clear_mm":[s-10_000,s+10_000]})
            })
            .collect();
        // The walkable centreline is north=-17 m. The slab edge (-24 m)
        // and the train track (-26.6 m) are not safe waiting positions.
        json!({
            "schema":"transit-calibration.v1", "station_id":self.id(),
            "package_sha256":sha256_tag(archive).strip_prefix("sha256:").unwrap(), "calibration_seq":1,
            "faces":[{
                "face_id":face, "level_id":LEVEL_B1.0, "platform_number":"1", "railway":RAILWAY,
                "station":station, "rail_directions":["odpt.RailDirection:Synthetic.Eastbound"],
                "axis_mm":[[-75000,-17000,-6000],[75000,-17000,-6000]],
                "track_mm":[[-110000,-26600,-6000],[110000,-26600,-6000]],
                "formations":[{"formation_id":"synthetic-6", "cars":6, "car_pitch_mm":20000,
                    "nose_s_mm":135000, "travel_sign":1, "numbers_front_to_back":[6,5,4,3,2,1], "wheelchair_k":[1,4],
                    "stop_evidence":"synthetic", "numbering_evidence":"synthetic"}],
                "access":access
            }]
        })
    }
}

pub(super) fn platform(g: &mut GraphAuthor, wide: &Value) {
    for (id, x) in [(431, 30.), (432, 10.), (433, -10.), (434, -30.)] {
        g.node(id, x, -17., LEVEL_B1, "platform");
    }
    for [a, b] in [411, 434, 433, 410, 432, 431, 412].array_windows() {
        g.edge(*a, *b, wide.clone());
    }
    for (a, b) in [(400, 434), (401, 433), (401, 432), (402, 431), (403, 412)] {
        g.edge(a, b, wide.clone());
    }
}

pub(super) fn fare_zone(g: &mut GraphAuthor) {
    for edge in &mut g.edges {
        // East paid concourse on 1F, the east lift/escalator and the B1
        // concourse and platform. The west lift and stairs share landing 420.
        let paid = |node: &Value| matches!(node.as_u64().unwrap(), 105 | 106 | 123 | 124 | 400..=403 | 410..=412 | 421 | 422 | 431..=434);
        if edge["from"] == 400 && edge["to"] == 420 {
            edge["fare_gate"] = json!(true);
            edge["asset_id"] = json!("gate-west");
            edge["name"] = json!({"ja":"西改札", "en":"West Gate"});
            edge["width_m"] = json!(0.9);
        } else if paid(&edge["from"]) && paid(&edge["to"]) {
            edge["paid_zone"] = json!(true);
            edge["fare_zone_id"] = json!("zone-synthetic");
        }
    }
}

fn world_index(mut stations: Vec<Value>) -> Value {
    let west = [1_499_960_000, 300_000_000];
    let east = [1_500_390_000, 300_000_000];
    let cross = [[1_500_170_000, 299_800_000], [1_500_170_000, 299_930_000], [1_500_170_000, 300_070_000], [1_500_170_000, 300_200_000]];
    for (letter, center, line, code) in [
        ("C", west, "synthetic-demo", "X01"),
        ("D", east, "synthetic-demo", "X04"),
        ("E", cross[0], "synthetic-cross", "Y01"),
        ("F", cross[1], "synthetic-cross", "Y02"),
        ("G", cross[2], "synthetic-cross", "Y03"),
        ("H", cross[3], "synthetic-cross", "Y04"),
    ] {
        stations.push(json!({
            "station_id":format!("synthetic-dot-{}",letter.to_ascii_lowercase()),
            "name":{"ja":format!("架空{letter}"),"en":format!("Demo {letter}")}, "aliases":[],
            "center_e7":center, "line_ids":[line], "station_codes":[code], "footprint_e7":[], "shell":[],
            "exits":[], "facilities":[], "indoor":false, "car_advice":false
        }));
    }
    json!({
        "schema":"world-index.v1", "catalog_generated_at":rfc3339(NOW_MS), "stations":stations,
        "lines":[
            {"line_id":"synthetic-demo", "railway":RAILWAY, "name":{"ja":"架空線","en":"Demo Line"},
                "code":"X", "color_rgb":[0,121,194], "path_e7":[[west,A,B,east]], "path_kind":"station_to_station"},
            {"line_id":"synthetic-cross", "railway":"odpt.Railway:Synthetic.Cross", "name":{"ja":"架空縦線","en":"Cross Line"},
                "code":"Y", "color_rgb":[214,87,39], "path_e7":[cross], "path_kind":"station_to_station"}
        ]
    })
}

fn world_base() -> Value {
    json!({
        "schema":"world-base.v1", "attribution_id":"synthetic",
        "coast_e7":[[[1499780000,299850000],[1499930000,299650000],[1500410000,299650000],
            [1500580000,300100000],[1500340000,300380000],[1499860000,300300000]]],
        "water_e7":[[[1499970000,300150000],[1500050000,300130000],[1500070000,300200000],[1499990000,300220000]]],
        "rivers_e7":[[[1500050000,300130000],[1500250000,300100000],[1500410000,300100000],[1500580000,300100000]]],
        "wards_e7":[[[1500180000,299650000],[1500160000,300060000],[1500190000,300355000]]]
    })
}

/// Tile-local ENU metres, origin at the centre of the slippy-map cell.
fn buildings(x: u32, y: u32) -> Vec<u8> {
    let mut author = StationOptions::v1_2().author();
    let mut soup = TriSoup::new();
    let (dx, dz) = (25_f32, 32_f32);
    let radius = encode_radius_m(dx.hypot(dz));
    let half = 450. + dz; // longest half-extent used by GlbAuthor's quantizer
    for i in 0..10 {
        for j in 0..10 {
            let east = (i as f32 - 4.5) * 100.;
            let north = (j as f32 - 4.5) * 100.;
            // Leave the railway corridor (including both venues) clear.
            if y == 13519 && j == 7 {
                continue;
            }
            let height = 8. + ((17 * x + 23 * y + 7 * i + 13 * j) % 48) as f32;
            // `vs_building` reads the centroid and footprint from the feature
            // and colour lanes. Bake height into xyz: the GLB decoder clears w.
            soup.feature = pack_chunk_centroid(east / half, -north / half);
            let color = [0, 128, encode_sqrt_height(height), radius];
            let start = soup.vertices.len();
            soup.aabb(vec3(east - dx, 0., -north - dz), vec3(east + dx, height, -north + dz), color, color, MaterialClass::Matte);
            for v in &mut soup.vertices[start..] {
                if v.position.y > 0. {
                    v.color[0] = 255;
                }
            }
        }
    }
    author.node(json!({"kanizu":{"kind":"neighbor_building", "attribution_id":"synthetic"}}), soup);
    // Keep the packed centroid in model-local XZ, as the building shader expects.
    author.build_in_frame(Mat4::IDENTITY, std::convert::identity)
}

/// Relative filenames and exact bytes, shared by tests and `knz_scene_fixture --world-out`.
pub fn synthetic_world() -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut stations = Vec::new();
    for station in [TransitFixture::A, TransitFixture::B] {
        let fixture = synthetic_station(&StationOptions { transit: Some(station), ..StationOptions::v1_2() });
        stations.push(station.index_entry(&fixture));
        let archive = fixture.build();
        let id = station.id();
        files.insert(format!("{id}.transit-calibration.v1.json"), serde_json::to_vec(&station.calibration(&archive)).unwrap());
        files.insert(format!("{id}.knznav"), archive);
    }
    files.insert("world-index.v1.json".into(), serde_json::to_vec(&world_index(stations)).unwrap());
    files.insert("world-base.v1.json".into(), serde_json::to_vec(&world_base()).unwrap());
    for x in 30037..=30040 {
        for y in 13518..=13520 {
            files.insert(format!("tiles/15/{x}/{y}.glb"), buildings(x, y));
        }
    }
    files
}
