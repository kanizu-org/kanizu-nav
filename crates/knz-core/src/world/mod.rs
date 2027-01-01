//! Static world data, search and camera math. Times are seconds supplied by the host.

mod flight;
mod frame;
mod index;
mod search;

pub use flight::{needs_flight, Flight, FlightSample, WorldView};
pub use frame::{OriginShift, TilePlacement, WorldFrame};
pub use index::{LocalizedName, PathKind, PointE7, WorldBase, WorldExit, WorldFacility, WorldIndex, WorldLine, WorldShell, WorldStation};
pub use search::{WorldHit, WorldSearch, WorldTarget};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::Anchor;
    use crate::testkit::Geo;
    use serde_json::{json, Value};
    use std::f64::consts::PI;

    fn document() -> Value {
        json!({
            "schema":"world-index.v1", "catalog_generated_at":"2030-01-01T00:00:00Z",
            "lines":[{"line_id":"demo", "railway":"odpt.Railway:Synthetic.Demo", "code":"X",
                "name":{"ja":"架空線", "en":"Demo Line"}, "color_rgb":[0,121,194],
                "path_e7":[[[1500100000,300000000],[1500255500,300000000]]], "path_kind":"station_to_station"}],
            "stations":[{"station_id":"a", "name":{"ja":"架空A","en":"Demo A"}, "aliases":["かくうえー","kakuu a"],
                "center_e7":[1500100000,300000000], "line_ids":["demo"], "station_codes":["X02"],
                "footprint_e7":[[[1500091000,299996400],[1500109000,299996400],[1500109000,300003600]]],
                "shell":[{"ring":0,"bottom_mm":-6000,"top_mm":0}],
                "exits":[{"node_id":100,"name":{"ja":"南西口","en":"South-West Entrance"}}],
                "facilities":[{"poi_id":"wc","category":"restroom","level_id":"1F","name":{"ja":"お手洗い","en":"Restrooms"}}],
                "indoor":true, "car_advice":true},
                {"station_id":"b", "name":{"ja":"架空B","en":"Demo B"}, "aliases":[], "center_e7":[1500255500,300000000],
                "line_ids":["demo"], "station_codes":["X03"], "footprint_e7":[], "shell":[], "exits":[], "facilities":[],
                "indoor":false, "car_advice":false}]
        })
    }

    #[test]
    fn strict_world_documents() {
        let doc = document();
        let index = WorldIndex::from_json_bytes(&serde_json::to_vec(&doc).unwrap()).unwrap();
        assert_eq!(index.lines[0].path_kind, PathKind::StationToStation);
        let ring = |n: i32| (0..n).map(|i| [i, i * i]).collect::<Vec<_>>();
        let facility = &doc["stations"][0]["facilities"][0];
        let mut limit = doc.clone();
        limit["stations"][0]["footprint_e7"] = json!([ring(32), ring(32)]);
        limit["stations"][0]["facilities"] = json!(vec![facility; 80]);
        limit["lines"][0]["path_kind"] = json!("n02");
        assert_eq!(limit.to_string().parse::<WorldIndex>().unwrap().lines[0].path_kind, PathKind::N02);
        for (path, bad) in [
            ("/schema", json!("world-index.v2")),
            ("/catalog_generated_at", json!("")),
            ("/lines/0/path_kind", json!("other")),
            ("/lines/0/path_kind", json!({"n02":null})),
            ("/lines/0/color_rgb/0", json!(256)),
            ("/lines/0/path_e7", json!([[[0, 0]]])),
            ("/lines/0/path_e7/0/0/1", json!(-900000001)),
            ("/stations/0/center_e7/0", json!(1800000001)),
            ("/stations/0/name", json!({"ja":"a","extra":true})),
            ("/stations/0/name", json!(["a", "b"])),
            ("/stations/1/station_id", json!("a")),
            ("/stations/0/name/en", Value::Null),
            ("/stations/0/aliases/0", json!("")),
            ("/stations/0/line_ids", json!(["demo", "demo"])),
            ("/stations/0/line_ids/0", json!("missing")),
            ("/stations/0/center_e7/1", json!(30.0)),
            ("/stations/0/footprint_e7", json!([ring(32), ring(33)])),
            ("/stations/0/footprint_e7", json!([])),
            ("/stations/0/footprint_e7", json!([[[1, 2], [2, 3], [4, 5], [1, 2]]])),
            ("/stations/0/shell/0/ring", json!(1)),
            ("/stations/0/shell/0/top_mm", json!(0.5)),
            ("/stations/0/facilities", json!(vec![facility; 81])),
            ("/stations/0/facilities/0/level_id", json!("")),
            ("/stations/1/indoor", json!(true)),
            ("/stations/1/car_advice", json!(true)),
            ("/stations/1/exits", doc["stations"][0]["exits"].clone()),
            ("/stations/1/facilities", json!([facility])),
        ] {
            let mut invalid = doc.clone();
            *invalid.pointer_mut(path).unwrap() = bad;
            assert!(invalid.to_string().parse::<WorldIndex>().is_err(), "{path}");
        }
        assert!(r#"["world-index.v1","2030-01-01T00:00:00Z",[],[]]"#.parse::<WorldIndex>().is_err());
        assert!(WorldBase::from_json_bytes(br#"["world-base.v1","test",[],[],[],[]]"#).is_err());
        let mut base = json!({"schema":"world-base.v1", "attribution_id":"synthetic", "coast_e7":[ring(3)],
            "water_e7":[], "rivers_e7":[ring(2)], "wards_e7":[ring(3)]});
        let parse = |v: &Value| WorldBase::from_json_bytes(v.to_string().as_bytes());
        assert_eq!(parse(&base).unwrap().attribution_id, "synthetic");
        for (key, bad) in [
            ("schema", json!("world-index.v1")),
            ("extra", json!(0)),
            ("attribution_id", json!("")),
            ("coast_e7", json!([ring(2)])),
            ("rivers_e7", json!([[[0, 0], [1.0, 1]]])),
            ("wards_e7", json!([[[0, 0], [1, 900000001]]])),
        ] {
            let mut invalid = base.clone();
            invalid[key] = bad;
            assert!(parse(&invalid).is_err(), "{key}");
        }
        base["water_e7"] = json!([ring(4)]);
        assert!(parse(&base).is_ok());
    }

    #[test]
    fn search_all_kinds() {
        use WorldTarget::*;
        let index = document().to_string().parse::<WorldIndex>().unwrap();
        let search = WorldSearch::new(&index);
        let a = index.stations[0].center_e7;
        for (target, queries) in [
            (Station(0), &["かくうえー", "カクウエー", "架空A", "kakuu a", "kakū a", "Demo A", "X02", "ｘ０２"][..]),
            (Line(0), &["Demo Line", "架空線"]),
            (Exit { station: 0, exit: 0 }, &["南西口", "South-West"]),
            (Facility { station: 0, facility: 0 }, &["トイレ", "Restroom", "お手洗い", "toire"]),
        ] {
            for query in queries {
                assert_eq!(search.query(query, a)[0].target, target, "{query}");
            }
        }
        let b = index.stations[1].center_e7;
        let nearby = search.query("", b);
        assert_eq!(nearby.iter().map(|hit| hit.target).collect::<Vec<_>>(), [Station(1), Station(0)]);
        assert_eq!(nearby[0].distance_m, 0.0);
        assert!((nearby[1].distance_m - 1500.0).abs() < 2.0);
        assert!(search.query("nowhere", a).is_empty());
        let midpoint = PointE7(a.0.midpoint(b.0), a.1);
        assert!(search.query("Demo Line", midpoint)[0].distance_m < 0.1);
    }

    #[test]
    fn name_beats_nearer_category() {
        let mut index = document().to_string().parse::<WorldIndex>().unwrap();
        index.stations[1].name.ja = "トイレ".into();
        let search = WorldSearch::new(&index);
        let results = search.query("トイレ", index.stations[0].center_e7);
        assert_eq!(results[0].target, WorldTarget::Station(1));
        assert_eq!(results[1].target, WorldTarget::Facility { station: 0, facility: 0 });
    }

    #[test]
    fn search_thousand_stations() {
        let mut index = document().to_string().parse::<WorldIndex>().unwrap();
        let dot = index.stations.pop().unwrap();
        let center = dot.center_e7;
        for i in 1..1000 {
            let mut station = dot.clone();
            station.station_id = format!("dot-{i}");
            station.station_codes = vec![format!("Y{i}")];
            station.center_e7.0 += 100 * i;
            station.name.en = Some(match i {
                1 => "Near Demo A".into(),
                2 | 3 => "Demo Annex".into(),
                _ => format!("Demo {i}"),
            });
            index.stations.push(station);
        }
        let search = WorldSearch::new(&index);
        assert_eq!(search.query("", center).len(), 1000);
        assert_eq!(search.query("demo", center).len(), 1001);
        let ranked: Vec<_> = search.query("Demo A", center).iter().map(|hit| hit.target).collect();
        assert_eq!(ranked, [0, 2, 3, 1].map(WorldTarget::Station));
        assert_eq!(search.query("Y99", center)[0].target, WorldTarget::Station(99));
    }

    fn view(x: f64, span_m: f64) -> WorldView {
        WorldView { focus_enu: [x, 0.0, 0.0], span_m, bearing_rad: 0.0, tilt_rad: 0.6 }
    }

    #[test]
    fn flight_examples() {
        // §9.4 prints km and seconds to one decimal; 1.475 km and 2.236 s in
        // particular differ by >1% from the printed numbers before rounding.
        for (u, w0, w1, s, peak, seconds, km_table, sec_table) in [
            (1500., 120., 120., 4.57, 1474.89, 2.078, 1.5, 2.1),
            (12000., 120., 120., 7.54, 11760.61, 3.427, 11.8, 3.4),
            (30000., 60000., 120., 4.92, 60000., 2.236, 60., 2.2),
        ] {
            let flight = Flight::new(view(0., w0), view(u, w1), false);
            let (mut last, mut highest) = (0., 0_f64);
            for i in 0..=1000 {
                let sample = flight.sample(flight.duration_s() * i as f64 / 1000.).view;
                assert!(sample.focus_enu[0] >= last);
                last = sample.focus_enu[0];
                highest = highest.max(sample.span_m);
                let factor = ((8000. - sample.span_m) / 6500.).clamp(0., 1.);
                assert!((sample.tilt_rad - 0.6 * factor).abs() < 1e-10);
            }
            eprintln!("u={u} S={:.9} peak={highest:.9} m duration={:.9} s", flight.path_length(), flight.duration_s());
            assert!((u - last).abs() < 0.01);
            assert!((flight.sample(flight.duration_s()).view.span_m - w1).abs() < 0.01);
            for (actual, expected) in [(flight.path_length(), s), (highest, peak), (flight.duration_s(), seconds)] {
                assert!((actual / expected - 1.).abs() < 0.01);
            }
            assert_eq!((highest / 100.).round() / 10., km_table);
            assert_eq!((flight.duration_s() * 10.).round() / 10., sec_table);
        }
    }

    #[test]
    fn short_moves_and_zoom() {
        assert!(!needs_flight(240., 60., 120., false));
        assert!(needs_flight(241., 60., 120., false));
        assert!(needs_flight(0., 120., 120., true));
        let mut from = view(0., 100.);
        let mut to = view(0.5, 400.);
        from.bearing_rad = PI - 0.1;
        to.bearing_rad = -PI + 0.1;
        let flight = Flight::new(from, to, false);
        let mid = flight.sample(flight.duration_s() / 2.).view;
        assert!((mid.span_m - 200.).abs() < 1e-9);
        assert!((mid.bearing_rad.abs() - PI).abs() < 1e-9);
        assert_eq!(flight.sample(10.).view.focus_enu, to.focus_enu);
        assert_eq!(Flight::new(from, from, false).sample(0.3).view, from);
    }

    #[test]
    fn gesture_takes_over_flight() {
        let mut flight = Flight::new(view(0., 120.), view(12000., 120.), false);
        let t = 1.4;
        let dt = 1e-6;
        let current = flight.sample(t);
        let before = flight.sample(t - dt).view;
        let mut target = view(-2000., 240.);
        target.focus_enu[1] = 10000.;
        flight.retarget(t, target);
        assert_eq!(flight.sample(0.), current);
        let after = flight.sample(dt).view;
        for (a, b, c) in [(before.focus_enu[0], current.view.focus_enu[0], after.focus_enu[0]), (before.span_m, current.view.span_m, after.span_m)] {
            assert!(((c - b) - (b - a)).abs() / dt < 2.);
        }
        assert_eq!(flight.sample(10.).view.focus_enu, target.focus_enu);
        let shown = flight.sample(0.3);
        flight.cancel(0.3);
        assert_eq!(flight.sample(10.), shown);
    }

    #[test]
    fn reduced_motion_has_no_flight() {
        let (from, to) = (view(0., 120.), view(12000., 120.));
        let flight = Flight::new(from, to, true);
        assert_eq!(flight.duration_s(), 0.2);
        for (t, view, opacity) in [(0., from, 1.), (0.05, from, 0.5), (0.1, to, 0.), (0.15, to, 0.5), (0.2, to, 1.)] {
            let sample = flight.sample(t);
            assert_eq!(sample.view, view);
            assert!((sample.opacity - opacity).abs() < 1e-9);
        }
    }

    #[test]
    fn grid_and_tile_yaw() {
        let grid = WorldFrame::grid(150., 36.);
        let offset = grid.project_f64(Anchor { lon: 150., lat: 36., elev_m: 0. });
        assert!(offset[0].abs() <= 501. && offset[1].abs() <= 501.);
        let anchor = grid.anchor();
        assert_eq!(WorldFrame::grid(anchor.lon, anchor.lat).anchor(), anchor);
        let mounted = WorldFrame::new(Anchor { lon: 150., lat: 36., elev_m: 7. });
        assert_eq!(mounted.project(PointE7(1500000000, 360000000), 7.), [0.; 3]);
        let tile = mounted.tile(Anchor { lon: 150.2, lat: 36., elev_m: 10. });
        assert!((tile.yaw_rad.to_degrees() - 0.118).abs() < 0.001);
        assert_eq!(tile.offset[2], 3.);
    }

    fn screen(view: WorldView, p: [f32; 3]) -> [f64; 2] {
        let x = f64::from(p[0]) - view.focus_enu[0];
        let y = f64::from(p[1]) - view.focus_enu[1];
        let (s, c) = view.bearing_rad.sin_cos();
        [(c * x + s * y) * 1080. / view.span_m, (c * y - s * x) * 1080. / view.span_m]
    }

    #[test]
    fn origin_change_is_invisible() {
        let old = WorldFrame::new(Anchor { lon: 150., lat: 30., elev_m: 9. });
        let new = WorldFrame::grid(150.2, 30.06);
        let shift = old.shift_to(new);
        let geo = Geo::at(150., 30.);
        let mut flight = Flight::new(view(0., 120.), view(40000., 120.), false);
        let mid = flight.sample(1.75).view;
        flight.rebase(shift);
        let mid_new = flight.sample(1.75).view;
        for distance in [1000., 10000., 40000.] {
            let (lon, lat) = geo.lon_lat(distance * 0.8, distance * 0.6);
            let point = PointE7((lon * 1e7).round() as i32, (lat * 1e7).round() as i32);
            let [lon, lat] = point.lon_lat();
            let anchor = Anchor { lon, lat, elev_m: 12. };
            let before = old.project_f64(anchor);
            let after = new.project_f64(anchor);
            for (a, b) in shift.rebase_point(before).into_iter().zip(after) {
                assert!((a - b).abs() < 1e-6);
            }
            let close = WorldView { focus_enu: [before[0] + 20., before[1] - 30., before[2]], ..view(0., 120.) };
            let rotated = WorldView { bearing_rad: 1.17, ..close };
            let wide = WorldView { bearing_rad: -0.81, ..view(0., 60000.) };
            let original = [close, rotated, wide, mid];
            let mut rigs = original;
            let mut velocity = [12., -1.];
            shift.rebase_camera(&mut rigs, &mut velocity);
            assert!((velocity[0].hypot(velocity[1]) - 145_f64.sqrt()).abs() < 1e-9);
            let mut max_px = 0_f64;
            for (a, b) in original.into_iter().zip(rigs).chain([(mid, mid_new)]) {
                let a = screen(a, old.project(point, 12.));
                let b = screen(b, new.project(point, 12.));
                max_px = max_px.max((a[0] - b[0]).hypot(a[1] - b[1]));
            }
            eprintln!("distance={distance} m max screen displacement={max_px:.9} px");
            assert!(max_px < 0.5);
        }
    }
}
