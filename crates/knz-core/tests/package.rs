//! `.knznav` reader: v1.0 / v1.1 parsing, zero-copy STORE slices, integrity
//! verification and archive hardening. All inputs are synthetic.

mod common;

use std::sync::Arc;

use common::{demo, demo_v1_0, node, open};
use knz_core::geo::Frame;
use knz_core::package::zip::{ArchiveIndex, Method, ZipLimits};
use knz_core::package::{AlignmentPolicy, ArchiveSource, ContentHashCheck, GlbRange, LoadedPackage, OpenOptions, Verify};
use knz_core::routing::spatial::LevelScope;
use knz_core::testkit::{demo_station, fake_glb, sha256_tag, Compression, DemoOptions, Fixture, RawEntry, ZipWriter};
use knz_core::PackageError;
use serde_json::json;

fn try_open(fixture: &Fixture, options: &OpenOptions) -> Result<LoadedPackage, PackageError> {
    LoadedPackage::from_bytes(fixture.build().into(), options)
}

fn error_code(result: Result<LoadedPackage, PackageError>) -> &'static str {
    match result {
        Ok(_) => "ok",
        Err(e) => e.code(),
    }
}

fn within(slice: &[u8], backing: Option<&[u8]>) -> bool {
    let backing = backing.expect("an archive in memory");
    let (start, end) = (slice.as_ptr() as usize, slice.as_ptr() as usize + slice.len());
    let (lo, hi) = (backing.as_ptr() as usize, backing.as_ptr() as usize + backing.len());
    lo <= start && end <= hi
}

// ---------------------------------------------------------------- parsing

#[test]
fn v1_1_package_parses_every_additive_field() {
    let pkg = demo();
    let manifest = pkg.manifest();
    assert_eq!((manifest.schema_version.major, manifest.schema_version.minor), (1, 1));
    assert!(manifest.schema_version.is_v1_1_plus());
    assert_eq!(manifest.station_id, "demo-central");
    assert_eq!((manifest.name.ja(), manifest.name.en()), ("デモ中央", "Demo Central"));
    assert_eq!(manifest.frame, Frame::StationLocalTp);
    assert_eq!(manifest.frame_declared.as_deref(), Some("station-local-tp"));
    assert_eq!(manifest.vertical_datum.as_deref(), Some("TP"));
    assert!(manifest.generated_at_unix_ms.is_some());
    assert_eq!(manifest.entries.context_glb.as_deref(), Some("3d/context.glb"));

    // Floors come back bottom-up; display_order breaks the tie on the shared storey.
    let order: Vec<&str> = manifest.floors.iter().map(|f| f.level_id.as_str()).collect();
    assert_eq!(order, ["level-b1f", "level-1f", "level-1f-annex", "level-2f"]);

    let levels = pkg.levels();
    assert_eq!(levels.by_external_code("operator-x", "02"), levels.index_of("level-2f"));
    assert_eq!(levels.by_external_code("operator-x", "2"), levels.index_of("level-2f"));
    assert_eq!(levels.by_external_code("operator-x", "01"), levels.index_of("level-1f"));
    assert_eq!(levels.by_external_code("operator-y", "01"), None);

    // The portal binds to the entrance node it sits on.
    assert_eq!(manifest.portals.len(), 1);
    assert_eq!(manifest.portals[0].target_station_id.as_deref(), Some("demo-west"));
    assert_eq!(pkg.portal_nodes(), [Some(node(&pkg, 100))]);

    let graph = pkg.graph();
    assert_eq!(graph.node_count(), 35);
    assert_eq!(graph.edge_count(), 43);
    assert!(graph.arc_count() < graph.edge_count() * 2 + 1);
    assert_eq!(graph.zones().iter().map(|z| &**z).collect::<Vec<_>>(), ["", "zone-b", "zone-a"]);

    let ev_a = graph.asset(graph.resolve_asset("ev-a").expect("ev-a"));
    assert!(ev_a.authored);
    assert_eq!(graph.asset_edges(graph.resolve_asset("ev-a").unwrap()).len(), 3);
    assert_eq!(levels.get(ev_a.level_lo).level_id, "level-b1f");
    assert_eq!(levels.get(ev_a.level_hi).level_id, "level-2f");
    // Unit ids and `edge:<id>` resolve to the same asset as the authored id.
    assert_eq!(graph.resolve_asset("unit-ev-a-1f"), graph.resolve_asset("ev-a"));
    let gate = common::edge_between(&pkg, 202, 240);
    assert_eq!(graph.resolve_asset(&format!("edge:{}", graph.edge(gate).id)), graph.resolve_asset("gate-central"));

    let escalator = graph.edge(common::edge_between(&pkg, 130, 230));
    assert!(escalator.one_way && escalator.reversible && !escalator.step_free);
    let cab = graph.edge(common::edge_between(&pkg, 110, 210));
    assert!(cab.door_hint.is_some());
    assert_eq!(cab.width_m, Some(0.9));
    assert!(graph.edge(common::edge_between(&pkg, 100, 108)).outdoor);

    // The POI snapped to a missing node is dropped, with a warning.
    assert_eq!(pkg.pois().len(), 19);
    assert!(pkg.pois().index_of("poi-orphan").is_none());
    assert!(pkg.warnings().iter().any(|w| w.contains("POI")), "{:?}", pkg.warnings());

    assert_eq!(pkg.verification().content_hash, ContentHashCheck::Verified);
    assert!(pkg.verification().unlisted_entries.is_empty());
    assert!(pkg.alignment().fully_aligned());
    assert_eq!(pkg.alignment().stored_entries, 5);
}

#[test]
fn v1_0_package_parses_without_additive_fields() {
    let pkg = demo_v1_0();
    let manifest = pkg.manifest();
    assert_eq!((manifest.schema_version.major, manifest.schema_version.minor), (1, 0));
    assert_eq!(manifest.frame, Frame::StationLocalTp);
    assert_eq!(manifest.frame_declared, None);
    assert_eq!(manifest.vertical_datum, None);
    assert!(manifest.portals.is_empty());
    assert!(pkg.context_glb().is_none());
    assert_eq!(pkg.verification().content_hash, ContentHashCheck::Verified);

    // 1.0 exporters do not align; that is reported, never refused.
    assert!(!pkg.alignment().fully_aligned());
    assert_eq!(pkg.alignment().misaligned.len(), pkg.alignment().stored_entries);

    let graph = pkg.graph();
    assert_eq!(graph.node_count(), 35);
    // `paid_zone: true` collapses into the single legacy zone.
    assert_eq!(graph.zones().iter().map(|z| &**z).collect::<Vec<_>>(), ["", "paid"]);

    // No asset_id anywhere: identity is derived, and an elevator's cabs are
    // grouped into one shaft so a single outage blocks every stop.
    assert_eq!(graph.resolve_asset("ev-a"), None);
    let shaft = graph.resolve_asset("unit-ev-a-1f").expect("derived shaft asset");
    assert_eq!(graph.resolve_asset("unit-ev-a-b1f"), Some(shaft));
    assert_eq!(graph.asset_edges(shaft).len(), 3);
    assert!(!graph.asset(shaft).authored);
    assert_ne!(graph.resolve_asset("unit-ev-b"), Some(shaft));
    let gate = graph.edge(common::edge_between(&pkg, 202, 240));
    assert_eq!(&*graph.asset(gate.asset).key, format!("edge:{}", gate.id));
    assert!(!graph.edge(common::edge_between(&pkg, 130, 230)).reversible);
}

#[test]
fn content_hash_is_optional_in_v1_0_and_required_in_v1_1() {
    let mut legacy = demo_station(&DemoOptions::v1_0());
    legacy.write_content_hash = false;
    legacy.write_checksums = false;
    let pkg = try_open(&legacy, &OpenOptions::default()).expect("1.0 without hashes opens");
    assert_eq!(pkg.verification().content_hash, ContentHashCheck::Absent);
    assert!(pkg.manifest().checksums.is_empty());

    let mut current = demo_station(&DemoOptions::v1_1());
    current.write_content_hash = false;
    assert_eq!(error_code(try_open(&current, &OpenOptions::default())), "missing_content_hash");
}

#[test]
fn ecef_enu_frame_agrees_with_the_local_tangent_plane() {
    let local = demo();
    let ecef = open(&demo_station(&DemoOptions { frame: Some("ecef-enu"), ..DemoOptions::v1_1() }));
    assert_eq!(ecef.manifest().frame, Frame::EcefEnu);
    for id in [100, 104, 151, 241, 310] {
        let (a, b) = (local.graph().node_xyz(node(&local, id)), ecef.graph().node_xyz(node(&ecef, id)));
        for axis in 0..3 {
            assert!((a[axis] - b[axis]).abs() < 0.05, "node {id} axis {axis}: {a:?} vs {b:?}");
        }
    }
    // Authored 120 m east of the anchor.
    let far = ecef.graph().node_xyz(node(&ecef, 151));
    assert!((far[0] - 120.0).abs() < 0.05 && far[1].abs() < 0.05, "{far:?}");
}

