//! `world/index.json` end to end: built from the published packages, signed
//! in its own domain, read back over HTTP by the reader every client uses.

mod common;

use std::collections::HashSet;
use std::sync::Arc;

use common::{find, Harness, Options, Reply, TempDb, AOBA_NORTH, SAKURAMACHI_CENTRAL, TOKEN};
use knz_core::package::{LoadedPackage, OpenOptions};
use knz_core::routing::graph::NodeKind;
use knz_core::testkit::{demo_station, DemoOptions, Fixture, Geo, GraphAuthor, Rng, LEVEL_1F};
use knz_core::time::parse_rfc3339;
use knz_core::world::{WorldIndex, WorldStation};
use nav_gateway::artifacts::world_index::{self, compressed_len, VerifyWorldError, WorldConfig};
use nav_gateway::config::PipelineConfig;
use nav_gateway::repo::SqliteRepository;
use nav_gateway::sha256_hex;
use nav_gateway::signing::{canonical_json, verify_catalog, verify_in, SigningDomain, VerifyError};
use nav_gateway::store::ArtifactKey;
use serde_json::{json, Value};

const INDEX: &str = "/cdn/world/index.json";

/// The signed document, checked against the JSON schema and against `knz-core`.
async fn index(h: &Harness) -> (Value, WorldIndex) {
    let reply = h.get(INDEX).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let document = verify_in(SigningDomain::World, &reply.body, &h.trusted).expect("signed in the world domain");
    let schema: Value = serde_json::from_str(include_str!("../../../schemas/world-index.v1.schema.json")).unwrap();
    let validator = jsonschema::options().should_validate_formats(true).build(&schema).unwrap();
    validator.validate(&document).unwrap_or_else(|error| panic!("{error} at {}", error.instance_path()));
    (document.clone(), world_index::verify(&reply.body, &h.trusted, None).expect("knz-core reads it"))
}

fn ids(index: &WorldIndex) -> Vec<&str> {
    index.stations.iter().map(|station| station.station_id.as_str()).collect()
}

async fn catalog(h: &Harness) -> Value {
    verify_catalog(&h.get("/cdn/catalog.json").await.body, &h.trusted).unwrap()
}

/// `target` is a station id, or a path below `/stations/` with a query.
async fn upload(h: &Harness, target: &str, package: Vec<u8>) {
    let bearer = format!("Bearer {TOKEN}");
    let path = format!("/api/admin/stations/{target}{}", if target.contains('/') { "" } else { "/package" });
    let reply = h.request("PUT", &path, &[("authorization", &bearer)], Some(("application/octet-stream", package))).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
}

async fn publish(h: &Harness, station_id: &str) -> Reply {
    h.admin("POST", &format!("/stations/{station_id}/publish"), None).await
}

