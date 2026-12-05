//! Tier 2: radio and venue positioning providers.
//!
//! Every provider reduces its raw input to one [`RadioObservation`]
//! `(lon, lat, level_id?, heading_deg?, accuracy_m, source)` — the
//! interface ADR-05 fixes — and the engine fuses all of them the same way:
//! a Mahalanobis gate against the current estimate, a wrong-floor veto
//! against a barometer-confirmed floor lock, then a Gaussian likelihood in
//! the HMM. The platform owns the radios (CoreBluetooth, `WifiRttManager`,
//! `CLLocationManager`); this module only decodes what they report.

use knz_core::package::levels::LevelIdx;
use knz_core::package::LoadedPackage;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RadioSource {
    BleBeacon,
    WifiRtt,
    AppleIndoor,
    GnssOutdoor,
}

impl RadioSource {
    /// Probability the source names the wrong storey, when it names one.
    pub fn wrong_floor_rate(self) -> f32 {
        match self {
            Self::BleBeacon => 0.15,
            Self::WifiRtt => 0.2,
            Self::AppleIndoor => 0.05,
            // GNSS has no notion of an indoor storey.
            Self::GnssOutdoor => 1.0,
        }
    }

    /// Reported accuracies are optimistic underground and near steel; this
    /// is the floor under the 1-sigma the engine assumes.
    pub fn min_sigma_m(self) -> f32 {
        match self {
            Self::BleBeacon => 1.5,
            Self::WifiRtt => 1.0,
            Self::AppleIndoor => 2.0,
            Self::GnssOutdoor => 8.0,
        }
    }
}

/// The standard Tier 2 observation every provider emits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RadioObservation {
    pub timestamp_ms: i64,
    pub lon: f64,
    pub lat: f64,
    #[serde(default)]
    pub level_id: Option<String>,
    #[serde(default)]
    pub heading_deg: Option<f32>,
    /// Reported 1-sigma horizontal accuracy.
    pub accuracy_m: f32,
    pub source: RadioSource,
}

/// A decoder from one platform positioning input to a [`RadioObservation`].
pub trait PositioningProvider {
    type Raw;
    fn source(&self) -> RadioSource;
    /// `None` when the input does not support a fix (too few anchors, all unknown).
    fn decode(&self, pkg: &LoadedPackage, raw: &Self::Raw) -> Option<RadioObservation>;
}

/// Package-frame metres ↔ WGS84, for providers and estimates.
pub fn to_xy(pkg: &LoadedPackage, lon: f64, lat: f64) -> [f32; 2] {
    let [x, y, _] = pkg.projector().to_enu(lon, lat, pkg.manifest().anchor.elev_m);
    [x as f32, y as f32]
}

/// Inverse of [`to_xy`] by Newton iteration on the closed-form projector.
pub fn to_lon_lat(pkg: &LoadedPackage, x: f32, y: f32) -> [f64; 2] {
    let anchor = pkg.manifest().anchor;
    let p = pkg.projector();
    let (mut lon, mut lat) = (anchor.lon, anchor.lat);
    let (tx, ty) = (f64::from(x), f64::from(y));
    const H: f64 = 1e-6;
    for _ in 0..4 {
        let [e, n, _] = p.to_enu(lon, lat, anchor.elev_m);
        let [e_lon, n_lon, _] = p.to_enu(lon + H, lat, anchor.elev_m);
        let [e_lat, n_lat, _] = p.to_enu(lon, lat + H, anchor.elev_m);
        let (a, b, c, d) = ((e_lon - e) / H, (e_lat - e) / H, (n_lon - n) / H, (n_lat - n) / H);
        let det = a * d - b * c;
        if det.abs() < 1e-12 {
            break;
        }
        let (re, rn) = (tx - e, ty - n);
        lon += (d * re - b * rn) / det;
        lat += (-c * re + a * rn) / det;
    }
    [lon, lat]
}

fn level_by_id(pkg: &LoadedPackage, id: &str) -> Option<LevelIdx> {
    pkg.levels().index_of(id)
}

/// One radio anchor (beacon or access point) resolved into the package frame.
#[derive(Debug, Clone)]
struct Placed {
    id: String,
    xy: [f32; 2],
    level: LevelIdx,
}

fn place(pkg: &LoadedPackage, id: &str, lon: f64, lat: f64, level_id: &str) -> Option<Placed> {
    Some(Placed { id: id.to_owned(), xy: to_xy(pkg, lon, lat), level: level_by_id(pkg, level_id)? })
}