#[test]
fn schema_violations_are_typed() {
    let base = || demo_station(&DemoOptions::v1_1());
    let code = |edit: &dyn Fn(&mut Fixture)| {
        let mut fixture = base();
        edit(&mut fixture);
        error_code(try_open(&fixture, &OpenOptions::default()))
    };
    assert_eq!(code(&|f| f.manifest["schema_version"] = json!("2.0")), "unsupported_schema_version");
    assert_eq!(code(&|f| f.manifest["schema_version"] = json!("one")), "unsupported_schema_version");
    assert_eq!(code(&|f| f.manifest["frame"] = json!("mars-local")), "unsupported_frame");
    assert_eq!(code(&|f| f.manifest["floors"] = json!([])), "schema_violation");
    assert_eq!(code(&|f| f.manifest["anchor"]["lat"] = json!(123.0)), "schema_violation");
    assert_eq!(code(&|f| f.graph["edges"][0]["cost_m"] = json!(-1.0)), "schema_violation");
    assert_eq!(code(&|f| f.graph["nodes"][1]["id"] = f.graph["nodes"][0]["id"].clone()), "schema_violation");
    // Well-formed JSON of the wrong shape is a schema violation…
    assert_eq!(code(&|f| f.graph["nodes"][0]["lon"] = json!("east")), "schema_violation");
    assert_eq!(code(&|f| f.graph = json!({ "schema_version": "1.1" })), "schema_violation");
    assert_eq!(code(&|f| f.pois = json!({ "pois": 7 })), "schema_violation");

    // …and JSON that does not parse at all is reported as such, naming the entry.
    let cut = base().build_with(|name, bytes| {
        if name == "network/graph.json" {
            bytes.truncate(bytes.len() / 2);
        }
    });
    match LoadedPackage::from_bytes(cut.into(), &OpenOptions { verify: Verify::None, ..OpenOptions::default() }) {
        Err(PackageError::Json { entry, .. }) => assert_eq!(entry, "network/graph.json"),
        other => panic!("expected Json, got {:?}", other.map(|_| ())),
    }
}

#[test]
fn dangling_edges_and_undeclared_levels_degrade_to_warnings() {
    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph["edges"][0]["to"] = json!(424_242);
    fixture.graph["nodes"][0]["level_id"] = json!("level-mezzanine");
    let pkg = open(&fixture);
    assert_eq!(pkg.graph().edge_count(), 42);
    assert!(pkg.warnings().iter().any(|w| w.contains("endpoint missing")));
    assert!(pkg.warnings().iter().any(|w| w.contains("missing from manifest.floors")));
    let mezzanine = pkg.levels().index_of("level-mezzanine").expect("interned");
    assert!(!pkg.levels().get(mezzanine).in_manifest);
    assert!(pkg.floor_glb(mezzanine).is_err());
}

/// Two graph levels `manifest.floors` leaves out, and the IMDF levels that
/// name one of them (and a declared level, under another name).
fn graph_only_levels() -> Fixture {
    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph["nodes"][0]["level_id"] = json!("level-roof-0001");
    fixture.graph["nodes"][1]["level_id"] = json!("level-unnamed-0002");
    let level =
        |id: &str, properties: serde_json::Value| json!({ "type": "Feature", "id": id, "feature_type": "level", "geometry": null, "properties": properties });
    let levels = json!({ "type": "FeatureCollection", "features": [
        level("level-roof-0001", json!({ "ordinal": 9, "short_name": { "en": "RF", "ja": "RF" }, "name": { "en": "Roof", "ja": "屋上" } })),
        level("level-unnamed-0002", json!({ "ordinal": 10, "short_name": null, "name": { "en": "" } })),
        level("level-1f", json!({ "ordinal": 0, "short_name": { "en": "G" } })),
    ] });
    fixture.texts.push(("imdf/level.geojson".to_owned(), serde_json::to_vec(&levels).unwrap()));
    fixture
}

#[test]
fn graph_only_levels_take_their_imdf_names() {
    let pkg = open(&graph_only_levels());
    let levels = pkg.levels();
    let roof = levels.get(levels.index_of("level-roof-0001").expect("interned"));
    assert!(!roof.in_manifest);
    assert_eq!((roof.short_name.as_str(), roof.name.ja(), roof.name.en()), ("RF", "屋上", "Roof"));
    assert_eq!(levels.group_of(levels.index_of("level-roof-0001").unwrap()).short_name, "RF");
    // Without an IMDF name the id prefix stays; a declared level keeps the manifest's name.
    assert_eq!(levels.get(levels.index_of("level-unnamed-0002").unwrap()).short_name, "level-un");
    assert_eq!(levels.get(levels.index_of("level-1f").unwrap()).short_name, "1F");
    assert!(!pkg.warnings().iter().any(|w| w.contains("level.geojson")));

    // An unreadable level file costs the names, never the package.
    let mut broken = graph_only_levels();
    broken.texts.last_mut().unwrap().1 = b"{\"features\": [".to_vec();
    let pkg = open(&broken);
    assert_eq!(pkg.levels().get(pkg.levels().index_of("level-roof-0001").unwrap()).short_name, "level-ro");
    assert!(pkg.warnings().iter().any(|w| w.contains("imdf/level.geojson")));
}

/// Index verification hashes only what the loader parses. The level file is
/// parsed, so a byte flipped after the checksum was written must fail the open.
#[test]
fn a_tampered_level_file_fails_index_verification() {
    let bytes = graph_only_levels().build_with(|name, bytes| {
        if name == "imdf/level.geojson" {
            bytes[0] ^= 0xff;
        }
    });
    match LoadedPackage::from_bytes(bytes.into(), &OpenOptions { verify: Verify::Index, ..OpenOptions::default() }) {
        Err(PackageError::ChecksumMismatch { name, .. }) => assert_eq!(name, "imdf/level.geojson"),
        other => panic!("expected ChecksumMismatch, got {:?}", other.map(|_| ())),
    }
}

const LABELS: &str = "context/labels.geojson";
const LOGO: &str = "context/logos/00ff00ff00ff00ff.svg";

