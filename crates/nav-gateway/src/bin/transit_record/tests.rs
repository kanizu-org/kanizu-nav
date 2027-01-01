use super::*;
use knz_core::time::parse_rfc3339;
use serde_json::json;

#[test]
fn server_clock_midpoint_and_round_trip() {
    assert_eq!(clock(10_000, 10_400, 100_000), (90_300, 700));
    assert_eq!(clock(100_000, 100_401, 10_000), (-89_700, 701));
}

#[test]
fn throttling_and_server_errors_back_off_then_reset() {
    let s = Duration::from_secs;
    let mut delay = s(0);
    for (status, expected) in [(429, 40), (500, 80), (503, 160), (599, 300), (429, 300), (200, 0), (404, 0)] {
        delay = backoff(Some(status), delay, s(20));
        assert_eq!(delay, s(expected));
    }
}

#[test]
fn only_public_toei_archives_without_secrets() {
    let url = format!("{API}/files/Toei/data/train.zip");
    assert!(public_zip(&url).is_ok());
    for bad in [format!("{url}?key=planted"), format!("{url}#planted"), url.replace("https://", "https://u:planted@"), url.replace("api-public", "api")] {
        assert!(!public_zip(&bad).unwrap_err().to_string().contains("planted"));
    }
}

fn scratch() -> PathBuf {
    external_dir(&std::env::temp_dir().join(format!("transit-test-{}", getrandom::u64().unwrap()))).unwrap()
}

#[test]
fn refuses_checkout_or_worktree_before_creating_nested_output() {
    let root = scratch();
    let nested = root.join("data/child");
    File::create(root.join(".git")).unwrap();
    assert!(external_dir(&nested).is_err());
    fs::remove_file(root.join(".git")).unwrap();
    fs::create_dir(root.join(".git")).unwrap();
    assert!(external_dir(&nested).is_err());
    assert!(!nested.exists());
    #[cfg(unix)]
    {
        let outside = scratch();
        std::os::unix::fs::symlink(&root, outside.join("link")).unwrap();
        assert!(external_dir(&outside.join("link/data")).is_err());
        assert!(!root.join("data").exists());
        fs::remove_dir_all(outside).unwrap();
    }
    fs::remove_dir_all(root).unwrap();
}

fn sample(date: &str, body: Value) -> Sample {
    let server = parse_rfc3339(date).unwrap();
    Sample {
        feed: "Train".into(),
        req_unix_ms: server - 600,
        resp_unix_ms: server - 400,
        server_date_unix_ms: Some(server),
        clock_offset_ms: Some(1000),
        clock_uncertainty_ms: Some(600),
        status: Some(200),
        bytes: body.to_string().len(),
        body,
    }
}

#[test]
fn gtfs_exception_applies_to_the_previous_service_day_after_midnight() {
    let dir = scratch();
    fs::write(dir.join("calendar.txt"),"service_id,monday,tuesday,wednesday,thursday,friday,saturday,sunday,start_date,end_date\nW,1,1,1,1,1,0,0,20270101,20271231\nH,0,0,0,0,0,1,1,20270101,20271231\n").unwrap();
    fs::write(dir.join("calendar_dates.txt"), "service_id,date,exception_type\nW,20270106,2\nH,20270106,1\n").unwrap();
    let trips = json!([
        {"odpt:railway":"Red","odpt:trainNumber":"K7","odpt:railDirection":"East","odpt:calendar":"odpt.Calendar:Weekday"},
        {"odpt:railway":"Red","odpt:trainNumber":"K7","odpt:railDirection":"East","odpt:calendar":"odpt.Calendar:SaturdayHoliday"}
    ]);
    fs::write(dir.join("odpt:TrainTimetable.json"), trips.to_string()).unwrap();
    let poll = sample(
        "2027-01-07T00:01:00+09:00",
        json!([{"odpt:railway":"Red","odpt:trainNumber":"K7","odpt:railDirection":"East","dc:date":"2027-01-07T00:00:30+09:00"}]),
    );
    fs::write(dir.join("live-2027-01-07.ndjson"), serde_json::to_vec(&poll).unwrap()).unwrap();
    let report = analyze::report(&dir).unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(report["match"]["unique"]["count"], 1);
    let names = report["match"]["active_calendars"]["2027-01-06"].as_array().unwrap();
    assert!(names.contains(&json!("odpt.Calendar:SaturdayHoliday")));
    assert!(!names.contains(&json!("odpt.Calendar:Weekday")));
}