#[tokio::test]
async fn the_index_describes_the_packages_the_catalog_lists() {
    let h = Harness::start().await;
    let reply = h.get(INDEX).await;
    assert_eq!(reply.header("content-type"), "application/json; charset=utf-8");
    assert_eq!(reply.header("cache-control"), "public, max-age=300, must-revalidate");
    assert_eq!(reply.header("etag"), format!("\"{}\"", sha256_hex(&reply.body)));
    let again = h.request("GET", INDEX, &[("if-none-match", reply.header("etag"))], None).await;
    assert_eq!((again.status, again.body.len()), (304, 0));

    let (document, index) = index(&h).await;
    let catalog = catalog(&h).await;
    assert_eq!(document["catalog_generated_at"], catalog["generated_at"]);
    assert_eq!(ids(&index), [AOBA_NORTH, SAKURAMACHI_CENTRAL]);

    for station in &index.stations {
        let listed = find(&catalog["stations"], "station_id", &station.station_id);
        let entry = find(&document["stations"], "station_id", &station.station_id);
        assert_eq!((&entry["name"], &entry["center_e7"]), (&listed["name"], &listed["anchor_e7"]));
        assert!(station.indoor && !station.car_advice, "no calibration exists, so no car advice is promised");
        // These packages have no venue outline: the catalog's bounds stand in.
        let [west, south, east, north] = [0, 1, 2, 3].map(|i| listed["bounds_e7"][i].clone());
        assert_eq!(entry["footprint_e7"], json!([[[west, south], [east, south], [east, north], [west, north]]]));

        let package = LoadedPackage::from_slice(&h.station(&station.station_id).package, &OpenOptions::default()).unwrap();
        for exit in &station.exits {
            assert_eq!(package.graph().node_kind(package.graph().node_index(exit.node_id).unwrap()), NodeKind::Entrance);
        }
        assert!(!station.facilities.is_empty());
        for facility in &station.facilities {
            let poi = package.pois().get(package.pois().index_of(&facility.poi_id).unwrap());
            assert_eq!((&facility.category, facility.name.ja.as_str(), poi.hidden), (&poi.category_raw, poi.name.ja(), false));
            assert_eq!(facility.level_id, package.levels().get(poi.level).level_id);
        }
    }
    let central = find(&document["stations"], "station_id", SAKURAMACHI_CENTRAL);
    // B1F at -5 m, 1F at 0 m, 2F at 5 m and another 5 m tall.
    assert_eq!(central["shell"], json!([{ "ring": 0, "bottom_mm": -5000, "top_mm": 0 }, { "ring": 0, "bottom_mm": 0, "top_mm": 10000 }]));
    assert_eq!(central["exits"].as_array().unwrap().iter().map(|exit| exit["node_id"].as_u64().unwrap()).collect::<Vec<_>>(), [100, 108]);
    let first: Vec<&str> = central["facilities"].as_array().unwrap()[..4].iter().map(|f| f["category"].as_str().unwrap().split('.').next().unwrap()).collect();
    assert_eq!(first, ["elevator", "restroom", "information", "ticketing"]);
}

#[tokio::test]
async fn the_signature_is_good_for_the_world_index_and_nothing_else() {
    let h = Harness::start().await;
    let served = h.get(INDEX).await;
    assert!(world_index::verify(&served.body, &h.trusted, None).is_ok());
    for (domain, member) in [(SigningDomain::Catalog, "catalog"), (SigningDomain::Transit, "transit")] {
        assert_eq!(verify_in(domain, &served.body, &h.trusted), Err(VerifyError::Malformed));
        let mut renamed = served.json();
        renamed[member] = renamed["world_index"].take();
        assert_eq!(verify_in(domain, &serde_json::to_vec(&renamed).unwrap(), &h.trusted), Err(VerifyError::BadSignature), "{member}");
    }
    // Nor does a catalog pass for a world index.
    let mut renamed = h.get("/cdn/catalog.json").await.json();
    renamed["world_index"] = renamed["catalog"].take();
    let refused = world_index::verify(&serde_json::to_vec(&renamed).unwrap(), &h.trusted, None).unwrap_err();
    assert_eq!(refused, VerifyWorldError::Envelope(VerifyError::BadSignature));

    let mut tampered = served.json();
    tampered["world_index"]["stations"][0]["center_e7"][0] = json!(1);
    let refused = world_index::verify(&serde_json::to_vec(&tampered).unwrap(), &h.trusted, None).unwrap_err();
    assert_eq!(refused, VerifyWorldError::Envelope(VerifyError::BadSignature));
}

