//! Building name labels: `context/labels.geojson` (`entries.context_labels`).
//!
//! A `FeatureCollection` of WGS84 `Point`s, one per named building, each with
//! `name_ja` and/or `name_en`, a `kind`, a `priority` (higher wins a
//! collision), and optionally the building's `height_m` and a `logo` (a
//! package path under `context/logos/`). The file is read as a plain JSON
//! tree and picked apart by hand; a feature that does not make a label is
//! skipped, properties a reader does not know are ignored.

use serde_json::Value;

use crate::geo::EnuProjector;

/// Where a label's logo may live inside the archive.
pub const LOGO_DIR: &str = "context/logos/";

/// Upper bound on a single building logo file, in bytes (256 KiB per spec).
pub const MAX_LOGO_BYTES: u64 = 256 * 1024;

fn is_logo_path(path: &str) -> bool {
    path.starts_with(LOGO_DIR)
        && super::manifest::is_safe_entry_path(path)
        && path.rsplit('.').next().is_some_and(|e| e.eq_ignore_ascii_case("png") || e.eq_ignore_ascii_case("svg"))
}

/// What a label names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildingLabelKind {
    Building,
    /// A railway station building.
    Station,
}

impl BuildingLabelKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Building => "building",
            Self::Station => "station",
        }
    }
}

/// One building name label.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildingLabel {
    /// Japanese name; at least one of `name_ja` and `name_en` is set.
    pub name_ja: Option<String>,
    pub name_en: Option<String>,
    pub kind: BuildingLabelKind,
    /// Higher wins a collision with another building label.
    pub priority: f32,
    /// Tallest drawn part, metres; `None` when unknown.
    pub height_m: Option<f32>,
    /// Package path of the logo, under [`LOGO_DIR`], when the archive has it.
    pub logo: Option<String>,
    /// The point, `[east, north]` metres in the package frame.
    pub xy: [f32; 2],
}

impl BuildingLabel {
    /// The name in `ja` (else `en`) when `prefer_ja`, the other way round otherwise.
    pub fn name(&self, prefer_ja: bool) -> &str {
        let (first, second) = if prefer_ja { (&self.name_ja, &self.name_en) } else { (&self.name_en, &self.name_ja) };
        first.as_deref().or(second.as_deref()).unwrap_or_default()
    }
}

fn name_of(props: &Value, key: &str) -> Option<String> {
    props.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}

/// Parses `bytes`. `has_entry(path)` says whether the archive holds a logo;
/// a logo that is missing or outside [`LOGO_DIR`] is dropped with a warning,
/// keeping the name. Labels come out highest priority first.
pub fn parse(bytes: &[u8], projector: &EnuProjector, has_entry: impl Fn(&str) -> bool, warnings: &mut Vec<String>) -> Result<Vec<BuildingLabel>, String> {
    parse_inner(bytes, projector, &has_entry, warnings)
}

