//! Rich place content from a sideloaded sidecar archive.
//!
//! A sidecar is a plain ZIP kept beside a `.knznav` package, never inside it:
//!
//! ```text
//! stores.json           { "stores": [ { "poi_id": "…", … }, … ] }   (or a bare array)
//! images/<relpath>      hero photos a record points at
//! ```
//!
//! Each record joins the loaded package by exact `poi_id` and nothing else:
//! a record whose id the package does not have is dropped, and a POI that
//! merely shares a name with a record gets nothing. Every field but `poi_id`
//! is optional and absent fields stay absent, so a host renders strictly
//! what the data carries:
//!
//! | Field | Shape |
//! |---|---|
//! | `summary`, `description`, `hours` | string, or `{ "ja": …, "en": …, "zh-Hant": …, "zh-Hans": …, "ko": … }` |
//! | `badges` | service ids, see [`BADGES`]; unknown ones drop |
//! | `hero_image` | `images/…` path of a member, a JPEG, PNG or WebP |
//! | `phone`, `url` | string; `url` must start `https://` |
//!
//! The archive goes through the same hardened reader as a package
//! ([`ArchiveIndex`]): unsafe member names, overlapping entries and inflation
//! past the caps are refused. A `hero_image` that escapes `images/`, is
//! absolute, or names no member is dropped from its record and counted in
//! [`Sidecar::rejected_images`].
//!
//! JSON is read as [`serde_json::Value`] and picked apart by hand, which
//! keeps this module small in the browser build.

use serde_json::{Map, Value};

use crate::error::PackageError;
use crate::package::poi::{PoiIdx, PoiTable};
use crate::package::zip::{ArchiveIndex, ArchiveSource, Data, ZipLimits};

/// The largest sidecar archive accepted.
pub const MAX_SIDECAR_BYTES: u64 = 128 << 20;
/// The largest `stores.json`, decompressed.
const MAX_STORES_JSON: u64 = 4 << 20;
/// The largest hero image, decompressed.
pub const MAX_IMAGE_BYTES: u64 = 8 << 20;
const STORES: &str = "stores.json";

/// Service badges a record may carry, in display order.
pub const BADGES: [&str; 9] = ["wifi", "ic_card", "cashless", "tax_free", "takeout", "seating", "power", "wheelchair", "stroller"];

/// The canonical badge id for `raw`, ignoring ASCII case and reading `-`
/// or a space as `_` (`"Tax-Free"` is `tax_free`).
pub fn badge_id(raw: &str) -> Option<&'static str> {
    let raw = raw.trim().as_bytes();
    let same = |id: &str| id.len() == raw.len() && id.bytes().zip(raw).all(|(a, &b)| a == b.to_ascii_lowercase() || (a == b'_' && matches!(b, b'-' | b' ')));
    BADGES.into_iter().find(|id| same(id))
}

/// `badge`'s bit in a record's badge set; 0 for an unknown badge.
fn badge_bit(badge: &str) -> u16 {
    badge_id(badge).and_then(|id| BADGES.iter().position(|b| *b == id)).map_or(0, |i| 1 << i)
}

/// The archive a [`Sidecar`] reads its images from.
pub enum SidecarArchive {
    Bytes(Vec<u8>),
    Source(Box<dyn ArchiveSource>),
}

impl SidecarArchive {
    fn data(&self) -> Data<'_> {
        match self {
            Self::Bytes(bytes) => Data::Resident(bytes),
            Self::Source(source) => Data::Source(source.as_ref()),
        }
    }
}

/// A file read in place, a range at a time.
#[cfg(not(target_arch = "wasm32"))]
struct FileSource {
    file: std::sync::Mutex<std::fs::File>,
    len: u64,
}

#[cfg(not(target_arch = "wasm32"))]
impl ArchiveSource for FileSource {
    fn size(&self) -> u64 {
        self.len
    }

    fn read(&self, offset: u64, len: usize) -> std::io::Result<Vec<u8>> {
        use std::io::{Read, Seek, SeekFrom};
        let mut file = self.file.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        file.seek(SeekFrom::Start(offset))?;
        let mut out = vec![0; len];
        file.read_exact(&mut out)?;
        Ok(out)
    }
}

struct Record {
    /// The `stores.json` entry as written; read field by field on demand.
    raw: Value,
    /// Bit `i` set: carries `BADGES[i]`.
    badges: u16,
    /// `raw["hero_image"]` passed the checks in [`Sidecar::open`].
    hero: bool,
}

impl Record {
    fn str(&self, key: &str) -> Option<&str> {
        self.raw.get(key).and_then(non_empty)
    }