/// The demo station with two building labels, one of them with a logo.
fn labelled() -> Fixture {
    let mut fixture = demo_station(&DemoOptions::v1_1());
    let geo = knz_core::testkit::Geo::default();
    let point = |east, north, props: serde_json::Value| {
        let (lon, lat) = geo.lon_lat(east, north);
        json!({ "type": "Feature", "geometry": { "type": "Point", "coordinates": [lon, lat] }, "properties": props })
    };
    let labels = json!({ "type": "FeatureCollection", "features": [
        point(120.0, 0.0, json!({ "name_ja": "東ビル", "name_en": "East Building", "kind": "building", "source": "manual", "priority": 2000, "height_m": 30, "logo": LOGO })),
        point(-120.0, 0.0, json!({ "name_en": "West Building", "kind": "building", "source": "plateau", "priority": 1000 })),
    ]});
    fixture.manifest["entries"]["context_labels"] = json!(LABELS);
    fixture.texts.push((LABELS.to_owned(), serde_json::to_vec(&labels).unwrap()));
    fixture.texts.push((LOGO.to_owned(), b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".to_vec()));
    fixture
}

#[test]
fn building_labels_are_read_with_their_logos_and_fall_back_between_languages() {
    assert!(demo().building_labels().is_empty(), "no entry, no labels");
    let pkg = open(&labelled());
    let labels = pkg.building_labels();
    assert_eq!(labels.iter().map(|l| (l.name(true), l.name(false))).collect::<Vec<_>>(), [("東ビル", "East Building"), ("West Building", "West Building")]);
    assert_eq!((labels[0].height_m, labels[0].logo.as_deref(), labels[1].logo.as_deref()), (Some(30.0), Some(LOGO), None));
    assert!((labels[0].xy[0] - 120.0).abs() < 0.5 && labels[0].xy[1].abs() < 0.5, "{:?}", labels[0].xy);
    assert_eq!(&*pkg.label_logo(LOGO).expect("the logo"), b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>");
    // Only a path a label names is served.
    assert!(matches!(pkg.label_logo(LABELS), Err(PackageError::MissingEntry(_))));
}

/// The labels are parsed, so even an index-only reopen hashes them; a logo is
/// hashed when it is served, whatever the open verified.
#[test]
fn tampered_building_labels_or_logos_are_refused() {
    let flip = |target: &'static str| {
        move |name: &str, bytes: &mut Vec<u8>| {
            if name == target {
                *bytes.last_mut().unwrap() ^= 1;
            }
        }
    };
    let index = OpenOptions { verify: Verify::Index, ..OpenOptions::default() };
    match LoadedPackage::from_bytes(labelled().build_with(flip(LABELS)).into(), &index) {
        Err(PackageError::ChecksumMismatch { name, .. }) => assert_eq!(name, LABELS),
        other => panic!("expected ChecksumMismatch, got {:?}", other.map(|_| ())),
    }
    let pkg = LoadedPackage::from_bytes(labelled().build_with(flip(LOGO)).into(), &index).expect("index-only open");
    assert!(matches!(pkg.label_logo(LOGO), Err(PackageError::ChecksumMismatch { .. })));
    // An unreadable file costs the labels, never the package.
    let mut broken = labelled();
    broken.texts.iter_mut().find(|(name, _)| name == LABELS).unwrap().1 = b"{\"features\": [".to_vec();
    let pkg = open(&broken);
    assert!(pkg.building_labels().is_empty());
    assert!(pkg.warnings().iter().any(|w| w.contains(LABELS)), "{:?}", pkg.warnings());
    // A logo larger than the 256 KiB cap is refused when read.
    let mut oversized = labelled();
    oversized.texts.iter_mut().find(|(name, _)| name == LOGO).unwrap().1 = vec![b'x'; knz_core::package::context_labels::MAX_LOGO_BYTES as usize + 1];
    let pkg = open(&oversized);
    assert!(matches!(pkg.label_logo(LOGO), Err(PackageError::EntryTooLarge { .. })));
}

/// Rewrites an archive member by member, without touching the manifest.
/// Connectors nobody named keep working, and the package says so in a form
/// a host can act on: a server overlay has no id to report their outages by.
#[test]
fn connectors_without_an_identity_are_counted_and_stay_blockable() {
    assert_eq!(demo().graph().anonymous_connectors().edges, 0);
    assert!(!demo().warnings().iter().any(|w| w.contains("server overlay cannot target")));

    let mut fixture = demo_station(&DemoOptions::v1_1());
    let strip = |edge: &mut serde_json::Value| {
        for key in ["asset_id", "unit_id", "key"] {
            edge.as_object_mut().unwrap().remove(key);
        }
    };
    let mut anonymous_ids = Vec::new();
    for edge in fixture.graph["edges"].as_array_mut().unwrap() {
        // Elevator B, the north stairs and the fare gate lose every identifier…
        if [json!("ev-b"), json!("stairs-north"), json!("gate-central")].contains(&edge["asset_id"]) {
            strip(edge);
            anonymous_ids.push(edge["id"].as_u64().unwrap());
        }
        // …while the east stairs keep a unit id, which a server can still name.
        if edge["asset_id"] == json!("stairs-east") {
            edge.as_object_mut().unwrap().remove("asset_id");
        }
    }
    let pkg = open(&fixture);
    let graph = pkg.graph();
    let report = graph.anonymous_connectors();
    assert_eq!((report.edges, report.elevator_edges, report.assets), (3, 1, 3));
    let warning = pkg.warnings().iter().find(|w| w.contains("server overlay cannot target")).expect("a load warning");
    assert!(warning.starts_with("3 connector/fare-gate edge(s) (1 elevator) in 3 asset(s)"), "{warning}");
    assert_eq!(serde_json::to_value(report).unwrap(), json!({ "edges": 3, "elevator_edges": 1, "assets": 3 }));

    // Each keeps a stable-for-this-package fallback key a one-tap report can block.
    for id in &anonymous_ids {
        let key = format!("edge:{id}");
        let asset = graph.asset(graph.resolve_asset(&key).expect("fallback key resolves"));
        assert_eq!((&*asset.key, asset.authored, asset.anonymous), (key.as_str(), false, true));
    }
    let named = graph.asset(graph.resolve_asset("unit-stairs-east").unwrap());
    assert!(!named.authored && !named.anonymous);
    assert_eq!(graph.assets().iter().filter(|a| a.anonymous).count(), 3);
    let mut session = knz_core::session::NavSession::new(pkg.clone());
    assert!(session.block_asset(&format!("edge:{}", anonymous_ids[0])).is_some());

    // A v1.0 export names connectors by unit; its fare gate has no unit to go by.
    let v1_0 = demo_v1_0().graph().anonymous_connectors();
    assert_eq!((v1_0.edges, v1_0.elevator_edges, v1_0.assets), (1, 0, 1));
}

/// One anonymous shaft is one asset, however many segments it has.
#[test]
fn an_unnamed_elevator_shaft_is_one_anonymous_asset() {
    let mut fixture = demo_station(&DemoOptions::v1_0());
    for edge in fixture.graph["edges"].as_array_mut().unwrap() {
        if edge["connector"] == json!("elevator") && edge["unit_id"].as_str().is_some_and(|unit| unit.starts_with("unit-ev-a")) {
            edge.as_object_mut().unwrap().remove("unit_id");
        }
    }
    let pkg = open(&fixture);
    let report = pkg.graph().anonymous_connectors();
    assert_eq!((report.edges, report.elevator_edges, report.assets), (4, 3, 2), "three shaft segments and the fare gate");
    let shaft: Vec<_> = pkg.graph().assets().iter().filter(|a| a.anonymous && a.connector.is_some()).collect();
    assert_eq!(shaft.len(), 1);
    assert_eq!(pkg.graph().asset_edges(pkg.graph().resolve_asset(&shaft[0].key).unwrap()).len(), 3);
}

fn repack(sealed: &[u8], keep: impl Fn(&str) -> bool, extra_stored: &[(&str, &[u8])]) -> Vec<u8> {
    let archive = ArchiveIndex::parse(sealed, ZipLimits::default()).expect("sealed archive parses");
    let mut zip = ZipWriter::new().align_store(64);
    for entry in archive.entries().iter().filter(|e| keep(&e.name)) {
        let data = archive.read(sealed, &entry.name, u64::MAX).expect("member reads");
        zip.add(&entry.name, &data, if entry.method == Method::Stored { Compression::Store } else { Compression::Deflate });
    }
    for (name, data) in extra_stored {
        zip.add(name, data, Compression::Store);
    }
    zip.finish()
}

#[test]
fn a_package_missing_a_required_member_is_refused() {
    let sealed = demo_station(&DemoOptions::v1_1()).build();
    for member in ["network/graph.json", "network/poi_index.json", "manifest.json"] {
        let bytes = repack(&sealed, |name| name != member, &[]);
        match LoadedPackage::from_bytes(bytes.into(), &OpenOptions::default()) {
            Err(PackageError::MissingEntry(name)) => assert_eq!(name, member),
            other => panic!("{member}: expected MissingEntry, got {:?}", other.map(|_| ())),
        }
    }
}

// --------------------------------------------------------------- zero-copy

#[test]
fn stored_glbs_are_zero_copy_slices_of_the_backing_buffer() {
    let fixture = demo_station(&DemoOptions::v1_1());
    let bytes: Arc<[u8]> = fixture.build().into();
    let pkg = LoadedPackage::from_bytes(bytes.clone(), &OpenOptions::default()).expect("opens");
    assert!(!pkg.is_memory_mapped());
    // No copy on the way in either: the package holds the caller's allocation.
    assert_eq!(pkg.bytes().unwrap().as_ptr(), bytes.as_ptr());

    for (path, expected) in &fixture.blobs {
        let glb = pkg.glb(path).expect("glb");
        assert_eq!(glb.bytes, &expected[..], "{path}");
        assert!(within(&glb.bytes, pkg.bytes()), "{path} must alias the archive");
        assert_eq!(glb.file_offset, glb.bytes.as_ptr() as u64 - pkg.bytes().unwrap().as_ptr() as u64);
        assert!(glb.aligned && glb.file_offset % 64 == 0, "{path} at {}", glb.file_offset);
        assert_eq!(glb.declared_len as usize, expected.len());
    }
    assert!(within(&pkg.circulation_glb().expect("declared").expect("valid").bytes, pkg.bytes()));
    assert!(within(&pkg.context_glb().expect("declared").expect("valid").bytes, pkg.bytes()));

    // JSON is DEFLATE: readable, but there is no slice to hand out.
    assert!(matches!(pkg.stored("network/graph.json"), Err(PackageError::EntryNotStored { .. })));
    assert!(pkg.read_text_entry("imdf/manifest.json").expect("inflates").starts_with(b"{"));
    assert!(matches!(pkg.glb("3d/floors/9f.glb"), Err(PackageError::MissingEntry(_))));
}

#[test]
fn buildings_sharing_a_storey_share_one_floor_mesh() {
    let pkg = demo();
    let levels = pkg.levels();
    assert_eq!(levels.len(), 4);
    assert_eq!(levels.distinct_floor_glbs(), 3);

    let (main, annex) = (levels.index_of("level-1f").unwrap(), levels.index_of("level-1f-annex").unwrap());
    assert!(levels.same_floor(main, annex));
    assert_eq!(levels.canonical(annex), main);
    assert_eq!(levels.group_of(annex).members, [main, annex]);
    assert!(!levels.same_floor(main, levels.index_of("level-2f").unwrap()));

    let (a, b) = (pkg.floor_glb(main).unwrap(), pkg.floor_glb(annex).unwrap());
    assert_eq!(a.bytes.as_ptr(), b.bytes.as_ptr());
    assert_eq!(a.file_offset, b.file_offset);
    assert_eq!(pkg.floor_glb_range(main).unwrap(), pkg.floor_glb_range(annex).unwrap());
    assert_eq!((pkg.floor_glb_range(main).unwrap().file_offset, pkg.floor_glb_range(main).unwrap().len), (a.file_offset, a.bytes.len() as u64));
    assert_ne!(a.bytes.as_ptr(), pkg.floor_glb(levels.index_of("level-2f").unwrap()).unwrap().bytes.as_ptr());
}

#[test]
fn from_slice_copies_once_and_then_serves_slices() {
    let bytes = demo_station(&DemoOptions::v1_1()).build();
    let pkg = LoadedPackage::from_slice(&bytes, &OpenOptions::default()).expect("opens");
    assert!(within(&pkg.glb("3d/floors/1f.glb").unwrap().bytes, pkg.bytes()));
    assert_ne!(pkg.bytes().unwrap().as_ptr(), bytes.as_ptr());

    // An owned buffer is adopted as is.
    let address = bytes.as_ptr();
    let pkg = LoadedPackage::from_vec(bytes, &OpenOptions::default()).expect("opens");
    assert_eq!(pkg.bytes().unwrap().as_ptr(), address);
    assert!(within(&pkg.glb("3d/floors/1f.glb").unwrap().bytes, pkg.bytes()));
}

/// An archive the package cannot borrow, as a browser's JavaScript array is:
/// every read is a copy, and each is logged.
struct Remote {
    bytes: Vec<u8>,
    reads: std::sync::Mutex<Vec<(u64, usize)>>,
}

impl Remote {
    fn new(bytes: Vec<u8>) -> Arc<Self> {
        Arc::new(Self { bytes, reads: std::sync::Mutex::default() })
    }

    fn reads(&self) -> Vec<(u64, usize)> {
        std::mem::take(&mut *self.reads.lock().unwrap())
    }
}

/// What the package holds: the test keeps the other handle to read the log.
struct Handle(Arc<Remote>);

impl ArchiveSource for Handle {
    fn size(&self) -> u64 {
        self.0.bytes.len() as u64
    }

    fn read(&self, offset: u64, len: usize) -> std::io::Result<Vec<u8>> {
        self.0.reads.lock().unwrap().push((offset, len));
        Ok(self.0.bytes[offset as usize..offset as usize + len].to_vec())
    }
}

/// An archive of several pieces, of one exact piece, and with bytes no entry covers.
#[test]
fn the_archive_hash_is_that_of_every_byte() {
    const PIECE: usize = 256 << 10;
    let small = demo_station(&DemoOptions::v1_1()).build();
    for comment in [0, 1, PIECE.saturating_sub(small.len()), 40_000] {
        let comment = comment.min(usize::from(u16::MAX));
        let mut bytes = small.clone();
        let at = bytes.len() - 2;
        bytes[at..].copy_from_slice(&(comment as u16).to_le_bytes());
        bytes.resize(bytes.len() + comment, b'x');
        let expected = sha256_tag(&bytes).trim_start_matches("sha256:").to_owned();
        assert_eq!(LoadedPackage::from_slice(&bytes, &OpenOptions::default()).unwrap().archive_sha256().unwrap(), expected);
        let remote = Remote::new(bytes.clone());
        let pkg = LoadedPackage::from_source(Handle(remote.clone()), &OpenOptions::default()).unwrap();
        remote.reads();
        assert_eq!(pkg.archive_sha256().unwrap(), expected);
        let reads = remote.reads();
        assert_eq!(reads.iter().map(|&(_, len)| len).sum::<usize>(), bytes.len());
        assert!(reads.iter().all(|&(_, len)| len <= PIECE), "never the whole archive at once");
    }
}

#[test]
fn a_source_backed_package_copies_in_one_entry_at_a_time() {
    let fixture = demo_station(&DemoOptions::v1_1());
    let bytes = fixture.build();
    let resident = LoadedPackage::from_slice(&bytes, &OpenOptions::default()).expect("opens");
    let largest = resident.archive().entries().iter().map(|e| e.compressed_size as usize).max().unwrap();
    let mesh_payloads: Vec<(u64, usize)> =
        fixture.blobs.iter().map(|(path, _)| resident.archive().get(path).map(|e| (e.data_offset, e.compressed_size as usize)).unwrap()).collect();

    for verify in [Verify::Full, Verify::Index] {
        let remote = Remote::new(bytes.clone());
        let pkg = LoadedPackage::from_source(Handle(remote.clone()), &OpenOptions { verify, ..OpenOptions::default() }).expect("opens");
        let reads = remote.reads();
        assert!(reads.iter().all(|&(_, len)| len <= largest), "{verify:?}: no read is more than an entry");
        let meshes_read = mesh_payloads.iter().filter(|payload| reads.contains(payload)).count();
        // A full verify hashes every mesh, an entry at a time; an index open reads only their 12-byte headers.
        assert_eq!(meshes_read, if verify == Verify::Full { mesh_payloads.len() } else { 0 }, "{verify:?}");
        assert!(pkg.bytes().is_none() && !pkg.is_memory_mapped());
        assert_eq!(pkg.size(), bytes.len() as u64);
        assert_eq!(pkg.verification().content_hash, resident.verification().content_hash);
        assert_eq!(pkg.pois().len(), resident.pois().len());

        for (path, expected) in &fixture.blobs {
            let (glb, there) = (pkg.glb(path).expect("glb"), resident.glb(path).unwrap());
            assert!(matches!(glb.bytes, std::borrow::Cow::Owned(_)), "{path}: a copy, not a view");
            assert_eq!(glb.bytes, &expected[..], "{path}");
            assert_eq!((glb.file_offset, glb.aligned, glb.declared_len), (there.file_offset, there.aligned, there.declared_len));
            assert_eq!(remote.reads().last(), Some(&(there.file_offset, expected.len())), "{path}: read when asked for");
            // Its range takes the 12-byte header alone: nothing of the entry is copied.
            let range = pkg.glb_range(path).expect("range");
            let whole = GlbRange { file_offset: there.file_offset, len: expected.len() as u64, aligned: there.aligned, declared_len: there.declared_len };
            assert_eq!((range, resident.glb_range(path).unwrap()), (whole, whole), "{path}");
            assert_eq!(remote.reads(), [(there.file_offset, 12)], "{path}: the header only");
        }
        assert_eq!(pkg.read_text_entry("imdf/manifest.json").unwrap(), resident.read_text_entry("imdf/manifest.json").unwrap());
        assert_eq!(pkg.verify_full().expect("verifies").entries_hashed, resident.verify_full().unwrap().entries_hashed);
    }

    // A source shorter than it says, or that changed under the package, reads as truncated.
    let remote = Remote::new(bytes[..bytes.len() - 7].to_vec());
    assert_eq!(error_code(LoadedPackage::from_source(Handle(remote), &OpenOptions::default())), "not_a_zip");
    // One that reads short of what it claims to hold (a detached JavaScript buffer) is an error, not a panic.
    struct Shrunk(Vec<u8>);
    impl ArchiveSource for Shrunk {
        fn size(&self) -> u64 {
            self.0.len() as u64 + 64
        }
        fn read(&self, offset: u64, len: usize) -> std::io::Result<Vec<u8>> {
            Ok(self.0.get(offset as usize..).map_or(&[][..], |rest| &rest[..len.min(rest.len())]).to_vec())
        }
    }
    assert_eq!(error_code(LoadedPackage::from_source(Shrunk(bytes.clone()), &OpenOptions::default())), "truncated");
    let mut tampered = bytes.clone();
    let (at, _) = mesh_payloads[0];
    tampered[at as usize + 30] ^= 0xff;
    assert_eq!(error_code(LoadedPackage::from_source(Handle(Remote::new(tampered)), &OpenOptions::default())), "checksum_mismatch");
}

#[cfg(feature = "mmap")]
#[test]
fn mmap_backed_package_serves_slices_of_the_mapping() {
    let bytes = demo_station(&DemoOptions::v1_1()).build();
    let path = std::env::temp_dir().join(format!("knz-core-test-{}-{:p}.knznav", std::process::id(), &bytes));
    std::fs::write(&path, &bytes).expect("write fixture");
    let opened = LoadedPackage::open_mmap(&path, &OpenOptions::default());
    std::fs::remove_file(&path).expect("remove fixture");
    let pkg = opened.expect("opens");

    assert!(pkg.is_memory_mapped());
    assert_eq!(pkg.bytes(), Some(&bytes[..]));
    let glb = pkg.glb("3d/circulation.glb").expect("glb");
    assert!(within(&glb.bytes, pkg.bytes()));
    assert_eq!(glb.bytes, &bytes[glb.file_offset as usize..glb.file_offset as usize + glb.bytes.len()]);

    assert!(matches!(LoadedPackage::open_mmap(&path, &OpenOptions::default()), Err(PackageError::Io(_))));
}

#[test]
fn invalid_glb_is_rejected_at_open() {
    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.blobs[1].1[0..4].copy_from_slice(b"NOPE");
    assert_eq!(error_code(try_open(&fixture, &OpenOptions::default())), "invalid_glb");

    let mut truncated = demo_station(&DemoOptions::v1_1());
    truncated.blobs[2].1.truncate(100);
    assert_eq!(error_code(try_open(&truncated, &OpenOptions::default())), "invalid_glb");

    // A missing mesh costs rendering, not navigation.
    let mut missing = demo_station(&DemoOptions::v1_1());
    missing.blobs.retain(|(name, _)| name != "3d/floors/b1f.glb");
    let pkg = open(&missing);
    assert!(pkg.warnings().iter().any(|w| w.contains("mesh missing")));
    assert!(pkg.floor_glb(pkg.levels().index_of("level-b1f").unwrap()).is_err());
}

// --------------------------------------------------------------- alignment

#[test]
fn v1_1_requires_64_byte_store_alignment() {
    let unaligned = demo_station(&DemoOptions { align_store: false, ..DemoOptions::v1_1() });
    match try_open(&unaligned, &OpenOptions::default()) {
        Err(PackageError::Misaligned { name, payload_offset }) => {
            assert!(name.ends_with(".glb"));
            assert_ne!(payload_offset % 64, 0);
        }
        other => panic!("expected Misaligned, got {:?}", other.map(|_| ())),
    }

    let lenient = OpenOptions { alignment: AlignmentPolicy::ReportOnly, ..OpenOptions::default() };
    let pkg = try_open(&unaligned, &lenient).expect("report-only opens");
    assert_eq!(pkg.alignment().aligned_entries, 0);
    assert_eq!(pkg.alignment().misaligned.len(), 5);
    assert!(!pkg.glb("3d/floors/1f.glb").unwrap().aligned);
    assert!(pkg.warnings().iter().any(|w| w.contains("64-byte")));
}

// --------------------------------------------------------------- integrity

#[test]
fn tampered_members_fail_verification() {
    let fixture = demo_station(&DemoOptions::v1_1());
    let flip_last = |target: &'static str| {
        move |name: &str, bytes: &mut Vec<u8>| {
            if name == target {
                *bytes.last_mut().unwrap() ^= 1;
            }
        }
    };
    let open_with = |bytes: Vec<u8>, verify| LoadedPackage::from_bytes(bytes.into(), &OpenOptions { verify, ..OpenOptions::default() });

    // A flipped mesh byte: caught by a full pass, invisible to an index-only reopen.
    let mesh = fixture.build_with(flip_last("3d/floors/2f.glb"));
    match open_with(mesh.clone(), Verify::Full) {
        Err(PackageError::ChecksumMismatch { name, expected, actual }) => {
            assert_eq!(name, "3d/floors/2f.glb");
            assert_ne!(expected, actual);
        }
        other => panic!("expected ChecksumMismatch, got {:?}", other.map(|_| ())),
    }
    let reopened = open_with(mesh.clone(), Verify::Index).expect("index-only reopen");
    assert_eq!(reopened.verification().content_hash, ContentHashCheck::Verified);
    assert!(reopened.verification().entries_hashed < 5);
    assert!(matches!(reopened.verify_full(), Err(PackageError::ChecksumMismatch { .. })));
    assert!(open_with(mesh, Verify::None).is_ok());

    // The graph is parsed, so even an index-only reopen hashes it.
    let graph = fixture.build_with(|name, bytes| {
        if name == "network/graph.json" {
            let at = bytes.windows(8).position(|w| w == b"\"cost_m\"").expect("cost field") + 9;
            bytes[at] = if bytes[at] == b'9' { b'8' } else { b'9' };
        }
    });
    for verify in [Verify::Full, Verify::Index] {
        assert!(matches!(open_with(graph.clone(), verify), Err(PackageError::ChecksumMismatch { .. })), "{verify:?}");
    }
    let unchecked = open_with(graph, Verify::None).expect("structural checks only");
    assert_eq!(unchecked.verification().content_hash, ContentHashCheck::NotChecked);
}

#[test]
fn content_hash_binds_the_checksum_table() {
    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.write_content_hash = false;
    fixture.manifest["content_hash"] = json!(format!("sha256:{}", "0".repeat(64)));
    for verify in [Verify::Full, Verify::Index] {
        let result = LoadedPackage::from_bytes(fixture.build().into(), &OpenOptions { verify, ..OpenOptions::default() });
        assert!(matches!(result, Err(PackageError::ContentHashMismatch { .. })), "{verify:?}");
    }

    let healthy = demo();
    let report = healthy.verify_full().expect("verifies");
    assert_eq!(report.content_hash, ContentHashCheck::Verified);
    assert_eq!(report.entries_hashed, 9);
    assert_eq!(healthy.manifest().content_hash.as_deref(), Some(knz_core::package::content_hash_of(&healthy.manifest().checksums).as_str()));
}

#[test]
fn members_outside_the_checksum_table_fail_full_verification() {
    let fixture = demo_station(&DemoOptions::v1_1());
    let extra = fake_glb(128, 9);
    // Appended after the manifest was sealed, so the table does not list it.
    let bytes = repack(&fixture.build(), |_| true, &[("3d/extra.glb", &extra)]);
    match LoadedPackage::from_bytes(bytes.clone().into(), &OpenOptions::default()) {
        Err(PackageError::UnlistedEntries { names }) => assert_eq!(names, ["3d/extra.glb"]),
        other => panic!("expected UnlistedEntries, got {:?}", other.map(|_| ())),
    }
    // An index-only open does not hash the archive, so it cannot see the
    // member; a later full pass does.
    let pkg = LoadedPackage::from_bytes(bytes.into(), &OpenOptions { verify: Verify::Index, ..OpenOptions::default() }).expect("index-only open");
    assert!(matches!(pkg.verify_full(), Err(PackageError::UnlistedEntries { .. })));
}

#[test]
fn a_referenced_member_without_a_checksum_row_fails_verification() {
    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.write_checksums = false;
    fixture.write_content_hash = false;
    let sealed = demo_station(&DemoOptions::v1_1()).build();
    let manifest: serde_json::Value =
        serde_json::from_slice(&LoadedPackage::from_bytes(sealed.into(), &OpenOptions::default()).unwrap().read_text_entry("manifest.json").unwrap()).unwrap();
    // The exporter forgot the floor mesh's row and hashed the table without it.
    let mut checksums = manifest["checksums"].as_object().unwrap().clone();
    checksums.remove("3d/floors/2f.glb").expect("the floor mesh is checksummed");
    let table: std::collections::BTreeMap<String, String> = checksums.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap().to_owned())).collect();
    fixture.manifest["checksums"] = json!(table);
    fixture.manifest["content_hash"] = json!(knz_core::package::content_hash_of(&table));

    for verify in [Verify::Full, Verify::Index] {
        match try_open(&fixture, &OpenOptions { verify, ..OpenOptions::default() }) {
            Err(PackageError::UnchecksummedEntry { name }) => assert_eq!(name, "3d/floors/2f.glb", "{verify:?}"),
            other => panic!("{verify:?}: expected UnchecksummedEntry, got {:?}", other.map(|_| ())),
        }
    }
    // Structural checks only: the package opens and claims nothing.
    let unchecked = try_open(&fixture, &OpenOptions { verify: Verify::None, ..OpenOptions::default() }).expect("opens unverified");
    assert_eq!(unchecked.verification().content_hash, ContentHashCheck::NotChecked);
    assert!(matches!(unchecked.verify_full(), Err(PackageError::UnchecksummedEntry { .. })));
}