#[tokio::test]
async fn a_withdrawn_station_leaves_the_map_and_an_older_index_cannot_bring_it_back() {
    let h = Harness::start().await;
    let (before, old) = (h.get(INDEX).await.body, index(&h).await.1);
    h.clock.advance_ms(60_000);

    let reply = h.admin("POST", "/stations/aoba-north/withdraw", None).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.json()["catalog"]["station_count"], 1);
    let (document, now) = index(&h).await;
    assert_eq!(ids(&now), [SAKURAMACHI_CENTRAL]);
    let listed = catalog(&h).await;
    assert_eq!(listed["stations"].as_array().unwrap().len(), 1);
    assert_eq!(document["catalog_generated_at"], listed["generated_at"]);
    assert!(h.admin("GET", "/stations/aoba-north", None).await.json()["publication"].is_null());
    assert_eq!(h.audit("?station_id=aoba-north&action=publish.withdrawn").await.len(), 1);

    let newest = parse_rfc3339(&now.catalog_generated_at);
    assert!(newest > parse_rfc3339(&old.catalog_generated_at));
    assert_eq!(world_index::verify(&before, &h.trusted, newest).unwrap_err(), VerifyWorldError::Rollback);
    assert!(world_index::verify(&h.get(INDEX).await.body, &h.trusted, newest).is_ok(), "the same index again is not a rollback");

    // Withdrawing twice, or something unknown, is refused and changes nothing.
    let etag = h.get(INDEX).await.header("etag").to_owned();
    let again = h.admin("POST", "/stations/aoba-north/withdraw", None).await;
    assert_eq!((again.status, again.error_code().as_str()), (409, "not_published"));
    assert_eq!(h.admin("POST", "/stations/no-such-station/withdraw", None).await.status, 404);
    assert_eq!(h.get(INDEX).await.header("etag"), etag);
    // Another station's publish does not resurrect it.
    assert_eq!(publish(&h, SAKURAMACHI_CENTRAL).await.status, 200);
    assert_eq!(ids(&index(&h).await.1), [SAKURAMACHI_CENTRAL]);

    // The clock steps back an hour. Clients must still accept what comes next.
    h.clock.advance_ms(-30_000);
    assert_eq!(publish(&h, SAKURAMACHI_CENTRAL).await.status, 200);
    let after = h.get(INDEX).await.body;
    assert!(world_index::verify(&after, &h.trusted, newest).is_ok());
    h.clock.advance_ms(60_000);
    assert_eq!(publish(&h, AOBA_NORTH).await.status, 200);
    assert_eq!(ids(&index(&h).await.1), [AOBA_NORTH, SAKURAMACHI_CENTRAL]);
}

/// The three-storey testkit station as `sakuramachi-central`, whose saved
/// alignment fits it, with `pois` in place of its own.
fn fixture(pois: impl FnOnce(&GraphAuthor) -> Vec<Value>) -> Fixture {
    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.manifest["station_id"] = json!(SAKURAMACHI_CENTRAL);
    fixture.pois = json!({ "schema_version": "1.1", "pois": pois(&GraphAuthor::new()) });
    fixture
}

/// Invented names that share nothing, so they compress badly.
fn random_name(rng: &mut Rng, letters: usize) -> Value {
    let mut word = |first: u32, range: u64| (0..letters).filter_map(|_| char::from_u32(first + rng.below(range) as u32)).collect::<String>();
    json!({ "ja": word(0x4e00, 5_000), "en": word(0x61, 26) })
}

fn venue(rings: &[Vec<[f64; 2]>]) -> (String, Vec<u8>) {
    let geo = Geo::default();
    let polygons: Vec<Value> = rings
        .iter()
        .map(|ring| {
            let closed = ring.iter().chain(ring.first());
            json!([closed
                .map(|p| {
                    let (lon, lat) = geo.lon_lat(p[0], p[1]);
                    [lon, lat]
                })
                .collect::<Vec<_>>()])
        })
        .collect();
    let feature =
        json!({ "type": "Feature", "id": "venue", "feature_type": "venue", "geometry": { "type": "MultiPolygon", "coordinates": polygons }, "properties": {} });
    ("imdf/venue.geojson".to_owned(), serde_json::to_vec(&json!({ "type": "FeatureCollection", "features": [feature] })).unwrap())
}

fn vertices(station: &WorldStation) -> usize {
    station.footprint_e7.iter().map(Vec::len).sum()
}

#[tokio::test]
async fn a_very_large_station_stays_within_every_limit() {
    let h = Harness::start().await;
    // 13 is over the limit when the size is measured in any other key order.
    for seed in [13, 16] {
        check_large_station(&h, seed).await;
    }
}

