//! Tier 2: radio and venue positioning providers.
//!
//! Every provider reduces its raw input to one [`RadioObservation`]
//! `(lon, lat, level_id?, heading_deg?, accuracy_m, source)` — the
//! interface ADR-05 fixes — and the engine fuses all of them the same way:
//! a Mahalanobis gate against the current estimate, a wrong-floor veto
//! against a barometer-confirmed floor lock, then a Gaussian likelihood in
//! the HMM. The platform owns the radios (CoreBluetooth, `WifiRttManager`,
//! `CLLocationManager`); this module only decodes what they report.

use knz_core::package::levels::{LevelIdx, Levels};
use knz_core::package::LoadedPackage;
use serde::{Deserialize, Serialize, Serializer};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RadioSource {
    BleBeacon,
    WifiRtt,
    AppleIndoor,
    GnssOutdoor,
}

impl Serialize for RadioSource {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(match self {
            Self::BleBeacon => "ble_beacon",
            Self::WifiRtt => "wifi_rtt",
            Self::AppleIndoor => "apple_indoor",
            Self::GnssOutdoor => "gnss_outdoor",
        })
    }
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

    /// Dense index `0..4` for fixed-size per-source tables (zero allocations).
    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::BleBeacon => 0,
            Self::WifiRtt => 1,
            Self::AppleIndoor => 2,
            Self::GnssOutdoor => 3,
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
    /// Optional logical floor ordinal (e.g. `CLFloor.level`: 0 ground, negative below),
    /// resolved to a manifest level when `level_id` is absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor_level: Option<i32>,
    #[serde(default, alias = "course_deg")]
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

/// One range to a transmitter at `xy`, with its 1-sigma error.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Range {
    pub xy: [f32; 2],
    pub range_m: f32,
    pub sigma_m: f32,
}

/// A multilateration result.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RangeFix {
    pub xy: [f32; 2],
    /// Weighted RMS range residual.
    pub residual_m: f32,
    /// Radius of the circle with the area of the 1-sigma error ellipse,
    /// widened when the ranges disagree by more than their sigmas allow.
    /// `None` for fewer than three ranges, which cannot pin a point.
    pub accuracy_m: Option<f32>,
}

/// How far from the transmitters' weighted centroid a fix is expected to
/// lie, 1-sigma. Ranges that pin the position overrule it by orders of
/// magnitude; across a line of beacons down a corridor, where the ranges say
/// nothing, it keeps the fix on the line and bounds the accuracy claimed.
const CENTROID_PRIOR_M: f64 = 10.0;
/// Longer ranges, and larger sigmas, are no measurement indoors.
const MAX_RANGE_M: f32 = 10_000.0;