/// Weighted multilateration: minimises `Σ wᵢ (|p − aᵢ| − rᵢ)²` by
/// Gauss-Newton from the weighted centroid. Returns the point and the
/// weighted RMS range residual.
pub fn multilaterate(anchors: &[([f32; 2], f32, f32)]) -> Option<([f32; 2], f32)> {
    if anchors.is_empty() {
        return None;
    }
    let wsum: f32 = anchors.iter().map(|a| a.2).sum();
    if wsum <= 0.0 {
        return None;
    }
    let mut p = [anchors.iter().map(|a| a.0[0] * a.2).sum::<f32>() / wsum, anchors.iter().map(|a| a.0[1] * a.2).sum::<f32>() / wsum];
    if anchors.len() >= 3 {
        for _ in 0..10 {
            let (mut h00, mut h01, mut h11, mut g0, mut g1) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for &(a, r, w) in anchors {
                let (dx, dy) = (p[0] - a[0], p[1] - a[1]);
                let dist = dx.hypot(dy).max(1e-3);
                let (jx, jy) = (dx / dist, dy / dist);
                let res = dist - r;
                h00 += w * jx * jx;
                h01 += w * jx * jy;
                h11 += w * jy * jy;
                g0 += w * jx * res;
                g1 += w * jy * res;
            }
            // Levenberg damping keeps near-collinear anchors from exploding.
            let damp = 1e-3 * (h00 + h11).max(1e-6);
            let (h00, h11) = (h00 + damp, h11 + damp);
            let det = h00 * h11 - h01 * h01;
            if det.abs() < 1e-9 {
                break;
            }
            let (sx, sy) = ((h11 * g0 - h01 * g1) / det, (-h01 * g0 + h00 * g1) / det);
            p = [p[0] - sx, p[1] - sy];
            if sx.hypot(sy) < 1e-3 {
                break;
            }
        }
    }
    let rss: f32 = anchors.iter().map(|&(a, r, w)| w * ((p[0] - a[0]).hypot(p[1] - a[1]) - r).powi(2)).sum();
    Some((p, (rss / wsum).sqrt()))
}

/// Strongest level among weighted anchor levels.
fn vote_level(votes: &[(LevelIdx, f32)]) -> Option<LevelIdx> {
    let mut tally: Vec<(LevelIdx, f32)> = Vec::new();
    for &(level, w) in votes {
        match tally.iter_mut().find(|(l, _)| *l == level) {
            Some((_, total)) => *total += w,
            None => tally.push((level, w)),
        }
    }
    tally.into_iter().max_by(|a, b| a.1.total_cmp(&b.1).then_with(|| b.0.cmp(&a.0))).map(|(l, _)| l)
}

// --- BLE beacons -----------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BeaconSpec {
    /// `uuid:major:minor`, Eddystone namespace+instance, or any stable id.
    pub id: String,
    pub lon: f64,
    pub lat: f64,
    pub level_id: String,
    /// Calibrated RSSI at 1 m.
    #[serde(default = "default_tx_power")]
    pub tx_power_dbm: f32,
    #[serde(default = "default_path_loss")]
    pub path_loss_exponent: f32,
}

fn default_tx_power() -> f32 {
    -59.0
}

