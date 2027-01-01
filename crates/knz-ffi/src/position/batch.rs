//! Use the bridge's shared object reader for batches too, instead of linking
//! separate JSON decoders for every sensor, radio and scan vector.
use super::*;
use crate::json_parse::{check_obj_known, default_bool, opt_f32, parse_obj_known, req_arr, req_f32, req_str, JVal, Obj};
use knz_position::radio::{BleReading, RadioSource, RttRange};

fn rows<'a>(items: &'a [JVal], fields: &'a [&str]) -> impl Iterator<Item = Result<&'a Obj, ApiError>> {
    items.iter().map(|v| check_obj_known(v, fields, "sample"))
}
fn number(o: &Obj, k: &str) -> Result<f64, ApiError> {
    opt_f64(o, k)?.ok_or_else(|| invalid(k))
}
fn default_f32(o: &Obj, k: &str, default: f32) -> Result<f32, ApiError> {
    if o.get(k).is_none() {
        Ok(default)
    } else {
        req_f32(o, k)
    }
}
fn samples<'a>(o: &'a Obj, k: &str) -> Result<&'a [JVal], ApiError> {
    if o.get(k).is_none() {
        Ok(&[])
    } else {
        req_arr(o, k)
    }
}

pub(super) fn sensors(payload: &[u8]) -> Result<SensorsCall, ApiError> {
    let o = parse_obj(payload, &["baro", "steps", "radio", "elevator_impulse"])?;
    let mut call = SensorsCall { elevator_impulse: default_bool(&o, "elevator_impulse", false)?, ..Default::default() };
    for item in rows(samples(&o, "baro")?, &["timestamp_ms", "pressure_hpa"]) {
        let b = item?;
        call.baro.push(BaroSample { timestamp_ms: req_i64(b, "timestamp_ms")?, pressure_hpa: req_f32(b, "pressure_hpa")? });
    }
    for item in rows(
        samples(&o, "steps")?,
        &["timestamp_ms", "step_length_m", "heading_deg", "heading_accuracy_deg", "yaw_rel_deg", "pose_changed", "heading_true", "mag_field_ut"],
    ) {
        let s = item?;
        call.steps.push(PdrStep {
            timestamp_ms: req_i64(s, "timestamp_ms")?,
            step_length_m: req_f32(s, "step_length_m")?,
            heading_deg: req_f32(s, "heading_deg")?,
            heading_accuracy_deg: default_f32(s, "heading_accuracy_deg", 25.)?,
            yaw_rel_deg: opt_f32(s, "yaw_rel_deg")?,
            pose_changed: default_bool(s, "pose_changed", false)?,
            heading_true: default_bool(s, "heading_true", false)?,
            mag_field_ut: opt_f32(s, "mag_field_ut")?,
        });
    }
    for item in rows(samples(&o, "radio")?, &["timestamp_ms", "lon", "lat", "level_id", "floor_level", "heading_deg", "course_deg", "accuracy_m", "source"]) {
        let r = item?;
        let source = match req_str(r, "source")? {
            "ble_beacon" => RadioSource::BleBeacon,
            "wifi_rtt" => RadioSource::WifiRtt,
            "apple_indoor" => RadioSource::AppleIndoor,
            "gnss_outdoor" => RadioSource::GnssOutdoor,
            _ => return Err(invalid("source")),
        };
        let floor_level = match r.get("floor_level") {
            None | Some(JVal::Null) => None,
            _ => Some(req_i64(r, "floor_level")?.try_into().map_err(|_| invalid("floor_level"))?),
        };
        if r.get("heading_deg").is_some() && r.get("course_deg").is_some() {
            return Err(invalid("heading_deg"));
        }
        call.radio.push(RadioObservation {
            timestamp_ms: req_i64(r, "timestamp_ms")?,
            lon: number(r, "lon")?,
            lat: number(r, "lat")?,
            level_id: opt_str(r, "level_id")?.map(str::to_owned),
            floor_level,
            heading_deg: opt_f32(r, "heading_deg")?.or(opt_f32(r, "course_deg")?),
            accuracy_m: req_f32(r, "accuracy_m")?,
            source,
        });
    }
    Ok(call)
}