    fn badge_ids(&self) -> Value {
        Value::Array(BADGES.iter().enumerate().filter(|(i, _)| self.badges & (1 << i) != 0).map(|(_, b)| Value::from(*b)).collect())
    }

    fn hero_image(&self) -> Option<&str> {
        self.str("hero_image").filter(|_| self.hero)
    }

    fn json(&self, lang: &str) -> Value {
        let mut out = Map::new();
        for key in ["poi_id", "summary", "description", "hours", "hero_image", "phone", "url"] {
            let value = match key {
                "summary" | "description" | "hours" => self.raw.get(key).and_then(|t| resolve(t, lang)),
                "hero_image" => self.hero_image(),
                "url" => self.str(key).filter(|u| u.starts_with("https://")),
                _ => self.str(key),
            };
            if let Some(value) = value {
                out.insert(key.into(), value.into());
            }
        }
        out.insert("badges".into(), self.badge_ids());
        Value::Object(out)
    }
}

fn non_empty(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// A string, or for `{ "<lang>": … }` the text in `lang`, then English,
/// then Japanese, then whatever there is.
fn resolve<'a>(text: &'a Value, lang: &str) -> Option<&'a str> {
    match text {
        Value::Object(map) => [lang, "en", "ja"].iter().find_map(|k| non_empty(map.get(*k)?)).or_else(|| map.values().find_map(non_empty)),
        other => non_empty(other),
    }
}

/// Rich content for the POIs of one package, read from a sidecar archive.
pub struct Sidecar {
    archive: SidecarArchive,
    index: ArchiveIndex,
    records: Vec<Record>,
    /// Per POI of the package, its record's index or `u32::MAX`.
    slots: Vec<u32>,
    unmatched: usize,
    rejected_images: usize,
}

impl Sidecar {
    /// Reads `stores.json` and joins it to `pois` by exact `poi_id`.
    pub fn open(archive: SidecarArchive, pois: &PoiTable) -> Result<Self, PackageError> {
        let data = archive.data();
        let size = data.size();
        if size > MAX_SIDECAR_BYTES {
            return Err(PackageError::EntryTooLarge { name: "sidecar".into(), size, limit: MAX_SIDECAR_BYTES });
        }
        let index =
            ArchiveIndex::parse(data, ZipLimits { max_entries: 4_096, max_inflated_entry: MAX_IMAGE_BYTES, max_inflated_total: 256 << 20, max_name_len: 512 })?;
        let mut json: Value = serde_json::from_slice(&index.read(data, STORES, MAX_STORES_JSON)?)
            .map_err(|e| PackageError::Json { entry: STORES.into(), message: e.to_string() })?;
        let stores = match json {
            Value::Object(_) => json["stores"].take(),
            other => other,
        };
        let Value::Array(stores) = stores else {
            return Err(PackageError::schema(STORES, "expected a `stores` array"));
        };

        let (mut records, mut unmatched, mut rejected_images) = (Vec::new(), 0, 0);
        let mut slots = vec![u32::MAX; pois.len()];
        for raw in stores {
            // Exact id only; a repeat keeps the first record.
            let slot = pois.index_of(raw.get("poi_id").and_then(non_empty).unwrap_or_default()).map(|poi| &mut slots[poi as usize]);
            let Some(slot) = slot.filter(|slot| **slot == u32::MAX) else {
                unmatched += 1;
                continue;
            };
            *slot = records.len() as u32;
            let mut badges = 0u16;
            for badge in raw.get("badges").and_then(Value::as_array).into_iter().flatten() {
                badges |= badge.as_str().map_or(0, badge_bit);
            }
            let hero = raw.get("hero_image").and_then(non_empty).map(|path| {
                // The index refused unsafe member names (`..`, absolute,
                // backslashes) when it parsed, so naming a member proves the path safe.
                path.starts_with("images/") && index.get(path).is_some()
            });
            rejected_images += usize::from(hero == Some(false));
            records.push(Record { raw, badges, hero: hero == Some(true) });
        }
        Ok(Self { archive, index, records, slots, unmatched, rejected_images })
    }

    /// Opens the archive at `path` in place: images are read from the file as asked for.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_path(path: &str, pois: &PoiTable) -> Result<Self, PackageError> {
        let file = std::fs::File::open(path)?;
        let len = file.metadata()?.len();
        Self::open(SidecarArchive::Source(Box::new(FileSource { file: std::sync::Mutex::new(file), len })), pois)
    }

    /// Records joined to a POI of the package.
    pub fn matched(&self) -> usize {
        self.records.len()
    }

    /// Records dropped: no `poi_id`, an id the package lacks, or a repeat.
    pub fn unmatched(&self) -> usize {
        self.unmatched
    }

    /// `hero_image` values dropped as unsafe, unsupported or missing.
    pub fn rejected_images(&self) -> usize {
        self.rejected_images
    }

    fn record(&self, poi: PoiIdx) -> Option<&Record> {
        self.records.get(*self.slots.get(poi as usize)? as usize)
    }

    /// The hero image of POI `poi`: its `images/…` path and bytes, CRC-checked.
    pub fn hero_image(&self, poi: PoiIdx) -> Result<Option<(&str, Vec<u8>)>, PackageError> {
        let Some(path) = self.record(poi).and_then(Record::hero_image) else {
            return Ok(None);
        };
        Ok(Some((path, self.index.read(self.archive.data(), path, MAX_IMAGE_BYTES)?.into_owned())))
    }
}