async fn check_large_station(h: &Harness, seed: u64) {
    let mut large = fixture(|author| {
        let mut rng = Rng::new(seed);
        let categories = ["room", "elevator", "restroom.male", "food", "information", "ticketing", "atm", "shop"];
        let mut pois: Vec<Value> = (0..640)
            .map(|i| {
                let category = categories[i % categories.len()];
                author.poi(&format!("{:016x}", rng.next_u64()), random_name(&mut rng, 9), category, LEVEL_1F, (i as f64 / 8.0, 2.0), 101)
            })
            .collect();
        pois.extend(
            (0..30)
                .map(|i| author.poi(&format!("exit-{i}"), json!({ "ja": format!("A{i}出口"), "en": format!("Exit A{i}") }), "exit", LEVEL_1F, (0.0, 0.0), 100)),
        );
        pois
    });
    // A wavy 2,000-point hall, 30 kiosks around it.
    let hall = (0..2_000).map(|i| {
        let t = f64::from(i) / 2_000.0 * std::f64::consts::TAU;
        let r = 150.0 + 12.0 * (t * 23.0).sin() + 0.3 * (t * 401.0).sin();
        [r * t.cos(), 0.6 * r * t.sin()]
    });
    let kiosks = (0..30).map(|i| {
        let x = 200.0 + 20.0 * f64::from(i);
        vec![[x, 0.0], [x + 9.0, 0.0], [x + 9.0, 7.0], [x, 7.0]]
    });
    large.texts.push(venue(&std::iter::once(hall.collect()).chain(kiosks).collect::<Vec<_>>()));
    upload(h, SAKURAMACHI_CENTRAL, large.build()).await;
    let report = publish(h, SAKURAMACHI_CENTRAL).await;
    assert_eq!(report.status, 200, "{}", report.text());
    assert!(report.json()["publication"]["warnings"].to_string().contains("cut to fit 4000 bytes"), "{}", report.text());

    let (document, index) = index(h).await;
    let station = index.stations.iter().find(|station| station.station_id == SAKURAMACHI_CENTRAL).unwrap();
    let entry = canonical_json(find(&document["stations"], "station_id", SAKURAMACHI_CENTRAL)).unwrap();
    let served = h.get(INDEX).await.body;
    assert!(served.windows(entry.len()).any(|window| window == entry), "what is measured is what is served");
    let bytes = compressed_len(&entry);
    eprintln!("seed {seed}: {} vertices, {} facilities, {bytes} bytes compressed", vertices(station), station.facilities.len());
    assert!(bytes <= 4_000, "seed {seed}: {bytes}");
    assert!((3..=64).contains(&vertices(station)));
    assert!((20..=80).contains(&station.facilities.len()), "{}", station.facilities.len());
    assert_eq!(station.exits.len(), 30, "exits are never cut");
    assert_eq!(station.shell.len(), 2 * station.footprint_e7.len());
    // What was cut is the unimportant part, and every essential kind is still there.
    let kinds: HashSet<&str> = station.facilities.iter().map(|f| f.category.as_str()).collect();
    assert_eq!(kinds, HashSet::from(["elevator", "restroom.male", "information", "ticketing"]));
}

