use crate::geo::{Anchor, EnuProjector, Frame};
use crate::search::{
    category::classify,
    normalize::{kana_to_romaji, normalize, romaji_fold},
};

use super::{LocalizedName, PointE7, WorldIndex};

/// Indices into the same immutable index used to build the search table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldTarget {
    Station(usize),
    Line(usize),
    Exit { station: usize, exit: usize },
    Facility { station: usize, facility: usize },
}

#[derive(Clone, Copy, Debug)]
pub struct WorldHit {
    pub target: WorldTarget,
    pub distance_m: f64,
}

struct Entry {
    target: WorldTarget,
    fields: Vec<String>,
    category_start: Option<usize>,
}

impl Entry {
    fn new(target: WorldTarget, name: &LocalizedName) -> Self {
        let mut entry = Self { target, fields: Vec::new(), category_start: None };
        entry.add(&name.ja);
        if let Some(en) = &name.en {
            entry.add(en);
        }
        entry
    }

    fn add(&mut self, text: &str) {
        let plain = normalize(text);
        let folded = romaji_fold(kana_to_romaji(&plain).as_deref().unwrap_or(&plain));
        if folded != plain && folded.is_ascii() {
            self.fields.push(folded);
        }
        self.fields.push(plain);
    }

    fn rank(&self, query: &str) -> Option<u8> {
        let mut best = None;
        let (names, categories) = self.fields.split_at(self.category_start.unwrap_or(self.fields.len()));
        for field in names {
            if field == query {
                return Some(0);
            }
            if field.starts_with(query) {
                best = Some(1);
            } else if best.is_none() && field.contains(query) {
                best = Some(2);
            }
        }
        best.or_else(|| categories.iter().any(|field| field.contains(query)).then_some(2))
    }
}

/// Normalise once when opening an index, not once per keystroke.
pub struct WorldSearch {
    entries: Vec<Entry>,
    centers: Vec<PointE7>,
    paths: Vec<Vec<Vec<PointE7>>>,
}

impl WorldSearch {
    pub fn new(index: &WorldIndex) -> Self {
        let mut entries = Vec::new();
        for (station, s) in index.stations.iter().enumerate() {
            let mut entry = Entry::new(WorldTarget::Station(station), &s.name);
            for text in s.aliases.iter().chain(&s.station_codes) {
                entry.add(text);
            }
            entries.push(entry);
            for (exit, e) in s.exits.iter().enumerate() {
                entries.push(Entry::new(WorldTarget::Exit { station, exit }, &e.name));
            }
            for (facility, f) in s.facilities.iter().enumerate() {
                let mut entry = Entry::new(WorldTarget::Facility { station, facility }, &f.name);
                // E.g. the package says お手洗い, but the category is トイレ.
                entry.category_start = Some(entry.fields.len());
                let (ja, en) = classify(&f.category).category.label();
                entry.add(ja);
                entry.add(en);
                entries.push(entry);
            }
        }
        for (i, line) in index.lines.iter().enumerate() {
            let mut entry = Entry::new(WorldTarget::Line(i), &line.name);
            entry.add(&line.code);
            entries.push(entry);
        }
        Self { entries, centers: index.stations.iter().map(|s| s.center_e7).collect(), paths: index.lines.iter().map(|l| l.path_e7.clone()).collect() }
    }

    pub fn query(&self, text: &str, center: PointE7) -> Vec<WorldHit> {
        let query = normalize(text);
        let folded = romaji_fold(&query);
        let alternate = (folded != query && folded.is_ascii()).then_some(folded);
        let [lon, lat] = center.lon_lat();
        let view = EnuProjector::new(Anchor { lon, lat, elev_m: 0. }, Frame::StationLocalTp);
        let mut hits = Vec::new();
        for entry in &self.entries {
            let rank = if query.is_empty() {
                if !matches!(entry.target, WorldTarget::Station(_)) {
                    continue;
                }
                0
            } else if let Some(rank) = entry.rank(&query).or_else(|| alternate.as_ref().and_then(|q| entry.rank(q))) {
                rank
            } else {
                continue;
            };
            let distance_m = match entry.target {
                WorldTarget::Station(i) | WorldTarget::Exit { station: i, .. } | WorldTarget::Facility { station: i, .. } => {
                    let [lon, lat] = self.centers[i].lon_lat();
                    let [e, n, _] = view.to_enu(lon, lat, 0.);
                    e.hypot(n)
                }
                WorldTarget::Line(i) => line_distance(&view, &self.paths[i]),
            };
            hits.push((rank, WorldHit { target: entry.target, distance_m }));
        }
        // Keep catalog order for equal distances without linking a second stable sort into the map.
        let mut order: Vec<_> = (0..hits.len()).collect();
        crate::sort::shell_sort_by(&mut order, |&i, &j| {
            hits[i].0.cmp(&hits[j].0).then_with(|| hits[i].1.distance_m.total_cmp(&hits[j].1.distance_m)).then(i.cmp(&j))
        });
        order.into_iter().map(|i| hits[i].1).collect()
    }
}

// Distance to the closest segment, not the terminal or the closest station.
fn line_distance(view: &EnuProjector, paths: &[Vec<PointE7>]) -> f64 {
    let mut best = f64::INFINITY;
    for path in paths {
        let mut points = path.iter().map(|point| {
            let [lon, lat] = point.lon_lat();
            view.to_enu(lon, lat, 0.)
        });
        let Some([mut x, mut y, _]) = points.next() else { continue };
        for [u, v, _] in points {
            let (dx, dy) = (u - x, v - y);
            let len2 = dx * dx + dy * dy;
            let t = if len2 > 0. { (-(x * dx + y * dy) / len2).clamp(0., 1.) } else { 0. };
            best = best.min((x + t * dx).hypot(y + t * dy));
            (x, y) = (u, v);
        }
    }
    best
}