/// `{loaded, matched, unmatched, rejected_images, records}`: every matched
/// record (or, with `badge`, those carrying it), text resolved for `lang`
/// and fields without data left out. All empty without a sidecar.
pub fn summary(sidecar: Option<&Sidecar>, badge: Option<&str>, lang: &str) -> Value {
    let bit = badge.map(badge_bit);
    let records = sidecar.map_or(&[][..], |s| &s.records);
    let mut out = Map::new();
    out.insert("loaded".into(), sidecar.is_some().into());
    for (key, n) in
        [("matched", records.len()), ("unmatched", sidecar.map_or(0, |s| s.unmatched)), ("rejected_images", sidecar.map_or(0, |s| s.rejected_images))]
    {
        out.insert(key.into(), n.into());
    }
    let list = records.iter().filter(|r| bit.is_none_or(|bit| r.badges & bit != 0)).map(|r| r.json(lang)).collect();
    out.insert("records".into(), Value::Array(list));
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::package::{LoadedPackage, OpenOptions};
    use crate::testkit::{demo_station, Compression, DemoOptions, ZipWriter};

    /// The demo station plus `poi-cafe-twin`: same name as `poi-cafe`, another id.
    fn package() -> LoadedPackage {
        let mut fixture = demo_station(&DemoOptions::v1_1());
        let pois = fixture.pois["pois"].as_array_mut().unwrap();
        let mut twin = pois.iter().find(|p| p["poi_id"] == "poi-cafe").unwrap().clone();
        twin["poi_id"] = json!("poi-cafe-twin");
        pois.push(twin);
        LoadedPackage::from_vec(fixture.build(), &OpenOptions::default()).unwrap()
    }

    fn sidecar(stores: &serde_json::Value, images: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = ZipWriter::new();
        zip.add("stores.json", stores.to_string().as_bytes(), Compression::Deflate);
        for (name, bytes) in images {
            zip.add(name, bytes, Compression::Store);
        }
        zip.finish()
    }

    fn idx(pkg: &LoadedPackage, poi_id: &str) -> PoiIdx {
        pkg.pois().index_of(poi_id).unwrap_or(u32::MAX)
    }

    /// The record of `poi_id` as `content.summary` lists it.
    fn record(sidecar: &Sidecar, poi_id: &str, lang: &str) -> Option<Value> {
        summary(Some(sidecar), None, lang)["records"].as_array().unwrap().iter().find(|r| r["poi_id"] == poi_id).cloned()
    }

    fn open(bytes: Vec<u8>, pkg: &LoadedPackage) -> Result<Sidecar, PackageError> {
        Sidecar::open(SidecarArchive::Bytes(bytes), pkg.pois())
    }

    #[test]
    fn joins_by_exact_poi_id_only() {
        let pkg = package();
        assert_eq!(pkg.pois().get(pkg.pois().index_of("poi-cafe-twin").unwrap()).name, pkg.pois().get(pkg.pois().index_of("poi-cafe").unwrap()).name);
        let stores = json!({ "stores": [
            { "poi_id": "poi-cafe", "name": "Cafe Midori", "description": { "ja": "説明", "en": "About" }, "hours": "07:00-21:00", "badges": ["WIFI", "ic_card", "laser"] },
            { "poi_id": "poi-gone", "name": "Cafe Midori", "summary": "never shown" },
            { "name": "Cafe Midori", "summary": "no id" },
        ] });
        let sidecar = open(sidecar(&stores, &[]), &pkg).unwrap();
        assert_eq!((sidecar.matched(), sidecar.unmatched()), (1, 2));

        let cafe = record(&sidecar, "poi-cafe", "ja").unwrap();
        assert_eq!(cafe["description"], "説明");
        assert_eq!(record(&sidecar, "poi-cafe", "ko").unwrap()["description"], "About");
        assert_eq!(cafe["hours"], "07:00-21:00");
        assert_eq!(cafe["badges"], json!(["wifi", "ic_card"]));
        for absent in ["summary", "hero_image", "phone", "url"] {
            assert!(cafe.get(absent).is_none(), "{absent}");
        }
        // Same name, different id: no fallback.
        assert!(record(&sidecar, "poi-cafe-twin", "en").is_none());
        assert!(record(&sidecar, "poi-gone", "en").is_none());
    }

    #[test]
    fn hero_images_must_stay_inside_images() {
        let pkg = package();
        let stores = json!([
            { "poi_id": "poi-cafe", "hero_image": "images/cafe.jpg", "url": "https://example.invalid/a", "phone": " 000-0000 " },
            { "poi_id": "poi-books", "hero_image": "../secret.jpg", "url": "javascript:alert(1)" },
            { "poi_id": "poi-bakery", "hero_image": "/images/abs.jpg" },
            { "poi_id": "poi-atm", "hero_image": "images/missing.jpg" },
            { "poi_id": "poi-info", "hero_image": "images/../stores.json" },
        ]);
        let sidecar = open(sidecar(&stores, &[("images/cafe.jpg", b"\xff\xd8jpeg")]), &pkg).unwrap();
        assert_eq!((sidecar.matched(), sidecar.rejected_images()), (5, 4));
        let cafe = record(&sidecar, "poi-cafe", "en").unwrap();
        assert_eq!(
            (cafe["hero_image"].as_str(), cafe["url"].as_str(), cafe["phone"].as_str()),
            (Some("images/cafe.jpg"), Some("https://example.invalid/a"), Some("000-0000"))
        );
        let books = record(&sidecar, "poi-books", "en").unwrap();
        assert!(books.get("hero_image").is_none() && books.get("url").is_none());
        assert_eq!(sidecar.hero_image(idx(&pkg, "poi-cafe")).unwrap().unwrap(), ("images/cafe.jpg", b"\xff\xd8jpeg".to_vec()));
        assert!(sidecar.hero_image(idx(&pkg, "poi-books")).unwrap().is_none());
    }

    #[test]
    fn badge_filter_and_counts() {
        let pkg = package();
        let stores = json!({ "stores": [
            { "poi_id": "poi-cafe", "badges": ["wifi", "Power", "wifi"] },
            { "poi_id": "poi-bakery", "badges": ["takeout", "IC card"] },
            { "poi_id": "poi-books", "badges": ["tax-free", "wifi"] },
        ] });
        let sidecar = open(sidecar(&stores, &[]), &pkg).unwrap();
        let all = summary(Some(&sidecar), None, "en");
        assert_eq!(all["records"].as_array().unwrap().len(), 3);
        assert_eq!(all["records"][1]["badges"], json!(["ic_card", "takeout"]));
        let wifi = summary(Some(&sidecar), Some("WiFi"), "en");
        let ids: Vec<&str> = wifi["records"].as_array().unwrap().iter().map(|p| p["poi_id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["poi-cafe", "poi-books"]);
        assert!(summary(Some(&sidecar), Some("unknown"), "en")["records"].as_array().unwrap().is_empty());
        assert_eq!((badge_id(" Tax-Free "), badge_id("tax__free"), badge_id("Wi-Fi")), (Some("tax_free"), None, None));
        assert!(summary(None, None, "en")["records"].as_array().unwrap().is_empty());
    }

    #[test]
    fn broken_sidecars_fail_cleanly() {
        let pkg = package();
        assert_eq!(open(b"not a zip at all, just bytes".to_vec(), &pkg).err().unwrap().code(), "not_a_zip");
        let mut zip = ZipWriter::new();
        zip.add("images/a.jpg", b"x", Compression::Store);
        assert_eq!(open(zip.finish(), &pkg).err().unwrap().code(), "missing_entry");
        let mut zip = ZipWriter::new();
        zip.add("stores.json", b"{ not json", Compression::Deflate);
        assert_eq!(open(zip.finish(), &pkg).err().unwrap().code(), "malformed_json");
        let mut zip = ZipWriter::new();
        zip.add("stores.json", b"{\"stores\": 3}", Compression::Deflate);
        assert_eq!(open(zip.finish(), &pkg).err().unwrap().code(), "schema_violation");
        // The package is untouched.
        assert!(pkg.pois().index_of("poi-cafe").is_some());
    }

    #[test]
    fn oversized_sidecars_are_refused_unread() {
        struct Huge;
        impl ArchiveSource for Huge {
            fn size(&self) -> u64 {
                MAX_SIDECAR_BYTES + 1
            }
            fn read(&self, _: u64, _: usize) -> std::io::Result<Vec<u8>> {
                panic!("an oversized sidecar is never read")
            }
        }
        let err = Sidecar::open(SidecarArchive::Source(Box::new(Huge)), package().pois()).err().unwrap();
        assert_eq!(err.code(), "entry_too_large");
    }
}