#[tokio::test]
async fn a_venue_outline_is_simplified_to_about_a_metre() {
    let h = Harness::start().await;
    let mut package = fixture(|author| vec![author.poi("poi-south", json!({ "ja": "南口", "en": "South Exit" }), "exit", LEVEL_1F, (40.0, -40.0), 108)]);
    // An L-shaped hall drawn with a point every metre and 0.2 m of jitter.
    let corners = [[-10.0, -45.0], [130.0, -45.0], [130.0, 10.0], [60.0, 10.0], [60.0, 40.0], [-10.0, 40.0]];
    let mut rng = Rng::new(3);
    let mut ring = Vec::new();
    for (i, [x0, y0]) in corners.into_iter().enumerate() {
        let [x1, y1] = corners[(i + 1) % corners.len()];
        let steps = f64::hypot(x1 - x0, y1 - y0) as usize;
        ring.push([x0, y0]);
        ring.extend(
            (1..steps).map(|s| s as f64 / steps as f64).map(|t| [x0 + t * (x1 - x0) + rng.unit() * 0.4 - 0.2, y0 + t * (y1 - y0) + rng.unit() * 0.4 - 0.2]),
        );
    }
    package.texts.push(venue(&[ring]));
    upload(&h, SAKURAMACHI_CENTRAL, package.build()).await;
    assert_eq!(publish(&h, SAKURAMACHI_CENTRAL).await.status, 200);
    let (document, _) = index(&h).await;
    let station = find(&document["stations"], "station_id", SAKURAMACHI_CENTRAL);
    let expected: HashSet<[i64; 2]> = corners
        .map(|[x, y]| {
            let (lon, lat) = Geo::default().lon_lat(x, y);
            [lon, lat].map(|d| (d * 1e7).round() as i64)
        })
        .into();
    let rings: Vec<Vec<[i64; 2]>> = serde_json::from_value(station["footprint_e7"].clone()).unwrap();
    assert_eq!((rings.len(), rings[0].len()), (1, 6), "{rings:?}");
    assert_eq!(rings[0].iter().copied().collect::<HashSet<_>>(), expected);
    assert_eq!(station["exits"], json!([{ "node_id": 108, "name": { "ja": "南口", "en": "South Exit" } }]));
}

#[tokio::test]
async fn an_entry_that_cannot_be_cut_to_size_is_refused_before_anything_is_written() {
    let h = Harness::start().await;
    let served = h.get(INDEX).await.body;
    let catalog_before = h.get("/cdn/catalog.json").await.body;
    let hopeless = fixture(|author| {
        let mut rng = Rng::new(5);
        (0..300).map(|i| author.poi(&format!("exit-{i}"), random_name(&mut rng, 12), "exit", LEVEL_1F, (0.0, 0.0), 100)).collect()
    });
    upload(&h, SAKURAMACHI_CENTRAL, hopeless.build()).await;
    let refused = publish(&h, SAKURAMACHI_CENTRAL).await;
    assert_eq!((refused.status, refused.error_code().as_str()), (422, "world_index_refused"), "{}", refused.text());
    assert!(refused.text().contains("the limit is 4000"));
    assert_eq!(h.audit("?action=publish.refused").await[0]["detail"]["code"], "world_index_refused");
    assert_eq!((h.get(INDEX).await.body, h.get("/cdn/catalog.json").await.body), (served, catalog_before));

    // Nor does it stop another station, or reach clients when that one publishes.
    let listed = listings(&h, SAKURAMACHI_CENTRAL).await;
    assert_eq!(publish(&h, AOBA_NORTH).await.status, 200);
    assert_eq!(listings(&h, SAKURAMACHI_CENTRAL).await, listed);
}

/// What the catalog and the world index say about one station.
async fn listings(h: &Harness, station_id: &str) -> [Value; 2] {
    [catalog(h).await, index(h).await.0].map(|document| find(&document["stations"], "station_id", station_id).clone())
}

#[tokio::test]
async fn an_upload_reaches_clients_only_when_its_own_station_is_published() {
    let h = Harness::start().await;
    let published = listings(&h, SAKURAMACHI_CENTRAL).await;
    let replacement = fixture(|author| vec![author.poi("poi-new", json!({ "ja": "新出口", "en": "New Exit" }), "exit", LEVEL_1F, (0.0, 0.0), 100)]).build();
    let sha256 = sha256_hex(&replacement);
    // The upload renames the station as well.
    upload(&h, &format!("{SAKURAMACHI_CENTRAL}/package?name_ja=新&name_en=New"), replacement).await;

    h.clock.advance_ms(60_000);
    assert_eq!(publish(&h, AOBA_NORTH).await.status, 200);
    assert_eq!(listings(&h, SAKURAMACHI_CENTRAL).await, published, "after another station's publish");
    assert_eq!(h.admin("POST", "/stations/aoba-north/withdraw", None).await.status, 200);
    assert_eq!(listings(&h, SAKURAMACHI_CENTRAL).await, published, "after another station's withdrawal");

    assert_eq!(publish(&h, SAKURAMACHI_CENTRAL).await.status, 200);
    let [listed, entry] = listings(&h, SAKURAMACHI_CENTRAL).await;
    assert_eq!((&listed["package"]["sha256"], &listed["name"]["en"]), (&json!(sha256), &json!("New")));
    assert_eq!((&entry["exits"][0]["name"]["en"], &entry["name"]["en"]), (&json!("New Exit"), &json!("New")));
}