#[inline(never)]
fn parse_inner(bytes: &[u8], projector: &EnuProjector, has_entry: &dyn Fn(&str) -> bool, warnings: &mut Vec<String>) -> Result<Vec<BuildingLabel>, String> {
    let root: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let features = root.get("features").and_then(Value::as_array).ok_or("features: expected an array")?;
    let datum = projector.anchor().elev_m;
    let mut labels = Vec::with_capacity(features.len());
    let mut skipped = 0usize;
    for feature in features {
        let props = feature.get("properties").unwrap_or(&Value::Null);
        let geometry = feature.get("geometry").filter(|g| g.get("type").and_then(Value::as_str) == Some("Point"));
        let lon_lat = geometry.and_then(|g| g.get("coordinates")).and_then(Value::as_array).and_then(|c| Some((c.first()?.as_f64()?, c.get(1)?.as_f64()?)));
        let (name_ja, name_en) = (name_of(props, "name_ja"), name_of(props, "name_en"));
        let Some((lon, lat)) = lon_lat.filter(|(lon, lat)| lon.abs() <= 180.0 && lat.abs() <= 90.0) else {
            skipped += 1;
            continue;
        };
        if name_ja.is_none() && name_en.is_none() {
            skipped += 1;
            continue;
        }
        let kind = match props.get("kind").and_then(Value::as_str) {
            Some("station") => BuildingLabelKind::Station,
            _ => BuildingLabelKind::Building,
        };
        let number = |key: &str| props.get(key).and_then(Value::as_f64).filter(|v| v.is_finite());
        let logo = props.get("logo").and_then(Value::as_str).filter(|p| !p.is_empty()).and_then(|path| {
            if is_logo_path(path) && has_entry(path) {
                Some(path.to_owned())
            } else {
                warnings.push(format!("context labels: logo {path} is not a PNG/SVG in {LOGO_DIR} of the archive; the name is kept"));
                None
            }
        });
        let [x, y, _] = projector.to_enu(lon, lat, datum);
        labels.push(BuildingLabel {
            name_ja,
            name_en,
            kind,
            priority: number("priority").map(|v| v as f32).filter(|v| v.is_finite()).unwrap_or(0.0),
            height_m: number("height_m").map(|h| h as f32).filter(|h| h.is_finite() && *h >= 0.0),
            logo,
            xy: [x as f32, y as f32],
        });
    }
    if skipped > 0 {
        warnings.push(format!("context labels: {skipped} feature(s) without a point or a name were skipped"));
    }
    // The file is sorted already; a stable insertion sort is O(N) on sorted input and keeps code size tiny.
    crate::sort::insertion_sort_by(&mut labels, |a, b| b.priority.total_cmp(&a.priority));
    Ok(labels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::{Anchor, Frame};
    use serde_json::json;

    fn projector() -> EnuProjector {
        EnuProjector::new(Anchor { lon: 139.0, lat: 35.0, elev_m: 0.0 }, Frame::StationLocalTp)
    }

    fn feature(props: Value, coords: Value) -> Value {
        json!({ "type": "Feature", "geometry": { "type": "Point", "coordinates": coords }, "properties": props })
    }

    #[test]
    fn parses_names_kinds_heights_and_logos_highest_priority_first() {
        let file = json!({ "type": "FeatureCollection", "features": [
            feature(json!({ "name_en": "Low", "kind": "building", "source": "plateau", "priority": 10 }), json!([139.0, 35.0])),
            feature(json!({ "name_ja": "高い", "name_en": "High", "kind": "station", "source": "station", "priority": 90, "height_m": 40.5,
                "logo": "context/logos/abc.svg", "plateau_ids": ["x"], "future": true }), json!([139.001, 35.0])),
            feature(json!({ "name_ja": "名前だけ", "priority": 50, "logo": "context/logos/missing.png" }), json!([139.0, 35.001])),
        ]});
        let mut warnings = Vec::new();
        let labels = parse(file.to_string().as_bytes(), &projector(), |p| p == "context/logos/abc.svg", &mut warnings).expect("parses");
        assert_eq!(labels.iter().map(|l| l.priority).collect::<Vec<_>>(), [90.0, 50.0, 10.0]);
        let high = &labels[0];
        assert_eq!((high.kind, high.height_m, high.logo.as_deref()), (BuildingLabelKind::Station, Some(40.5), Some("context/logos/abc.svg")));
        assert!((high.xy[0] - 91.2).abs() < 1.0 && high.xy[1].abs() < 0.5, "{:?}", high.xy);
        assert_eq!((high.name(true), high.name(false)), ("高い", "High"));
        // One name only: both languages fall back to it.
        assert_eq!((labels[1].name(false), labels[2].name(true)), ("名前だけ", "Low"));
        assert_eq!(labels[1].logo, None, "a logo missing from the archive is dropped");
        assert_eq!(labels[2].height_m, None);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
    }

    #[test]
    fn skips_features_without_a_point_or_a_name_and_refuses_logos_outside_the_logo_dir() {
        let file = json!({ "type": "FeatureCollection", "features": [
            feature(json!({ "priority": 5 }), json!([139.0, 35.0])),
            json!({ "type": "Feature", "geometry": { "type": "Polygon", "coordinates": [] }, "properties": { "name_en": "Area" } }),
            feature(json!({ "name_en": "Far", "priority": 1 }), json!([500.0, 35.0])),
            feature(json!({ "name_en": "Escaping", "logo": "context/logos/../../manifest.json" }), json!([139.0, 35.0])),
        ]});
        let mut warnings = Vec::new();
        let labels = parse(file.to_string().as_bytes(), &projector(), |_| true, &mut warnings).expect("parses");
        assert_eq!(labels.len(), 1);
        assert_eq!((labels[0].name(true), labels[0].logo.as_deref(), labels[0].priority), ("Escaping", None, 0.0));
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(parse(b"{\"type\":\"FeatureCollection\"}", &projector(), |_| true, &mut Vec::new()).is_err());
    }

    #[test]
    fn projects_using_anchor_elevation_datum() {
        let anchor = Anchor { lon: 139.0, lat: 35.0, elev_m: 35.28 };
        let proj = EnuProjector::new(anchor, Frame::StationLocalTp);
        let (lon, lat) = (139.002, 35.0015);
        let file = json!({ "type": "FeatureCollection", "features": [
            feature(json!({ "name_en": "Datum Tower", "priority": 1 }), json!([lon, lat])),
        ]});
        let labels = parse(file.to_string().as_bytes(), &proj, |_| true, &mut Vec::new()).expect("parses");
        let [expected_x, expected_y, _] = proj.to_enu(lon, lat, anchor.elev_m);
        assert_eq!(labels[0].xy, [expected_x as f32, expected_y as f32]);
    }

    #[test]
    fn validates_logo_extensions_case_insensitively_and_rejects_f32_overflow() {
        let file = json!({ "type": "FeatureCollection", "features": [
            feature(json!({ "name_en": "Upper SVG", "priority": 20, "logo": "context/logos/icon.SVG" }), json!([139.0, 35.0])),
            feature(json!({ "name_en": "Upper PNG", "priority": 15, "logo": "context/logos/icon.PNG" }), json!([139.0, 35.0])),
            feature(json!({ "name_en": "Bad Ext", "priority": 10, "logo": "context/logos/script.html" }), json!([139.0, 35.0])),
            feature(json!({ "name_en": "Overflow", "priority": 1e308, "height_m": 1e308 }), json!([139.0, 35.0])),
        ]});
        let mut warnings = Vec::new();
        let labels = parse(file.to_string().as_bytes(), &projector(), |_| true, &mut warnings).expect("parses");
        assert_eq!(labels.len(), 4);
        assert_eq!(labels[0].logo.as_deref(), Some("context/logos/icon.SVG"));
        assert_eq!(labels[1].logo.as_deref(), Some("context/logos/icon.PNG"));
        assert_eq!((labels[2].name(false), labels[2].logo.as_deref()), ("Bad Ext", None));
        assert_eq!((labels[3].name(false), labels[3].priority, labels[3].height_m), ("Overflow", 0.0, None));
        assert_eq!(warnings.len(), 1, "bad extension emits one warning: {warnings:?}");
    }
}