/// Weighted least-squares multilateration: minimises
/// `Σ ((|p − aᵢ| − rᵢ) / σᵢ)²` plus the centroid prior by Gauss-Newton.
///
/// Ranges all from one side — the dead end of a corridor — leave a second,
/// mirrored minimum behind the nearest transmitter, and the centroid start
/// sits on its slope. The solve also descends from both sides of the nearest
/// transmitter and keeps the cheapest end point.
///
/// One or two ranges cannot pin a point: the result is the weighted centroid.
pub fn multilaterate(ranges: &[Range]) -> Option<RangeFix> {
    let usable: Vec<(f64, f64, f64, f64)> = ranges
        .iter()
        .filter(|r| {
            r.xy.iter().all(|v| v.is_finite())
                && (0.0..=MAX_RANGE_M).contains(&r.range_m)
                && r.sigma_m.is_finite()
                && r.sigma_m > 0.0
                && r.sigma_m <= MAX_RANGE_M
        })
        .map(|r| (f64::from(r.xy[0]), f64::from(r.xy[1]), f64::from(r.range_m), 1.0 / f64::from(r.sigma_m).powi(2)))
        .collect();
    let wsum: f64 = usable.iter().map(|u| u.3).sum();
    if usable.is_empty() || wsum <= 0.0 {
        return None;
    }
    let centroid = [usable.iter().map(|u| u.0 * u.3).sum::<f64>() / wsum, usable.iter().map(|u| u.1 * u.3).sum::<f64>() / wsum];
    let residual_at = |p: [f64; 2]| (usable.iter().map(|&(ax, ay, r, w)| w * ((p[0] - ax).hypot(p[1] - ay) - r).powi(2)).sum::<f64>() / wsum).sqrt();
    let to_f32 = |p: [f64; 2]| [p[0] as f32, p[1] as f32];
    if usable.len() < 3 {
        return Some(RangeFix { xy: to_f32(centroid), residual_m: residual_at(centroid) as f32, accuracy_m: None });
    }

    let prior = CENTROID_PRIOR_M.powi(-2);
    // Normal equations at `p`: the symmetric matrix `(h00, h01, h11)`, the
    // gradient `(g0, g1)` and the cost, prior included.
    let normal = |p: [f64; 2]| {
        let (dx, dy) = (p[0] - centroid[0], p[1] - centroid[1]);
        let (mut h00, mut h01, mut h11, mut g0, mut g1) = (prior, 0.0, prior, prior * dx, prior * dy);
        let mut cost = prior * (dx * dx + dy * dy);
        for &(ax, ay, r, w) in &usable {
            let (dx, dy) = (p[0] - ax, p[1] - ay);
            let dist = dx.hypot(dy).max(1e-3);
            let (jx, jy) = (dx / dist, dy / dist);
            let res = dist - r;
            h00 += w * jx * jx;
            h01 += w * jx * jy;
            h11 += w * jy * jy;
            g0 += w * jx * res;
            g1 += w * jy * res;
            cost += w * res * res;
        }
        (h00, h01, h11, g0, g1, cost)
    };
    let &(nx, ny, nr, _) = usable.iter().min_by(|a, b| a.2.total_cmp(&b.2))?;
    let (ux, uy) = (nx - centroid[0], ny - centroid[1]);
    let scale = nr / ux.hypot(uy).max(1e-6);
    let starts = [centroid, [nx + ux * scale, ny + uy * scale], [nx - ux * scale, ny - uy * scale]];
    let mut best: Option<([f64; 2], f64)> = None;
    for start in starts {
        let mut p = start;
        for _ in 0..12 {
            let (h00, h01, h11, g0, g1, _) = normal(p);
            // The prior keeps the matrix positive definite.
            let det = h00 * h11 - h01 * h01;
            let (sx, sy) = ((h11 * g0 - h01 * g1) / det, (h00 * g1 - h01 * g0) / det);
            p = [p[0] - sx, p[1] - sy];
            if sx.hypot(sy) < 1e-3 {
                break;
            }
        }
        let cost = normal(p).5;
        if cost.is_finite() && best.is_none_or(|(_, least)| cost < least) {
            best = Some((p, cost));
        }
    }
    let (p, _) = best?;
    let (h00, h01, h11, ..) = normal(p);
    // `1 / sqrt(det)` is the product of the error ellipse's two sigmas; a
    // line of transmitters is sharp along it and prior-bounded across it.
    let chi2: f64 = usable.iter().map(|&(ax, ay, r, w)| w * ((p[0] - ax).hypot(p[1] - ay) - r).powi(2)).sum();
    let disagreement = (chi2 / (usable.len() - 2) as f64).max(1.0);
    let det = (h00 * h11 - h01 * h01).max(prior * prior);
    Some(RangeFix { xy: to_f32(p), residual_m: residual_at(p) as f32, accuracy_m: Some((disagreement.sqrt() / det.powf(0.25)) as f32) })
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

/// Compact deterministic Shell sort (Ciura gaps) for small/moderate slices,
/// avoiding three 4 KB `slice::sort` monomorphizations in Wasm.
fn shell_sort_by<T>(s: &mut [T], mut lt: impl FnMut(&T, &T) -> bool) {
    const GAPS: [usize; 8] = [701, 301, 132, 57, 23, 10, 4, 1];
    let n = s.len();
    for gap in GAPS {
        if gap >= n {
            continue;
        }
        for i in gap..n {
            let mut j = i;
            while j >= gap && lt(&s[j], &s[j - gap]) {
                s.swap(j, j - gap);
                j -= gap;
            }
        }
    }
}

impl BleBeaconProvider {
    /// Beacons on levels the package does not have are dropped.
    pub fn new(pkg: &LoadedPackage, specs: &[BeaconSpec]) -> Self {
        let mut beacons: Vec<(Placed, f32, f32)> =
            specs.iter().filter_map(|s| Some((place(pkg, &s.id, s.lon, s.lat, &s.level_id)?, s.tx_power_dbm, s.path_loss_exponent))).collect();
        shell_sort_by(&mut beacons, |a, b| a.0.id < b.0.id);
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
        self.decode_on(pkg, scan, None)
    }
}

impl BleBeaconProvider {
    /// Same-floor atrium rescue: decodes `scan` from the beacons on `level`'s
    /// storey alone (at least two heard), ignoring beacons bleeding through a
    /// void from other storeys. Ranges stay horizontal: no cross-storey
    /// multilateration.
    pub fn decode_for_floor(&self, pkg: &LoadedPackage, scan: &BleScan, level: LevelIdx) -> Option<RadioObservation> {
        self.decode_on(pkg, scan, Some(level))
    }

    fn decode_on(&self, pkg: &LoadedPackage, scan: &BleScan, floor: Option<LevelIdx>) -> Option<RadioObservation> {
        let mut heard: Vec<(&Placed, f32)> = scan
            .readings
            .iter()
            .filter(|r| r.rssi_dbm.is_finite())
            .filter_map(|r| {
                let at = self.beacons.binary_search_by(|b| b.0.id.as_str().cmp(&r.id)).ok()?;
                let (placed, tx, n) = &self.beacons[at];
                floor.is_none_or(|f| pkg.levels().same_floor(placed.level, f)).then(|| (placed, ble_range_m(r.rssi_dbm, *tx, *n)))
            })
            .collect();
        if floor.is_some() && heard.len() < 2 {
            return None;
        }
        shell_sort_by(&mut heard, |a, b| a.1.total_cmp(&b.1).then_with(|| a.0.id.cmp(&b.0.id)).is_lt());
        heard.truncate(6);
        let level = match floor {
            Some(f) => f,
            None => vote_level(&heard.iter().map(|(b, r)| (b.level, 1.0 / (r * r))).collect::<Vec<_>>())?,
        };
        // RSSI ranging is coarse: half the range, 1-sigma.
        let same: Vec<Range> = heard
            .iter()
            .filter(|(b, _)| pkg.levels().same_floor(b.level, level))
            .map(|(b, r)| Range { xy: b.xy, range_m: *r, sigma_m: (0.5 * r).max(0.5) })
            .collect();
        let fix = multilaterate(&same)?;
        let nearest = same.iter().map(|a| a.range_m).fold(f32::INFINITY, f32::min);
        let accuracy = match (same.len(), fix.accuracy_m) {
            (_, Some(area)) => area.max(1.5),
            (1, None) => nearest.max(2.0),
            _ => (0.5 * nearest + fix.residual_m).max(2.0),
        };
        let [lon, lat] = to_lon_lat(pkg, fix.xy[0], fix.xy[1]);
        Some(RadioObservation {
            timestamp_ms: scan.timestamp_ms,
            lon,
            lat,
            level_id: Some(pkg.levels().get(level).level_id.clone()),
            floor_level: None,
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
        shell_sort_by(&mut aps, |a, b| a.id < b.id);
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
            .filter(|r| (0.0..=MAX_RANGE_M).contains(&r.range_m) && r.range_std_m.is_finite() && r.range_std_m <= MAX_RANGE_M)
            .filter_map(|r| {
                let ap = &self.aps[self.aps.binary_search_by(|a| a.id.as_str().cmp(&r.id)).ok()?];
                Some((ap, r.range_m, r.range_std_m.max(0.3)))
            })
            .collect();
        let level = vote_level(&ranged.iter().map(|(a, r, s)| (a.level, 1.0 / ((r + 1.0) * s))).collect::<Vec<_>>())?;
        let same: Vec<Range> =
            ranged.iter().filter(|(a, ..)| pkg.levels().same_floor(a.level, level)).map(|(a, r, s)| Range { xy: a.xy, range_m: *r, sigma_m: *s }).collect();
        let fix = multilaterate(&same)?;
        let accuracy = match fix.accuracy_m {
            Some(area) => area.max(1.0),
            None => same.iter().map(|a| a.range_m).fold(0.0f32, f32::max).max(3.0),
        };
        let [lon, lat] = to_lon_lat(pkg, fix.xy[0], fix.xy[1]);
        Some(RadioObservation {
            timestamp_ms: scan.timestamp_ms,
            lon,
            lat,
            level_id: Some(pkg.levels().get(level).level_id.clone()),
            floor_level: None,
            heading_deg: None,
            accuracy_m: accuracy,
            source: RadioSource::WifiRtt,
        })
    }
}

/// `CLLocation.course` and friends report "no course" as a negative value.
fn valid_course(course_deg: Option<f32>) -> Option<f32> {
    course_deg.filter(|c| c.is_finite() && *c >= 0.0).map(|c| c.rem_euclid(360.0))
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

/// True when a level `short_name` marks a mezzanine (`M`, `MZ`, `MEZ`, `M1F`,
/// `M2F`, `MB1F`, `B1M`, `1MF`, `2M`, fractional `1.5F`, Japanese `中2F`, …)
/// without false positives on ordinary labels like `Main`, `Mall`, `Metro`, `GM`.
#[inline(never)]
fn is_mezzanine(short_name: &str) -> bool {
    let s = short_name.trim();
    if s.is_empty() {
        return false;
    }
    if s.starts_with('中') {
        return true;
    }
    let b = s.as_bytes();
    for i in 1..b.len().saturating_sub(1) {
        if b[i] == b'.' && b[i - 1].is_ascii_digit() && b[i + 1].is_ascii_digit() {
            return true;
        }
    }
    let up = |c: u8| c.to_ascii_uppercase();
    if up(b[0]) == b'M'
        && (b.len() == 1
            || b[1].is_ascii_digit()
            || (b.len() >= 3 && up(b[1]) == b'B' && b[2].is_ascii_digit())
            || (b.len() == 2 && up(b[1]) == b'Z')
            || (b.len() >= 3 && up(b[1]) == b'E' && up(b[2]) == b'Z'))
    {
        return true;
    }
    let body = if b.len() >= 2 && up(b[b.len() - 1]) == b'F' { &b[..b.len() - 1] } else { b };
    body.len() >= 2 && up(body[body.len() - 1]) == b'M' && body[body.len() - 2].is_ascii_digit()
}

/// Resolves a `CLFloor.level` (`0` = ground, `±k` = standard non-mezzanine
/// storey above/below ground) to the package's canonical level. Counts only
/// distinct mezzanine-only ordinals strictly between `0` and each candidate so
/// mezzanines never shift upper/lower storeys by `±1` while genuine missing-
/// storey ordinal gaps still return `None`.
#[inline(never)]
pub(crate) fn resolve_floor_level(levels: &Levels, floor_level: i32) -> Option<LevelIdx> {
    let all = levels.all();
    for (i, l) in all.iter().enumerate() {
        if !l.in_manifest || is_mezzanine(&l.short_name) {
            continue;
        }
        let ord = l.ordinal;
        let mut mezz_shift = 0i32;
        if ord != 0 {
            for (j, m) in all.iter().enumerate() {
                if !m.in_manifest || !is_mezzanine(&m.short_name) {
                    continue;
                }
                let mo = m.ordinal;
                let between = if ord > 0 { mo > 0 && mo < ord } else { mo < 0 && mo > ord };
                if !between {
                    continue;
                }
                let mut skip = false;
                for (k, other) in all.iter().enumerate() {
                    if other.in_manifest && other.ordinal == mo && (!is_mezzanine(&other.short_name) || k < j) {
                        skip = true;
                        break;
                    }
                }
                if !skip {
                    mezz_shift += 1;
                }
            }
        }
        let effective = if ord > 0 {
            ord - mezz_shift
        } else if ord < 0 {
            ord + mezz_shift
        } else {
            0
        };
        if effective == floor_level {
            return Some(levels.canonical(i as LevelIdx));
        }
    }
    None
}

/// Maps `CLFloor.level` onto the manifest's storeys (skipping mezzanines).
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
        let level = fix.floor_level.and_then(|fl| resolve_floor_level(pkg.levels(), fl));
        Some(RadioObservation {
            timestamp_ms: fix.timestamp_ms,
            lon: fix.lon,
            lat: fix.lat,
            level_id: level.map(|l| pkg.levels().get(l).level_id.clone()),
            floor_level: fix.floor_level,
            heading_deg: valid_course(fix.course_deg),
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
            floor_level: None,
            heading_deg: valid_course(fix.course_deg),
            accuracy_m: fix.horizontal_accuracy_m,
            source: RadioSource::GnssOutdoor,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exact(transmitters: &[[f32; 2]], truth: [f32; 2], sigma: impl Fn(f32) -> f32) -> Vec<Range> {
        transmitters
            .iter()
            .map(|&xy| {
                let range_m = (truth[0] - xy[0]).hypot(truth[1] - xy[1]);
                Range { xy, range_m, sigma_m: sigma(range_m) }
            })
            .collect()
    }

    #[test]
    fn multilateration_recovers_a_point() {
        let truth = [12.0f32, -7.0];
        let fix = multilaterate(&exact(&[[0.0, 0.0], [30.0, 0.0], [0.0, -20.0], [30.0, -20.0]], truth, |_| 1.0)).unwrap();
        assert!((fix.xy[0] - truth[0]).abs() < 0.05 && (fix.xy[1] - truth[1]).abs() < 0.05, "{fix:?}");
        assert!(fix.residual_m < 0.05);
        // Four well-spread 1 m ranges: better than any one of them.
        let accuracy = fix.accuracy_m.unwrap();
        assert!(accuracy > 0.3 && accuracy < 1.0, "{accuracy}");
    }

    #[test]
    fn a_corridor_dead_end_does_not_mirror_the_fix() {
        // Standing at the dead end of a corridor: every beacon is ahead, in
        // a line. Behind the nearest one lies a mirrored minimum, and the
        // weighted centroid start rolls into it.
        let truth = [0.0f32, 0.0];
        let ranges = exact(&[[5.0, 0.0], [15.0, 0.0], [25.0, 0.0]], truth, |r| 0.4 * r);
        let fix = multilaterate(&ranges).unwrap();
        assert!(fix.xy[0].hypot(fix.xy[1]) < 0.5, "{fix:?}");
    }

    #[test]
    fn collinear_corridor_beacons_are_neither_overconfident_nor_useless() {
        // Beacons every 8 m down a corridor, the traveller on its axis: the
        // ranges fix the place along the corridor and say nothing across it.
        let truth = [12.0f32, 0.0];
        let line = exact(&[[0.0, 0.0], [8.0, 0.0], [16.0, 0.0], [24.0, 0.0]], truth, |_| 1.0);
        let fix = multilaterate(&line).unwrap();
        assert!((fix.xy[0] - truth[0]).abs() < 0.1 && fix.xy[1].abs() < 0.1, "{fix:?}");
        let corridor = fix.accuracy_m.unwrap();
        // Same ranges from transmitters spread around the traveller.
        let spread = exact(&[[0.0, 0.0], [12.0, 12.0], [24.0, 0.0], [12.0, -12.0]], truth, |_| 1.0);
        let open = multilaterate(&spread).unwrap().accuracy_m.unwrap();
        assert!(corridor > 1.5 * open, "a line of beacons claims {corridor} m, a spread {open} m");
        // Still bounded by the centroid prior: a usable corridor fix, not a rejection.
        assert!(corridor < 4.0, "{corridor}");
    }

    #[test]
    fn fewer_than_three_ranges_report_the_centroid_without_an_area() {
        let fix = multilaterate(&exact(&[[0.0, 0.0], [10.0, 0.0]], [5.0, 0.0], |_| 1.0)).unwrap();
        assert_eq!(fix.xy, [5.0, 0.0]);
        assert_eq!(fix.accuracy_m, None);
        assert!(multilaterate(&[]).is_none());
    }

    #[test]
    fn non_finite_and_absurd_ranges_are_ignored() {
        let truth = [12.0f32, -7.0];
        let good = exact(&[[0.0, 0.0], [30.0, 0.0], [0.0, -20.0], [30.0, -20.0]], truth, |_| 1.0);
        let mut ranges = good.clone();
        ranges.extend([
            Range { xy: [f32::NAN, 0.0], range_m: 5.0, sigma_m: 1.0 },
            Range { xy: [0.0, f32::INFINITY], range_m: 5.0, sigma_m: 1.0 },
            Range { xy: [5.0, 5.0], range_m: f32::NAN, sigma_m: 1.0 },
            Range { xy: [5.0, 5.0], range_m: f32::INFINITY, sigma_m: 1.0 },
            Range { xy: [5.0, 5.0], range_m: 1e30, sigma_m: 1.0 },
            Range { xy: [5.0, 5.0], range_m: -1.0, sigma_m: 1.0 },
            Range { xy: [5.0, 5.0], range_m: 5.0, sigma_m: f32::NAN },
            Range { xy: [5.0, 5.0], range_m: 5.0, sigma_m: f32::INFINITY },
            Range { xy: [5.0, 5.0], range_m: 5.0, sigma_m: 0.0 },
            Range { xy: [5.0, 5.0], range_m: 5.0, sigma_m: -2.0 },
        ]);
        assert_eq!(multilaterate(&ranges), multilaterate(&good));
        let only_bad = &ranges[good.len()..];
        assert!(multilaterate(only_bad).is_none());
    }

    #[test]
    fn courses_must_be_finite_bearings() {
        assert_eq!(valid_course(Some(f32::INFINITY)), None);
        assert_eq!(valid_course(Some(f32::NAN)), None);
        assert_eq!(valid_course(Some(-1.0)), None);
        assert_eq!(valid_course(Some(450.0)), Some(90.0));
    }

    #[test]
    fn ble_range_is_one_metre_at_tx_power() {
        assert!((ble_range_m(-59.0, -59.0, 2.0) - 1.0).abs() < 1e-4);
        assert!((ble_range_m(-79.0, -59.0, 2.0) - 10.0).abs() < 1e-3);
    }
}