/// Publications recorded before listings were say only which package they had.
#[tokio::test]
async fn a_publication_without_a_listing_keeps_the_name_in_its_package() {
    let db = TempDb::new("legacy");
    let h = Harness::start_with(Options { repo: Arc::new(SqliteRepository::open(&db.0).unwrap()), ..Options::default() }).await;
    let sql = rusqlite::Connection::open(&db.0).unwrap();
    assert_eq!(sql.execute("UPDATE publications SET report = json_remove(report, '$.listing')", []).unwrap(), 2);
    let published = listings(&h, SAKURAMACHI_CENTRAL).await;
    let same = h.station(SAKURAMACHI_CENTRAL).package.clone();
    let name = LoadedPackage::from_slice(&same, &OpenOptions::default()).unwrap().manifest().name.clone();
    for (draft, operation) in [(fixture(|_| Vec::new()).build(), "withdraw"), (same, "publish")] {
        upload(&h, &format!("{SAKURAMACHI_CENTRAL}/package?name_ja=下書き&name_en=Draft"), draft).await;
        assert_eq!(h.admin("POST", &format!("/stations/{AOBA_NORTH}/{operation}"), None).await.status, 200);
        let [listed, entry] = listings(&h, SAKURAMACHI_CENTRAL).await;
        assert_eq!((listed["name"]["ja"].as_str(), listed["name"]["en"].as_str()), (Some(name.ja()), Some(name.en())));
        assert_eq!(listed["package"], published[0]["package"]);
        assert_eq!(entry, published[1], "{operation}");
    }
}