fn default_path_loss() -> f32 {
    2.2
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BleReading {
    pub id: String,
    pub rssi_dbm: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BleScan {
    pub timestamp_ms: i64,
    pub readings: Vec<BleReading>,
}

/// Log-distance path-loss range from RSSI.
pub fn ble_range_m(rssi_dbm: f32, tx_power_dbm: f32, path_loss_exponent: f32) -> f32 {
    10f32.powf((tx_power_dbm - rssi_dbm) / (10.0 * path_loss_exponent.max(1.0))).clamp(0.3, 60.0)
}

#[derive(Debug, Clone)]
pub struct BleBeaconProvider {
    beacons: Vec<(Placed, f32, f32)>,
}

impl BleBeaconProvider {
    /// Beacons on levels the package does not have are dropped.
    pub fn new(pkg: &LoadedPackage, specs: &[BeaconSpec]) -> Self {
        let mut beacons: Vec<(Placed, f32, f32)> =
            specs.iter().filter_map(|s| Some((place(pkg, &s.id, s.lon, s.lat, &s.level_id)?, s.tx_power_dbm, s.path_loss_exponent))).collect();
        beacons.sort_by(|a, b| a.0.id.cmp(&b.0.id));
        Self { beacons }
    }

    pub fn len(&self) -> usize {
        self.beacons.len()
    }

    pub fn is_empty(&self) -> bool {
        self.beacons.is_empty()
    }
}

impl PositioningProvider for BleBeaconProvider {
    type Raw = BleScan;

    fn source(&self) -> RadioSource {
        RadioSource::BleBeacon
    }

    fn decode(&self, pkg: &LoadedPackage, scan: &BleScan) -> Option<RadioObservation> {
        let mut heard: Vec<(&Placed, f32)> = scan
            .readings
            .iter()
            .filter(|r| r.rssi_dbm.is_finite())
            .filter_map(|r| {
                let at = self.beacons.binary_search_by(|b| b.0.id.as_str().cmp(&r.id)).ok()?;
                let (placed, tx, n) = &self.beacons[at];
                Some((placed, ble_range_m(r.rssi_dbm, *tx, *n)))
            })
            .collect();
        heard.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.id.cmp(&b.0.id)));
        heard.truncate(6);
        let level = vote_level(&heard.iter().map(|(b, r)| (b.level, 1.0 / (r * r))).collect::<Vec<_>>())?;
        let same: Vec<([f32; 2], f32, f32)> =
            heard.iter().filter(|(b, _)| pkg.levels().same_floor(b.level, level)).map(|(b, r)| (b.xy, *r, 1.0 / (r * r).max(0.25))).collect();
        let (xy, residual) = multilaterate(&same)?;
        let nearest = same.iter().map(|a| a.1).fold(f32::INFINITY, f32::min);
        // RSSI ranging is coarse: a third of the nearest range, never below 1.5 m.
        let accuracy = match same.len() {
            1 => nearest.max(2.0),
            2 => (0.5 * nearest + residual).max(2.0),
            _ => (0.35 * nearest + residual).max(1.5),
        };
        let [lon, lat] = to_lon_lat(pkg, xy[0], xy[1]);
        Some(RadioObservation {
            timestamp_ms: scan.timestamp_ms,
            lon,
            lat,
            level_id: Some(pkg.levels().get(level).level_id.clone()),
            heading_deg: None,
            accuracy_m: accuracy,
            source: RadioSource::BleBeacon,
        })
    }
}

// --- Wi-Fi RTT (802.11mc / az) ------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RttAccessPoint {
    /// BSSID.
    pub id: String,
    pub lon: f64,
    pub lat: f64,
    pub level_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RttRange {
    pub id: String,
    pub range_m: f32,
    pub range_std_m: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RttScan {
    pub timestamp_ms: i64,
    pub ranges: Vec<RttRange>,
}

#[derive(Debug, Clone)]
pub struct WifiRttProvider {
    aps: Vec<Placed>,
}

impl WifiRttProvider {
    pub fn new(pkg: &LoadedPackage, aps: &[RttAccessPoint]) -> Self {
        let mut aps: Vec<Placed> = aps.iter().filter_map(|a| place(pkg, &a.id, a.lon, a.lat, &a.level_id)).collect();
        aps.sort_by(|a, b| a.id.cmp(&b.id));
        Self { aps }
    }
}

impl PositioningProvider for WifiRttProvider {
    type Raw = RttScan;

    fn source(&self) -> RadioSource {
        RadioSource::WifiRtt
    }

    fn decode(&self, pkg: &LoadedPackage, scan: &RttScan) -> Option<RadioObservation> {
        let ranged: Vec<(&Placed, f32, f32)> = scan
            .ranges
            .iter()
            .filter(|r| r.range_m.is_finite() && r.range_m >= 0.0)
            .filter_map(|r| {
                let ap = &self.aps[self.aps.binary_search_by(|a| a.id.as_str().cmp(&r.id)).ok()?];
                Some((ap, r.range_m, r.range_std_m.max(0.3)))
            })
            .collect();
        let level = vote_level(&ranged.iter().map(|(a, r, s)| (a.level, 1.0 / ((r + 1.0) * s))).collect::<Vec<_>>())?;
        let same: Vec<([f32; 2], f32, f32)> =
            ranged.iter().filter(|(a, ..)| pkg.levels().same_floor(a.level, level)).map(|(a, r, s)| (a.xy, *r, 1.0 / (s * s))).collect();
        let (xy, residual) = multilaterate(&same)?;
        let mean_std = (same.iter().map(|a| 1.0 / a.2).sum::<f32>() / same.len() as f32).sqrt();
        let accuracy = match same.len() {
            1 | 2 => same.iter().map(|a| a.1).fold(0.0f32, f32::max).max(3.0),
            _ => (1.2 * mean_std + residual).max(1.0),
        };
        let [lon, lat] = to_lon_lat(pkg, xy[0], xy[1]);
        Some(RadioObservation {
            timestamp_ms: scan.timestamp_ms,
            lon,
            lat,
            level_id: Some(pkg.levels().get(level).level_id.clone()),
            heading_deg: None,
            accuracy_m: accuracy,
            source: RadioSource::WifiRtt,
        })
    }
}

// --- Apple Indoor Positioning (CLLocation + CLFloor) ---------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppleIndoorFix {
    pub timestamp_ms: i64,
    pub lon: f64,
    pub lat: f64,
    pub horizontal_accuracy_m: f32,
    /// `CLFloor.level`: logical floor, 0 at ground, negative below.
    #[serde(default)]
    pub floor_level: Option<i32>,
    #[serde(default)]
    pub course_deg: Option<f32>,
}