#[test]
fn v1_2_manifest_entries_are_parsed_and_validated() {
    let v1_2 = |edit: &dyn Fn(&mut serde_json::Value)| {
        let mut fixture = demo_station(&DemoOptions::v1_1());
        fixture.manifest["schema_version"] = json!("1.2");
        fixture.manifest["entries"]["circulation_spec"] = json!("3d/circulation_spec.json");
        fixture.manifest["entries"]["connector_views"] = json!("3d/connector_views.json");
        fixture.manifest["entries"]["circulation_fallback_glb"] = json!("3d/circulation_fallback.glb");
        fixture.manifest["entries"]["prop_instances"] = json!("3d/instances.json");
        fixture.manifest["asset_catalog_version"] = json!("stanavi-props-v1");
        fixture.manifest["mesh_encoding"] = json!({ "quantized": true, "meshopt_compression": true, "index_16bit_chunks": true, "vertex_stride_bytes": 20 });
        edit(&mut fixture.manifest);
        try_open(&fixture, &OpenOptions { verify: Verify::None, ..OpenOptions::default() })
    };

    let pkg = v1_2(&|_| {}).expect("v1.2 opens");
    let manifest = pkg.manifest();
    assert_eq!(manifest.entries.circulation_spec.as_deref(), Some("3d/circulation_spec.json"));
    assert_eq!(manifest.entries.connector_views.as_deref(), Some("3d/connector_views.json"));
    assert_eq!(manifest.entries.circulation_fallback_glb.as_deref(), Some("3d/circulation_fallback.glb"));
    assert_eq!(manifest.entries.prop_instances.as_deref(), Some("3d/instances.json"));
    assert_eq!(manifest.asset_catalog_version.as_deref(), Some("stanavi-props-v1"));
    let encoding = manifest.mesh_encoding.expect("mesh_encoding");
    assert_eq!((encoding.quantized, encoding.vertex_stride_bytes), (Some(true), Some(20)));
    assert!(manifest.referenced_paths().contains(&"3d/instances.json"));
    assert!(manifest.referenced_paths().contains(&"3d/connector_views.json"));

    for (edit, why) in [
        ((|m: &mut serde_json::Value| drop(m.as_object_mut().unwrap().remove("asset_catalog_version"))) as fn(&mut serde_json::Value), "asset_catalog_version"),
        (|m| m["asset_catalog_version"] = json!("Props V1"), "asset_catalog_version"),
        (|m| m["entries"]["circulation_spec"] = json!(""), "circulation_spec"),
        (|m| m["entries"]["connector_views"] = json!(""), "connector_views"),
        (|m| m["mesh_encoding"]["vertex_stride_bytes"] = json!(18), "vertex_stride_bytes"),
    ] {
        match v1_2(&edit) {
            Err(PackageError::Schema { entry, message }) => assert!(entry == "manifest.json" && message.contains(why), "{why}: {message}"),
            other => panic!("{why}: expected a schema error, got {:?}", other.map(|_| ())),
        }
    }
    // Without prop placements the catalog version is optional.
    let mut no_props = demo_station(&DemoOptions::v1_1());
    no_props.manifest["entries"]["circulation_spec"] = json!("3d/circulation_spec.json");
    assert!(try_open(&no_props, &OpenOptions { verify: Verify::None, ..OpenOptions::default() }).unwrap().manifest().asset_catalog_version.is_none());
}