#[tokio::test]
async fn an_unreadable_outline_is_reported_and_replaced_by_the_bounds() {
    let h = Harness::start().await;
    let mut package = fixture(|_| Vec::new());
    package.texts.push(("imdf/venue.geojson".to_owned(), br#"{"features":[{"geometry":{"type":"Polygon","coordinates":[[[10.0],[11.0]]]}}]}"#.to_vec()));
    upload(&h, SAKURAMACHI_CENTRAL, package.build()).await;
    let report = publish(&h, SAKURAMACHI_CENTRAL).await.json();
    assert!(report["publication"]["warnings"].to_string().contains("venue outline is not readable"), "{report}");
    assert_eq!(vertices(index(&h).await.1.stations.last().unwrap()), 4);
}

#[tokio::test]
async fn lines_dots_and_terrain_come_from_the_configuration() {
    let world = json!({
        "lines": [{ "line_id": "aoba", "railway": "odpt.Railway:Synthetic.Aoba", "name": { "ja": "青葉線", "en": "Aoba Line" }, "code": "A", "color_rgb": [0, 121, 194],
            "path_e7": [[[100_000_000, 450_000_000], [100_200_000, 450_000_000]]], "path_kind": "station_to_station" }],
        "stations": [
            { "station_id": "aoba-east", "line_ids": ["aoba"], "station_codes": ["A03"], "dot": { "name": { "ja": "青葉東" }, "center_e7": [100_200_000, 450_000_000] } },
            { "station_id": AOBA_NORTH, "aliases": ["あおばきた"], "line_ids": ["aoba"], "station_codes": ["A02"], "terrain_elev_m": 1.5,
                "dot": { "name": { "ja": "青葉北" }, "center_e7": [100_100_000, 450_000_000] } },
            { "station_id": SAKURAMACHI_CENTRAL, "terrain_elev_m": -2.5 },
            { "station_id": "sakuramachi-west", "terrain_elev_m": 9.0 }
        ]
    });
    let world = WorldConfig::parse(&serde_json::to_vec(&world).unwrap()).unwrap();
    let h = Harness::start_with(Options { config: PipelineConfig { world, ..PipelineConfig::default() }, ..Options::default() }).await;
    let (document, now) = index(&h).await;
    assert_eq!(ids(&now), ["aoba-east", AOBA_NORTH, SAKURAMACHI_CENTRAL]);
    assert_eq!(now.stations.iter().map(|station| station.indoor).collect::<Vec<_>>(), [false, true, true]);
    assert_eq!(now.lines.len(), 1);
    let dot = &document["stations"][0];
    assert!(serde_json::to_vec(dot).unwrap().len() <= 300, "{dot}");
    let north = &document["stations"][1];
    assert_eq!((&north["aliases"], &north["line_ids"], &north["station_codes"]), (&json!(["あおばきた"]), &json!(["aoba"]), &json!(["A02"])));
    assert_eq!(north["name"]["en"], "Aoba North", "a published station keeps its catalog name");

    // Ground floors at 0 m: 1.5 m from the terrain is fine, 2.5 m is not.
    for (station_id, reported) in [(AOBA_NORTH, false), (SAKURAMACHI_CENTRAL, true)] {
        let warnings = h.repo.publication(station_id).await.unwrap().unwrap().warnings;
        assert_eq!(warnings.iter().any(|warning| warning.contains("terrain")), reported, "{warnings:?}");
    }

    // Once withdrawn, a station is only as much as the configuration says.
    for station_id in [AOBA_NORTH, SAKURAMACHI_CENTRAL] {
        assert_eq!(h.admin("POST", &format!("/stations/{station_id}/withdraw"), None).await.status, 200);
    }
    let (_, after) = index(&h).await;
    assert_eq!(ids(&after), ["aoba-east", AOBA_NORTH]);
    assert!(after.stations.iter().all(|station| !station.indoor && station.facilities.is_empty() && station.footprint_e7.is_empty()));
}

#[tokio::test]
async fn world_files_are_immutable_and_named_only_by_their_hash() {
    let h = Harness::start().await;
    let bytes: &[u8] = b"synthetic world file";
    let sha256 = sha256_hex(bytes);
    h.store.put(&ArtifactKey::world_base(&sha256).unwrap(), bytes.into()).await.unwrap();
    for (kind, content_type) in [("base", "application/json; charset=utf-8"), ("tiles", "model/gltf-binary")] {
        let path = format!("/cdn/world/{kind}/{sha256}");
        if kind == "tiles" {
            assert_eq!(h.get(&path).await.status, 404, "a base map is not served as a tile");
            h.store.put(&ArtifactKey::world_tile(&sha256).unwrap(), bytes.into()).await.unwrap();
        }
        let reply = h.get(&path).await;
        assert_eq!((reply.status, &reply.body[..]), (200, bytes));
        assert_eq!(reply.header("cache-control"), "public, max-age=31536000, immutable");
        assert_eq!(reply.header("etag"), format!("\"{sha256}\""));
        assert_eq!(reply.header("content-type"), content_type);
        assert_eq!(h.request("GET", &path, &[("if-none-match", reply.header("etag"))], None).await.status, 304);

        for bad in [
            "abc".to_owned(),
            sha256.to_uppercase(),
            sha256.replace(|c: char| c.is_ascii_digit(), "g"),
            sha256[1..].to_owned(),
            format!("{sha256}0"),
            format!("{sha256}.json"),
            format!("{sha256}%00"),
            "..%2F..%2Fcatalog.json".to_owned(),
            "..%2Findex.json".to_owned(),
            format!("..%2Fbase%2F{sha256}"),
            "0".repeat(64),
        ] {
            let reply = h.get(&format!("/cdn/world/{kind}/{bad}")).await;
            assert_eq!((reply.status, reply.error_code().as_str()), (404, "not_found"), "{kind}/{bad}");
        }
    }
}
