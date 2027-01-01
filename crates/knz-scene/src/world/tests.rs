use super::*;

fn setup() -> (World, Camera) {
    setup_stations(2)
}

fn setup_stations(count: usize) -> (World, Camera) {
    let files = crate::testkit::synthetic_world();
    let mut index = WorldIndex::from_json_bytes(&files["world-index.v1.json"]).unwrap();
    index.stations.truncate(2);
    for i in 2..count {
        let mut station = index.stations[0].clone();
        station.station_id = format!("synthetic-{i}");
        let shift = i as i32 * 160_000;
        station.center_e7.0 += shift;
        for p in station.footprint_e7.iter_mut().flatten() {
            p.0 += shift;
        }
        index.stations.push(station);
    }
    let mut camera = Camera::new(800, 600);
    (World::new(index.into(), &mut camera), camera)
}

fn at(w: &mut World, c: &mut Camera, i: usize, span: f32, dt: f32) {
    w.cancel();
    let [x, n, _] = w.origin.project(w.index.stations[i].center_e7, 0.);
    c.fly_to(Some(x), Some(n), None, Some(span), None, None);
    c.snap();
    w.tick(c, dt);
}

#[test]
fn train_dots_accumulate_subpixel_motion_and_follow_the_displayed_point() {
    let (mut w, mut c) = setup();
    let p = w.index.stations[0].center_e7;
    let train = |delta| vec![crate::rail::TrainDot { point: PointE7(p.0 + delta, p.1), line: 0, yaw: 0., cars: 6, express: false, highlight: true }];
    assert!(w.set_train_dots(train(0), 10.));
    assert!(!w.set_train_dots(train(300), 10.));
    assert!(w.set_train_dots(train(600), 10.));
    w.follow_train(&c, false);
    for _ in 0..150 {
        w.tick(&mut c, 0.033);
        c.tick(0.033);
    }
    assert_eq!(w.level, Level::Corridor);
    assert!((c.rig().span - 1200.).abs() < 0.1);
    assert!(c.is_following());
    assert!(w.set_train_dots(train(5000), 1.));
    for _ in 0..100 {
        w.tick(&mut c, 0.033);
        c.tick(0.033);
    }
    let [x, n, _] = w.origin.project(train(5000)[0].point, 0.);
    assert!((c.rig().x - x).hypot(c.rig().n - n) < 0.5 * c.snapshot(1.).metres_per_point());
    w.cancel();
    assert!(!w.following_train);
}

#[test]
fn fast_pan_opens_nothing() {
    let (mut w, mut c) = setup_stations(10);
    for i in 0..10 {
        w.package(i, 5000, true);
        at(&mut w, &mut c, i, 130., 0.09);
        assert!(w.request.is_none());
    }
    w.tick(&mut c, 0.32);
    assert_eq!(w.request.unwrap().phase, Phase::Opening);
}

#[test]
fn edge_does_not_flicker() {
    let (mut w, mut c) = setup();
    w.package(0, 5000, true);
    at(&mut w, &mut c, 0, 650., 0.4);
    assert_eq!(w.level, Level::Corridor);
    at(&mut w, &mut c, 0, 599., 0.4);
    let epoch = w.request.unwrap().epoch;
    for span in [600., 899., 601., 900., 654.] {
        at(&mut w, &mut c, 0, span, 0.1);
        assert_eq!(w.level, Level::Station);
        assert_eq!(w.request.unwrap().epoch, epoch);
    }
    for (span, expected) in [(901., Level::Corridor), (6900., Level::Corridor), (7001., Level::World), (5100., Level::World)] {
        at(&mut w, &mut c, 0, span, 0.1);
        assert_eq!(w.level, expected);
        assert!(w.request.is_none());
    }
}

#[test]
fn late_result_is_dropped() {
    let (mut w, mut c) = setup();
    w.fly_to(&mut c, 0, 120., false);
    let a = w.request.unwrap();
    assert!(w.fetched(a.epoch));
    let opening = w.request.unwrap();
    assert_ne!(opening.epoch, a.epoch);
    w.fly_to(&mut c, 1, 120., false);
    assert!(!w.fetched(a.epoch));
    assert!(!w.fail(opening.epoch));
    assert!(!w.can_mount(0, opening.epoch));
    assert_eq!(w.request.unwrap().station, 1);
}

#[test]
fn metered_zoom_does_not_download() {
    let (mut w, mut c) = setup();
    w.package(0, 9500000, false);
    at(&mut w, &mut c, 0, 120., 0.4);
    assert!(w.request.is_none());
    assert_eq!(w.download_size(), Some(9500000));
    w.fly_to(&mut c, 0, 120., false);
    assert_eq!(w.request.unwrap().phase, Phase::Fetching);
    w.unmetered = true;
    w.package(1, 10000000, false);
    at(&mut w, &mut c, 1, 120., 0.4);
    assert!(w.request.is_none());
    w.package(1, 9999999, false);
    w.tick(&mut c, 0.1);
    assert_eq!(w.request.unwrap().phase, Phase::Fetching);
}

#[test]
fn failed_package_keeps_shell() {
    let (mut w, mut c) = setup();
    w.fly_to(&mut c, 0, 120., false);
    let request = w.request.unwrap();
    assert!(w.fail(request.epoch));
    for _ in 0..160 {
        w.tick(&mut c, 0.033);
    }
    assert_eq!(w.failed, Some(0));
    assert_eq!(w.level, Level::Station);
    assert!(w.request.is_none());
    assert_eq!(w.mounted, None);
    w.fly_to(&mut c, 0, 120., false);
    assert!(w.request.unwrap().epoch > request.epoch);
}