// ---------------------------------------------------------- zip hardening

fn raw(name: &str, data: &[u8]) -> RawEntry {
    RawEntry {
        name: name.as_bytes().to_vec(),
        local_name: None,
        method: 0,
        flags: 0,
        payload: data.to_vec(),
        declared_uncompressed: data.len() as u64,
        crc32: crc32fast_hash(data),
    }
}

fn crc32fast_hash(data: &[u8]) -> u32 {
    // CRC-32 (IEEE), bitwise; the test crate does not depend on crc32fast.
    let mut crc = !0u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (!(crc & 1)).wrapping_add(1));
        }
    }
    !crc
}

fn parse(bytes: &[u8]) -> Result<ArchiveIndex, PackageError> {
    ArchiveIndex::parse(bytes, ZipLimits::default())
}

fn parse_code(bytes: &[u8]) -> &'static str {
    parse(bytes).map_or_else(|e| e.code(), |_| "ok")
}

#[test]
fn unsafe_entry_names_are_rejected() {
    for name in ["../evil.json", "a/../../evil", "/etc/passwd", "C:/evil", "a\\..\\evil", "./a", "a//b", ".."] {
        let mut zip = ZipWriter::new();
        zip.add("manifest.json", b"{}", Compression::Deflate);
        zip.add_raw(raw(name, b"payload"));
        match parse(&zip.finish()) {
            Err(PackageError::UnsafePath { name: reported, .. }) => assert_eq!(reported, name),
            other => panic!("{name:?}: expected UnsafePath, got {:?}", other.map(|_| ())),
        }
    }
    let mut zip = ZipWriter::new();
    zip.add_raw(RawEntry { name: vec![b'a', 0xFF, 0xFE], ..raw("x", b"") });
    assert_eq!(parse_code(&zip.finish()), "unsafe_path");
    let mut zip = ZipWriter::new();
    zip.add_raw(raw("a\0b", b""));
    assert_eq!(parse_code(&zip.finish()), "unsafe_path");
}