// A figure-six route with an hour between hub visits, crossing midnight JST.
fn loop_recovery(sightings: [(&str, &str, Option<&str>, i64); 2]) -> Value {
    let dir = scratch();
    let trips = json!([{"odpt:railway":"odpt.Railway:Toei.Oedo","odpt:trainNumber":"L7","odpt:railDirection":"Loop",
    "odpt:trainTimetableObject":[
        {"odpt:departureStation":"Stem","odpt:departureTime":"22:50"},
        {"odpt:departureStation":"Hub","odpt:departureTime":"23:00"},
        {"odpt:departureStation":"Bend","odpt:departureTime":"23:55"},
        {"odpt:arrivalStation":"Hub","odpt:arrivalTime":"00:00","odpt:departureStation":"Hub","odpt:departureTime":"00:00"},
        {"odpt:arrivalStation":"End","odpt:arrivalTime":"00:10"}
    ]}]);
    fs::write(dir.join("odpt:TrainTimetable.json"), trips.to_string()).unwrap();
    for (time, from, to, delay) in sightings {
        let day = if time.starts_with("23:") { "2027-01-04" } else { "2027-01-05" };
        let date = format!("{day}T{time}+09:00");
        let poll = sample(
            &date,
            json!([{"odpt:railway":"odpt.Railway:Toei.Oedo","odpt:trainNumber":"L7","odpt:railDirection":"Loop",
            "dc:date":date,"odpt:fromStation":from,"odpt:toStation":to,"odpt:delay":delay}]),
        );
        let mut file = fs::OpenOptions::new().create(true).append(true).open(dir.join(format!("live-{day}.ndjson"))).unwrap();
        writeln!(file, "{}", serde_json::to_string(&poll).unwrap()).unwrap();
    }
    let mut report = analyze::report(&dir).unwrap();
    fs::remove_dir_all(dir).unwrap();
    report["recovery"].take()
}

#[test]
fn approaching_or_passing_second_hub_does_not_invent_a_loop() {
    for start in [("00:01:30", "Bend", Some("Hub"), 120), ("00:02:00", "Hub", None, 120)] {
        let recovery = loop_recovery([start, ("00:12:00", "End", None, 120)]);
        assert_eq!(recovery["below_0.85_run_minus_60s"]["total"], 1);
        assert_eq!(recovery["below_0.85_run_minus_60s"]["count"], 0);
        assert_eq!(recovery["below_0.85_run"]["count"], 0);
    }
}

#[test]
fn standing_at_first_hub_is_not_a_trip_around_the_loop() {
    let first = ("23:02:00", "Hub", None, 120);
    let standing = loop_recovery([first, ("23:02:30", "Hub", None, 120)]);
    assert_eq!(standing["elapsed_over_scheduled_run"]["n"], 0);
    let full_loop = loop_recovery([first, ("00:02:00", "Hub", None, 120)]);
    assert_eq!(full_loop["elapsed_over_scheduled_run"]["p50"], 1.0);
}

#[test]
fn recovery_from_second_hub_uses_only_the_remaining_ten_minutes() {
    let recovery = loop_recovery([("00:02:00", "Hub", None, 120), ("00:10:00", "End", None, 0)]);
    assert_eq!(recovery["max_gain_over_scheduled_run"]["p50"], 0.2);
    assert_eq!(recovery["elapsed_over_scheduled_run"]["p50"], 0.8);
    assert_eq!(recovery["below_0.85_run_minus_60s"]["count"], 0);
}

#[test]
fn equidistant_hub_calls_are_not_guessed() {
    let recovery = loop_recovery([("23:32:00", "Hub", None, 120), ("00:12:00", "End", None, 120)]);
    assert_eq!(recovery["elapsed_over_scheduled_run"]["n"], 0);
}