/// Maps `CLFloor.level` onto the manifest's `ordinal`.
#[derive(Debug, Clone, Copy, Default)]
pub struct AppleIndoorProvider;

impl PositioningProvider for AppleIndoorProvider {
    type Raw = AppleIndoorFix;

    fn source(&self) -> RadioSource {
        RadioSource::AppleIndoor
    }

    fn decode(&self, pkg: &LoadedPackage, fix: &AppleIndoorFix) -> Option<RadioObservation> {
        if !fix.horizontal_accuracy_m.is_finite() || fix.horizontal_accuracy_m < 0.0 {
            return None;
        }
        let level = fix.floor_level.and_then(|ordinal| {
            let levels = pkg.levels();
            levels.all().iter().enumerate().find(|(_, l)| l.in_manifest && l.ordinal == ordinal).map(|(i, _)| levels.canonical(i as LevelIdx))
        });
        Some(RadioObservation {
            timestamp_ms: fix.timestamp_ms,
            lon: fix.lon,
            lat: fix.lat,
            level_id: level.map(|l| pkg.levels().get(l).level_id.clone()),
            heading_deg: fix.course_deg.filter(|c| *c >= 0.0),
            accuracy_m: fix.horizontal_accuracy_m,
            source: RadioSource::AppleIndoor,
        })
    }
}

// --- GNSS ----------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GnssFix {
    pub timestamp_ms: i64,
    pub lon: f64,
    pub lat: f64,
    pub horizontal_accuracy_m: f32,
    #[serde(default)]
    pub course_deg: Option<f32>,
}

/// Passes GNSS through without a storey. Underground multipath is handled
/// by the engine's gate, not here.
#[derive(Debug, Clone, Copy, Default)]
pub struct GnssProvider;

impl PositioningProvider for GnssProvider {
    type Raw = GnssFix;

    fn source(&self) -> RadioSource {
        RadioSource::GnssOutdoor
    }

    fn decode(&self, _pkg: &LoadedPackage, fix: &GnssFix) -> Option<RadioObservation> {
        (fix.horizontal_accuracy_m.is_finite() && fix.horizontal_accuracy_m >= 0.0).then(|| RadioObservation {
            timestamp_ms: fix.timestamp_ms,
            lon: fix.lon,
            lat: fix.lat,
            level_id: None,
            heading_deg: fix.course_deg.filter(|c| *c >= 0.0),
            accuracy_m: fix.horizontal_accuracy_m,
            source: RadioSource::GnssOutdoor,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multilateration_recovers_a_point() {
        let truth = [12.0f32, -7.0];
        let anchors: Vec<([f32; 2], f32, f32)> =
            [[0.0, 0.0], [30.0, 0.0], [0.0, -20.0], [30.0, -20.0]].iter().map(|&a: &[f32; 2]| (a, (truth[0] - a[0]).hypot(truth[1] - a[1]), 1.0)).collect();
        let (p, residual) = multilaterate(&anchors).unwrap();
        assert!((p[0] - truth[0]).abs() < 0.05 && (p[1] - truth[1]).abs() < 0.05, "{p:?}");
        assert!(residual < 0.05);
    }

    #[test]
    fn ble_range_is_one_metre_at_tx_power() {
        assert!((ble_range_m(-59.0, -59.0, 2.0) - 1.0).abs() < 1e-4);
        assert!((ble_range_m(-79.0, -59.0, 2.0) - 10.0).abs() < 1e-3);
    }
}