#[test]
fn duplicate_and_overlapping_entries_are_rejected() {
    let mut zip = ZipWriter::new();
    zip.add("a.json", b"one", Compression::Store);
    zip.add("a.json", b"two", Compression::Store);
    assert_eq!(parse_code(&zip.finish()), "duplicate_entry");

    // An entry whose local header lives inside another entry's payload:
    // the classic overlapping-file bomb.
    let inner = {
        let mut nested = ZipWriter::new();
        nested.add("b.bin", &[7u8; 64], Compression::Store);
        let bytes = nested.finish();
        bytes[..30 + 5 + 64].to_vec()
    };
    let mut zip = ZipWriter::new();
    zip.add("a.bin", &inner, Compression::Store);
    zip.add("b.bin", &[7u8; 64], Compression::Store);
    zip.redirect(1, 30 + 5);
    match parse(&zip.finish()) {
        Err(PackageError::OverlappingEntries { a, b }) => assert_eq!((a.as_str(), b.as_str()), ("a.bin", "b.bin")),
        other => panic!("expected OverlappingEntries, got {:?}", other.map(|_| ())),
    }

    // A central record whose local header names another file.
    let mut zip = ZipWriter::new();
    zip.add("a.bin", b"aaaa", Compression::Store);
    zip.add("b.bin", b"bbbb", Compression::Store);
    zip.redirect(1, 0);
    assert_eq!(parse_code(&zip.finish()), "unsupported_zip");
}

#[test]
fn zip_bombs_are_capped() {
    // Honest header, over the per-entry cap: refused before inflating a byte.
    let megabyte = vec![0u8; 1 << 20];
    let mut zip = ZipWriter::new();
    zip.add("manifest.json", &megabyte, Compression::Deflate);
    let bytes = zip.finish();
    assert!(bytes.len() < 4_096, "fixture should be a tiny archive");
    let archive = parse(&bytes).expect("structure is fine");
    match archive.read(&bytes, "manifest.json", 64 << 10) {
        Err(PackageError::EntryTooLarge { size, limit, .. }) => assert_eq!((size, limit), (1 << 20, 64 << 10)),
        other => panic!("expected EntryTooLarge, got {:?}", other.map(|_| ())),
    }
    let tight = OpenOptions { max_json_bytes: 64 << 10, ..OpenOptions::default() };
    assert_eq!(error_code(LoadedPackage::from_bytes(bytes.clone().into(), &tight)), "entry_too_large");

    // Lying header: declares 10 bytes, inflates to a megabyte.
    let mut zip = ZipWriter::new();
    zip.add_raw(RawEntry { method: 8, payload: miniz_deflate(&megabyte), declared_uncompressed: 10, ..raw("manifest.json", &megabyte) });
    let bytes = zip.finish();
    let archive = parse(&bytes).expect("structure is fine");
    assert!(matches!(archive.read(&bytes, "manifest.json", u64::MAX), Err(PackageError::EntryTooLarge { .. })));

    // Declared sizes are summed across the archive.
    let mut zip = ZipWriter::new();
    for i in 0..8 {
        zip.add(&format!("part-{i}.json"), &megabyte, Compression::Deflate);
    }
    let bytes = zip.finish();
    let limits = ZipLimits { max_inflated_total: 4 << 20, ..ZipLimits::default() };
    assert!(matches!(ArchiveIndex::parse(&bytes, limits), Err(PackageError::TotalSizeExceeded { .. })));
    let limits = ZipLimits { max_inflated_entry: 1 << 19, ..ZipLimits::default() };
    assert!(matches!(ArchiveIndex::parse(&bytes, limits), Err(PackageError::EntryTooLarge { .. })));

    // An entry count no real package has.
    let mut zip = ZipWriter::new();
    zip.add("manifest.json", b"{}", Compression::Deflate);
    assert_eq!(parse_code(&zip.finish_declaring(60_000)), "too_many_entries");
}