fn array(payload: &[u8]) -> Result<Vec<JVal>, ApiError> {
    match parse(payload)? {
        JVal::Arr(items) => Ok(items),
        _ => Err(invalid("expected array")),
    }
}

pub(super) fn beacons(payload: &[u8]) -> Result<Vec<BeaconSpec>, ApiError> {
    let mut out = Vec::new();
    for item in rows(&array(payload)?, &["id", "lon", "lat", "level_id", "tx_power_dbm", "path_loss_exponent"]) {
        let o = item?;
        out.push(BeaconSpec {
            id: req_str(o, "id")?.into(),
            lon: number(o, "lon")?,
            lat: number(o, "lat")?,
            level_id: req_str(o, "level_id")?.into(),
            tx_power_dbm: default_f32(o, "tx_power_dbm", -59.)?,
            path_loss_exponent: default_f32(o, "path_loss_exponent", 2.2)?,
        });
    }
    Ok(out)
}
pub(super) fn access_points(payload: &[u8]) -> Result<Vec<RttAccessPoint>, ApiError> {
    let mut out = Vec::new();
    for item in rows(&array(payload)?, &["id", "lon", "lat", "level_id"]) {
        let o = item?;
        out.push(RttAccessPoint { id: req_str(o, "id")?.into(), lon: number(o, "lon")?, lat: number(o, "lat")?, level_id: req_str(o, "level_id")?.into() });
    }
    Ok(out)
}
pub(super) fn ble(payload: &[u8]) -> Result<BleScan, ApiError> {
    let o = parse_obj_known(payload, &["timestamp_ms", "readings"])?;
    let mut readings = Vec::new();
    for item in rows(req_arr(&o, "readings")?, &["id", "rssi_dbm"]) {
        let r = item?;
        readings.push(BleReading { id: req_str(r, "id")?.into(), rssi_dbm: req_f32(r, "rssi_dbm")? });
    }
    Ok(BleScan { timestamp_ms: req_i64(&o, "timestamp_ms")?, readings })
}
pub(super) fn rtt(payload: &[u8]) -> Result<RttScan, ApiError> {
    let o = parse_obj_known(payload, &["timestamp_ms", "ranges"])?;
    let mut ranges = Vec::new();
    for item in rows(req_arr(&o, "ranges")?, &["id", "range_m", "range_std_m"]) {
        let r = item?;
        ranges.push(RttRange { id: req_str(r, "id")?.into(), range_m: req_f32(r, "range_m")?, range_std_m: req_f32(r, "range_std_m")? });
    }
    Ok(RttScan { timestamp_ms: req_i64(&o, "timestamp_ms")?, ranges })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_readers_match_sensor_wire_types() {
        let station = br#"[{"id":"one","lon":139.2,"lat":35,"level_id":"L1"}]"#;
        assert_eq!(beacons(station).unwrap(), parse::<Vec<BeaconSpec>>(station).unwrap());
        assert_eq!(access_points(station).unwrap(), parse::<Vec<RttAccessPoint>>(station).unwrap());
        let scan = br#"{"timestamp_ms":1,"readings":[{"id":"one","rssi_dbm":-77}],"ranges":[{"id":"one","range_m":4.3,"range_std_m":0.8}]}"#;
        assert_eq!(ble(scan).unwrap(), parse::<BleScan>(scan).unwrap());
        assert_eq!(rtt(scan).unwrap(), parse::<RttScan>(scan).unwrap());
        let batch = br#"{"steps":[{"timestamp_ms":1,"step_length_m":0.5,"heading_deg":0}],"radio":[{"timestamp_ms":3,"lon":139,"lat":35,"course_deg":32,"source":"apple_indoor","accuracy_m":10}]}"#;
        let call = sensors(batch).unwrap();
        let obj: Value = parse(batch).unwrap();
        assert_eq!(call.steps, serde_json::from_value::<Vec<PdrStep>>(obj["steps"].clone()).unwrap());
        assert_eq!(call.radio, serde_json::from_value::<Vec<RadioObservation>>(obj["radio"].clone()).unwrap());
        for bad in [r#"{"steps":null}"#, r#"{"radio":[],"radio":[]}"#, r#"{"baro":[{"timestamp_ms":0,"pressure_hpa":1,"pressure_hpa":0}]}"#] {
            assert!(sensors(bad.as_bytes()).is_err());
        }
    }
}