#[test]
fn gesture_takes_over_flight() {
    let (mut w, mut c) = setup();
    w.fly_to(&mut c, 0, 120., false);
    w.tick(&mut c, 2.);
    assert!(w.flight.as_ref().unwrap().elapsed <= 0.03301);
    for _ in 0..15 {
        w.tick(&mut c, 0.02);
    }
    let shown = c.rig();
    c.gesture(0., 0., 0., 0., 1., 0., 0.);
    w.tick(&mut c, 0.5);
    assert_eq!(c.rig(), shown);
    assert!(w.request.is_none());
}

#[test]
fn reduced_motion_has_no_flight() {
    let (mut w, mut c) = setup();
    let before = c.rig();
    w.fly_to(&mut c, 0, 120., true);
    for _ in 0..3 {
        w.tick(&mut c, 0.033);
    }
    assert_eq!(c.rig().span, before.span);
    assert!(w.opacity < 0.02);
    w.tick(&mut c, 0.02);
    assert_eq!(c.rig().span, 120.);
    for _ in 0..3 {
        w.tick(&mut c, 0.033);
    }
    assert!(w.flight.is_none());
    assert_eq!(w.opacity, 1.);
}

#[test]
fn origin_change_is_invisible_with_a_rotated_moving_camera() {
    let (mut w, mut c) = setup();
    let target = anchor(w.index.stations[1].center_e7);
    for distance in [1000., 10000., 40000.] {
        let far = w.origin.unproject([distance, 0., 0.]);
        let start = w.origin;
        w.rebase(&mut c, WorldFrame::new(far));
        let [x, n, y] = w.origin.project_f64(target).map(|v| v as f32);
        c.fly_to(Some(x), Some(n), Some(y), Some(120.), Some(0.89), Some(0.65));
        c.snap();
        w.fly_to_pose(&mut c, 0, 120., [Some(-0.9), None], false);
        // Sample the actual camera before and after the same floating-origin
        // transition, including a point away from the camera focus.
        let f = w.flight.as_mut().unwrap();
        f.elapsed = 0.15;
        c.show_world_view(f.path.sample(f.elapsed).view);
        let screen = |camera: &Camera, frame: WorldFrame| {
            let p = frame.project_f64(target).map(|v| v as f32);
            camera.snapshot(1.).project(Vec3::from_enu(p))
        };
        let a = screen(&c, w.origin);
        w.rebase(&mut c, start);
        let b = screen(&c, w.origin);
        assert!((a.x - b.x).hypot(a.y - b.y) < 0.5, "{distance} m: {a:?} -> {b:?}");
        w.tick(&mut c, 0.);
        let d = screen(&c, w.origin);
        assert!((a.x - d.x).hypot(a.y - d.y) < 0.5);
        w.cancel();
    }
}

#[test]
fn tile_cache_is_bounded_and_evicts_the_least_recently_drawn() {
    let (mut w, mut c) = setup();
    let files = crate::testkit::synthetic_world();
    let bytes = &files["tiles/15/30037/13518.glb"];
    at(&mut w, &mut c, 0, 2500., 0.01);
    let center = w.tile_center(&c);
    w.tile(center, bytes).unwrap();
    for x in 0..24 {
        w.tile([x, 0], bytes).unwrap();
    }
    w.prepare(&mut c, &crate::SceneAssets::default());
    w.tile([24, 0], bytes).unwrap();
    assert_eq!(w.tile_stats().0, 25);
    assert!(w.tile_stats().1 <= 40_000_000);
    assert!(w.evict_tile(center));
    assert!(!w.evict_tile([0, 0]));
    assert!(w.tile([32768, 0], bytes).is_err());
    assert!(w.tile(center, b"not glb").is_err());
    at(&mut w, &mut c, 0, 9000., 0.01);
    assert_eq!(w.tile_stats(), (0, 0));
}

#[test]
fn one_mounted_two_sessions() {
    let (mut w, mut c) = setup_stations(10);
    let mut seed = 72113u32;
    let mut mounts = 0;
    for _ in 0..5000 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let i = (seed >> 16) as usize % 10;
        match seed % 10 {
            0 => w.journey(Some(i), Some((i + 3) % 10)),
            1 => w.journey(None, None),
            2 => w.cancel(),
            3 | 4 => w.fly_to(&mut c, i, 120., false),
            5 => at(&mut w, &mut c, i, 8000., 0.1),
            _ => at(&mut w, &mut c, i, 120., 0.4),
        }
        w.tick(&mut c, 0.03);
        if w.should_unmount() {
            w.unmount(&mut c);
        }
        if let Some(r) = w.request {
            if r.phase == Phase::Fetching {
                w.fetched(r.epoch);
            } else if w.can_mount(r.station, r.epoch) {
                assert!(w.mounted.is_none());
                let [lon, lat] = w.index.stations[r.station].center_e7.lon_lat();
                w.mount(&mut c, r.station, Anchor { lon, lat, elev_m: 0. }, true);
                mounts += 1;
            }
        }
        let sessions = w.sessions();
        assert!(sessions.len() <= 2);
        if let Some(i) = w.mounted {
            assert!(sessions.contains(&i));
            assert!(w.active.is_none_or(|j| j == i));
        }
        if let Some(active) = w.active {
            assert!(w.request.is_none_or(|r| r.station == active));
        }
    }
    assert!(mounts > 20);
}