fn miniz_deflate(data: &[u8]) -> Vec<u8> {
    // Reuse the fixture writer's compressor: build a one-entry archive and lift its payload.
    let mut zip = ZipWriter::new();
    zip.add("x", data, Compression::Deflate);
    let bytes = zip.finish();
    let archive = parse(&bytes).unwrap();
    let entry = archive.get("x").unwrap();
    bytes[entry.data_offset as usize..(entry.data_offset + entry.compressed_size) as usize].to_vec()
}

#[test]
fn corrupt_and_unsupported_archives_are_typed() {
    assert_eq!(parse_code(b""), "not_a_zip");
    assert_eq!(parse_code(&[0x42; 4_096]), "not_a_zip");

    let good = demo_station(&DemoOptions::v1_1()).build();
    assert_eq!(parse_code(&good), "ok");
    assert_eq!(parse_code(&good[..good.len() - 7]), "not_a_zip");
    assert_eq!(parse_code(&good[200..]), "truncated");

    // Bad CRC on a member the loader reads.
    let mut zip = ZipWriter::new();
    zip.add_raw(RawEntry { crc32: 0xDEAD_BEEF, ..raw("manifest.json", b"{}") });
    let bytes = zip.finish();
    assert!(matches!(parse(&bytes).unwrap().read(&bytes, "manifest.json", 1 << 20), Err(PackageError::CrcMismatch { .. })));

    // Garbage where a DEFLATE stream should be.
    let mut zip = ZipWriter::new();
    zip.add_raw(RawEntry { method: 8, declared_uncompressed: 64, ..raw("manifest.json", &[0xFF; 32]) });
    let bytes = zip.finish();
    assert!(matches!(parse(&bytes).unwrap().read(&bytes, "manifest.json", 1 << 20), Err(PackageError::Inflate { .. })));

    let mut zip = ZipWriter::new();
    zip.add_raw(RawEntry { flags: 1, ..raw("secret.json", b"{}") });
    assert_eq!(parse_code(&zip.finish()), "unsupported_zip");
    let mut zip = ZipWriter::new();
    zip.add_raw(RawEntry { method: 12, ..raw("bzip.json", b"{}") });
    assert_eq!(parse_code(&zip.finish()), "unsupported_zip");

    // A STORE entry cannot differ in size from its payload.
    let mut zip = ZipWriter::new();
    zip.add_raw(RawEntry { declared_uncompressed: 1 << 30, ..raw("big.bin", b"tiny") });
    assert_eq!(parse_code(&zip.finish()), "entry_out_of_bounds");

    // A header offset past the end of the file.
    let mut zip = ZipWriter::new();
    zip.add("a.bin", b"aaaa", Compression::Store);
    zip.redirect(0, 1 << 20);
    assert_eq!(parse_code(&zip.finish()), "entry_out_of_bounds");

    assert_eq!(error_code(LoadedPackage::from_slice(b"not a package", &OpenOptions::default())), "not_a_zip");
    let mut zip = ZipWriter::new();
    zip.add("readme.txt", b"hello", Compression::Store);
    assert_eq!(error_code(LoadedPackage::from_slice(&zip.finish(), &OpenOptions::default())), "missing_entry");
}