#[test]
fn offline_report_recovers_only_known_delays_and_respects_direction_and_line() {
    let dir = scratch();
    let trips = json!([
        {"odpt:railway":"Red","odpt:trainNumber":"K7","odpt:railDirection":"East","odpt:trainTimetableObject":[
            {"odpt:departureStation":"Alpha","odpt:departureTime":"07:55"},
            {"odpt:departureStation":"Beta","odpt:departureTime":"07:58"},
            {"odpt:arrivalStation":"Gamma","odpt:arrivalTime":"08:08"}]},
        {"odpt:railway":"Blue","odpt:trainNumber":"K7","odpt:railDirection":"East"},
        {"odpt:railway":"odpt.Railway:Toei.Oedo","odpt:trainNumber":"X81","odpt:railDirection":"Loop"},
        {"odpt:railway":"Gray","odpt:trainNumber":"Q","odpt:railDirection":"West"},
        {"odpt:railway":"Gray","odpt:trainNumber":"Q","odpt:railDirection":"West"}
    ]);
    fs::write(dir.join("odpt:TrainTimetable.json"), trips.to_string()).unwrap();
    let first = sample(
        "2027-01-04T08:00:20+09:00",
        json!([
            {"odpt:railway":"Red","odpt:trainNumber":"K7","odpt:railDirection":"East","odpt:fromStation":"Alpha","odpt:toStation":"Beta",
             "odpt:delay":180,"dc:date":"2027-01-04T08:00:00+09:00","dct:valid":"2027-01-04T08:05:00+09:00"},
            {"odpt:railway":"Blue","odpt:trainNumber":"K7","odpt:railDirection":"East","odpt:delay":60,"dc:date":"2027-01-04T07:57:00+09:00"},
            {"odpt:railway":"odpt.Railway:Toei.Oedo","odpt:trainNumber":"X8","odpt:railDirection":"Loop","odpt:delay":60,"dc:date":"2027-01-04T07:59:00+09:00"},
            {"odpt:railway":"Red","odpt:trainNumber":"K7","odpt:railDirection":"West"},
            {"odpt:railway":"Gray","odpt:trainNumber":"Q","odpt:railDirection":"West"}
        ]),
    );
    let last = sample(
        "2027-01-04T08:07:20+09:00",
        json!([
            {"odpt:railway":"Red","odpt:trainNumber":"K7","odpt:railDirection":"East","odpt:fromStation":"Gamma","odpt:toStation":null,
             "odpt:carComposition":6,"odpt:delay":60,"dc:date":"2027-01-04T08:07:00+09:00"},
            {"odpt:railway":"Blue","odpt:trainNumber":"K7","odpt:railDirection":"East","odpt:delay":60,"dc:date":"2027-01-04T08:07:00+09:00"},
            {"odpt:railway":"odpt.Railway:Toei.Oedo","odpt:trainNumber":"X8","odpt:railDirection":"Loop","dc:date":"2027-01-04T08:07:00+09:00"}
        ]),
    );
    let mut file = File::create(dir.join("live-2027-01-04.ndjson")).unwrap();
    for row in [&first, &last] {
        writeln!(file, "{}", serde_json::to_string(row).unwrap()).unwrap();
    }
    let report = analyze::report(&dir).unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(report["match"]["unique"]["fraction"], 0.75);
    assert_eq!(report["match"]["ambiguous"], 1);
    assert_eq!(report["recovery"]["delayed_services"], 3);
    assert_eq!(report["recovery"]["made_up_time"]["fraction"], 0.5);
    assert_eq!(report["recovery"]["max_gain_over_scheduled_run"]["p50"], 0.2);
    assert_eq!(report["recovery"]["below_0.85_run_minus_60s"]["count"], 1);
    assert_eq!(report["age_s_by_hour_jst"]["8"]["over_150s"], 1);
    assert_eq!(report["age_s"]["over_60s"], 2);
    assert_eq!(report["age_s"]["p99"], 200.6);
    assert_eq!(report["validity_s"]["p50"], 300.0);
    assert_eq!(report["car_composition_present"]["fraction"], 0.125);
    assert_eq!(report["to_station_null"]["fraction"], 0.125);
    assert_eq!(report["delay_s_histogram"], json!({"60":4,"180":1}));
}