#[test]
fn zip64_archives_are_supported() {
    let mut zip = ZipWriter::new().align_store(64);
    zip.add("manifest.json", br#"{"k":"v"}"#, Compression::Deflate);
    zip.add("3d/a.glb", &fake_glb(300, 1), Compression::Store);
    let bytes = zip.finish_zip64();
    let archive = parse(&bytes).expect("zip64 parses");
    assert_eq!(archive.entries().len(), 2);
    assert_eq!(&*archive.read(&bytes, "manifest.json", 1 << 20).unwrap(), br#"{"k":"v"}"#);
    let glb = archive.get("3d/a.glb").unwrap();
    assert!(glb.is_store_aligned());
    assert_eq!(archive.stored(&bytes, "3d/a.glb").unwrap(), &fake_glb(300, 1)[..]);
}

// ---------------------------------------------------------------- snapping

#[test]
fn snapping_by_frame_coordinates_and_by_wgs84() {
    let pkg = demo();
    let levels = pkg.levels();
    let (f1, annex, f2) = (levels.index_of("level-1f").unwrap(), levels.index_of("level-1f-annex").unwrap(), levels.index_of("level-2f").unwrap());

    let snap = pkg.snap_xy(41.0, 1.5, f1, LevelScope::Floor, 10.0).expect("snaps");
    assert_eq!(pkg.graph().node_id(snap.node), 102);
    assert!((snap.distance_m - (1.0f32 + 1.5 * 1.5).sqrt()).abs() < 0.05);
    // Same position, one storey up.
    assert_eq!(pkg.graph().node_id(pkg.snap_xy(41.0, 1.5, f2, LevelScope::Floor, 10.0).unwrap().node), 202);

    // The annex shares the storey: a fix reported on the annex level can snap
    // to the main concourse, unless the caller asks for that exact level.
    assert_eq!(pkg.graph().node_id(pkg.snap_xy(79.0, 0.0, annex, LevelScope::Floor, 30.0).unwrap().node), 104);
    assert_eq!(pkg.graph().node_id(pkg.snap_xy(79.0, 0.0, annex, LevelScope::Exact, 30.0).unwrap().node), 150);

    assert!(pkg.snap_xy(500.0, 500.0, f1, LevelScope::Floor, 25.0).is_none());
    assert!(pkg.snap_xy(f32::NAN, 0.0, f1, LevelScope::Floor, 25.0).is_none());

    let [lon, lat] = pkg.graph().node_lon_lat(node(&pkg, 241));
    let snap = pkg.snap_lon_lat(lon + 1e-6, lat, f2, LevelScope::Floor, 5.0).expect("snaps");
    assert_eq!(pkg.graph().node_id(snap.node), 241);
    assert!(snap.distance_m < 0.2);

    // Every node snaps to itself.
    for index in 0..pkg.graph().node_count() as u32 {
        let [x, y, _] = pkg.graph().node_xyz(index);
        let snap = pkg.snap_xy(x, y, pkg.graph().node_level(index), LevelScope::Exact, 1.0).expect("self snap");
        assert!(snap.distance_m < 1e-3);
    }
}

#[test]
fn via_z_sanitization_drops_elevator_via_and_interpolates_out_of_range_non_elevator_via() {
    // 1. Valid mid-landing stairs & valid curved horizontal walkway stay untouched with no warnings.
    let mut clean = demo_station(&DemoOptions::v1_1());
    let anchor_lon = clean.manifest["anchor"]["lon"].as_f64().unwrap();
    let anchor_lat = clean.manifest["anchor"]["lat"].as_f64().unwrap();
    let mut stair_id = None;
    let mut walk_2f_id = None;
    let clean_nodes = clean.graph["nodes"].clone();
    let find_clean_node = |id: u64| clean_nodes.as_array().unwrap().iter().find(|n| n["id"] == json!(id)).unwrap();
    for edge in clean.graph["edges"].as_array_mut().unwrap() {
        if edge["connector"] == json!("stairs") && stair_id.is_none() {
            let from = edge["from"].as_u64().unwrap();
            let to = edge["to"].as_u64().unwrap();
            let nf = find_clean_node(from);
            let nt = find_clean_node(to);
            let mid_lon = 0.5 * (nf["lon"].as_f64().unwrap() + nt["lon"].as_f64().unwrap());
            let mid_lat = 0.5 * (nf["lat"].as_f64().unwrap() + nt["lat"].as_f64().unwrap());
            let mid_z = 0.5 * (nf["z_m"].as_f64().unwrap() + nt["z_m"].as_f64().unwrap());
            edge["via"] = json!([[mid_lon, mid_lat, mid_z]]);
            stair_id = Some((from as u32, to as u32, mid_z as f32));
        } else if edge["connector"].is_null() && walk_2f_id.is_none() {
            let from = edge["from"].as_u64().unwrap();
            let to = edge["to"].as_u64().unwrap();
            let nf = find_clean_node(from);
            let nt = find_clean_node(to);
            if nf["level_id"] == json!("level-2f") && nt["level_id"] == json!("level-2f") {
                let mid_lon = 0.5 * (nf["lon"].as_f64().unwrap() + nt["lon"].as_f64().unwrap()) + 1e-5;
                let mid_lat = 0.5 * (nf["lat"].as_f64().unwrap() + nt["lat"].as_f64().unwrap());
                let z = nf["z_m"].as_f64().unwrap();
                edge["via"] = json!([[mid_lon, mid_lat, z]]);
                walk_2f_id = Some((from as u32, to as u32, z as f32));
            }
        }
    }
    let clean_pkg = open(&clean);
    assert!(!clean_pkg.warnings().iter().any(|w| w.contains("via")), "{:?}", clean_pkg.warnings());
    let (sf, st, sz) = stair_id.expect("stair edge");
    let stair_e = common::edge_between(&clean_pkg, sf, st);
    let stair_via = clean_pkg.graph().edge_via_xyz(stair_e);
    assert_eq!(stair_via.len(), 1);
    assert!((stair_via[0][2] - sz).abs() < 1e-3, "valid mid-landing stair untouched: {:?}", stair_via);
    let (wf, wt, wz) = walk_2f_id.expect("2f walk edge");
    let walk_via = clean_pkg.graph().edge_via_xyz(common::edge_between(&clean_pkg, wf, wt));
    assert_eq!(walk_via.len(), 1);
    assert!((walk_via[0][2] - wz).abs() < 1e-3, "valid curved walkway untouched: {:?}", walk_via);

    // 2. Bogus via on vertical elevator is dropped; bogus out-of-range Z on stair & 2F walkway is interpolated.
    let mut dirty = demo_station(&DemoOptions::v1_1());
    let mut elev_pair = None;
    let mut stair_pair = None;
    let mut walk_pair = None;
    let nodes = dirty.graph["nodes"].clone();
    let find_node = |id: u64| nodes.as_array().unwrap().iter().find(|n| n["id"] == json!(id)).unwrap();
    for edge in dirty.graph["edges"].as_array_mut().unwrap() {
        let from = edge["from"].as_u64().unwrap();
        let to = edge["to"].as_u64().unwrap();
        let nf = find_node(from);
        let nt = find_node(to);
        let (fl, fa, fz) = (nf["lon"].as_f64().unwrap(), nf["lat"].as_f64().unwrap(), nf["z_m"].as_f64().unwrap());
        let (tl, ta, tz) = (nt["lon"].as_f64().unwrap(), nt["lat"].as_f64().unwrap(), nt["z_m"].as_f64().unwrap());
        if edge["connector"] == json!("elevator") && (tz - fz).abs() > 0.5 && elev_pair.is_none() {
            // Bogus placeholder via at z = 0.0 (or well outside endpoints).
            edge["via"] = json!([[fl, fa, 25.0]]);
            elev_pair = Some((from as u32, to as u32));
        } else if edge["connector"] == json!("stairs") && (tz - fz).abs() > 0.5 && stair_pair.is_none() {
            // Quarter-way horizontally, but with bogus Z way above both endpoints.
            let q_lon = fl + (tl - fl) * 0.25;
            let q_lat = fa + (ta - fa) * 0.25;
            edge["via"] = json!([[q_lon, q_lat, fz.max(tz) + 12.0]]);
            stair_pair = Some((from as u32, to as u32, fz as f32, tz as f32));
        } else if edge["connector"].is_null() && nf["level_id"] == json!("level-2f") && nt["level_id"] == json!("level-2f") && walk_pair.is_none() {
            // Curved 2F walkway with unauthored z = 0.0 placeholder.
            let mid_lon = 0.5 * (fl + tl) + 2e-5;
            let mid_lat = 0.5 * (fa + ta);
            edge["via"] = json!([[mid_lon, mid_lat, 0.0]]);
            walk_pair = Some((from as u32, to as u32, fz as f32));
        }
    }
    let dirty_pkg = open(&dirty);
    let g = dirty_pkg.graph();
    assert!(dirty_pkg.warnings().iter().any(|w| w.contains("vertical elevator edge(s) had intermediate via waypoints dropped")), "{:?}", dirty_pkg.warnings());
    assert!(dirty_pkg.warnings().iter().any(|w| w.contains("edge(s) had out-of-range via Z coordinates interpolated")), "{:?}", dirty_pkg.warnings());

    let (ef, et) = elev_pair.expect("elevator edge");
    let elev_e = common::edge_between(&dirty_pkg, ef, et);
    assert!(g.edge_via_xyz(elev_e).is_empty(), "vertical elevator via must be dropped");
    let a = g.node_xyz(node(&dirty_pkg, ef));
    let b = g.node_xyz(node(&dirty_pkg, et));
    let straight = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2)).sqrt();
    assert!((g.edge(elev_e).geom_len_m - straight).abs() < 1e-3, "elevator geom_len_m must match straight shaft");

    let (sf, st, fz, tz) = stair_pair.expect("stair edge");
    let stair_e = common::edge_between(&dirty_pkg, sf, st);
    let svia = g.edge_via_xyz(stair_e);
    assert_eq!(svia.len(), 1);
    let expected_z = fz + (tz - fz) * 0.25;
    assert!((svia[0][2] - expected_z).abs() < 0.05, "stair via Z should interpolate by 2D distance: got {}, want {expected_z}", svia[0][2]);

    let (wf, wt, wz) = walk_pair.expect("walk edge");
    let wvia = g.edge_via_xyz(common::edge_between(&dirty_pkg, wf, wt));
    assert_eq!(wvia.len(), 1);
    assert!((wvia[0][2] - wz).abs() < 1e-3, "2F curved walkway via Z should snap to floor z={wz}, got {}", wvia[0][2]);

    // 3. Invalid non-finite/out-of-range elevator via coordinates still fail schema validation.
    let mut bad = demo_station(&DemoOptions::v1_1());
    for edge in bad.graph["edges"].as_array_mut().unwrap() {
        if edge["connector"] == json!("elevator") {
            edge["via"] = json!([[anchor_lon + 400.0, anchor_lat, 0.0]]);
            break;
        }
    }
    assert_eq!(error_code(try_open(&bad, &OpenOptions { verify: Verify::None, ..OpenOptions::default() })), "schema_violation");
}

#[test]
fn locker_bays_are_counted_per_unit_from_prop_instances() {
    let bay = |catalog: &str, unit: Option<&str>| {
        let mut instance = json!({ "catalog_id": catalog, "floor_ordinal": 0, "level_id": "L1", "position": [0.0, 0.0, 0.0], "yaw_rad": 0.0 });
        if let Some(unit) = unit {
            instance["unit_id"] = json!(unit);
        }
        instance
    };
    let instances = json!({
        "schema_version": 1,
        "asset_catalog_version": "stanavi-props-v1",
        "coordinate_frame": "gltf_y_up_m",
        "instances": [
            bay("coin_locker_bay_s", Some("unit-lockers")),
            bay("coin_locker_bay_s", Some("unit-lockers")),
            bay("coin_locker_bay_s", Some("unit-lockers")),
            bay("coin_locker_bay_l", Some("unit-lockers")),
            // Not bays, or not in the locker's unit: never counted for it.
            bay("coin_locker_kiosk", Some("unit-lockers")),
            bay("bench", Some("unit-lockers")),
            bay("coin_locker_bay_m", Some("unit-elsewhere")),
            bay("coin_locker_bay_m", None),
            // Bays in the ATM's unit: an ATM is not a locker.
            bay("coin_locker_bay_s", Some("unit-atm")),
        ],
    });
    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.manifest["schema_version"] = json!("1.2");
    fixture.manifest["entries"]["prop_instances"] = json!("3d/instances.json");
    fixture.manifest["asset_catalog_version"] = json!("stanavi-props-v1");
    fixture.texts.push(("3d/instances.json".to_owned(), serde_json::to_vec(&instances).unwrap()));
    for poi in fixture.pois["pois"].as_array_mut().unwrap() {
        match poi["poi_id"].as_str() {
            Some("poi-locker") => poi["unit_id"] = json!("unit-lockers"),
            Some("poi-atm") => poi["unit_id"] = json!("unit-atm"),
            _ => {}
        }
    }

    let pkg = try_open(&fixture, &OpenOptions::default()).expect("opens verified");
    let pois = pkg.pois();
    let bays = |id: &str| pois.get(pois.index_of(id).expect(id)).locker_bays;
    let locker = bays("poi-locker").expect("locker bays");
    assert_eq!((locker.small, locker.medium, locker.large, locker.total()), (3, 0, 1, 4));
    assert_eq!(bays("poi-atm"), None);
    assert!(pois.all().iter().filter(|p| p.id != "poi-locker").all(|p| p.locker_bays.is_none()));
    assert!(pkg.warnings().iter().all(|w| !w.contains("locker")), "{:?}", pkg.warnings());

    // An unreadable placement file costs the counts, not the package.
    fixture.texts.last_mut().unwrap().1 = b"{\"instances\": 3}".to_vec();
    let pkg = try_open(&fixture, &OpenOptions::default()).expect("opens without counts");
    assert!(pkg.pois().all().iter().all(|p| p.locker_bays.is_none()));
    assert!(pkg.warnings().iter().any(|w| w.contains("no locker bay counts")), "{:?}", pkg.warnings());
}
